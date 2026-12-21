//! The model that decides what to do: what Conch asks of it, and the one the user chose.

use super::{ComputerUse, claude::Claude, codex::Codex, hermes::Hermes};
use crate::assistant::{Assistant, Running, command};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const PROMPT: &str = include_str!("prompt.md");
/// The line of the prompt that offers to remember something.
const REMEMBER: &str = "{\"do\":\"remember\"";
/// The lines of the prompt that offer drawing.
const DRAW: [&str; 2] = ["{\"do\":\"point\"", "{\"do\":\"draw\""];
/// The longest wait for the next part of a reply.
pub const SILENCE: Duration = Duration::from_secs(60);
/// The longest wait for the end of a reply that was interrupted.
pub const INTERRUPTED: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 });

/// The instructions for the model, without the actions that `settings` turns off.
pub fn prompt(settings: &ComputerUse) -> String {
    let offered = |line: &&str| {
        let draws = DRAW.iter().any(|start| line.starts_with(start));
        (settings.draw || !draws) && (settings.remember || !line.starts_with(REMEMBER))
    };
    let mut prompt = PROMPT
        .lines()
        .filter(offered)
        .collect::<Vec<_>>()
        .join("\n");
    if !settings.context.is_empty() {
        prompt.push_str("\n\nThe user wrote this for you about themselves and how they work. Follow it unless a request says otherwise:\n");
        prompt.push_str(&settings.context);
    }
    prompt
}

pub struct Message {
    pub text: String,
    /// Base64 JPEG of the window.
    pub image: Option<String>,
}

/// What happens with a reply while it arrives.
pub trait Follow {
    /// Whether the reply is still wanted.
    fn alive(&self) -> bool;
    /// Takes a complete line of the reply. Returns whether to go on.
    fn line(&mut self, line: &str) -> bool;
    /// Asks the user about `step`, which the assistant would do outside of Conch.
    fn ask(&mut self, step: &str) -> bool;
    /// Tells that the assistant works with a tool outside of Conch.
    fn uses(&mut self, tool: &str);
}

pub trait Brain: Send {
    /// Sends `message` and passes the reply to `follow`. Stops the reply as soon as `follow`
    /// does not want more.
    fn turn(&mut self, message: Message, follow: &mut dyn Follow) -> Result<(), String>;
    /// Follows `settings` from the next turn on. Another model starts a new conversation.
    fn choose(&mut self, _settings: &ComputerUse) {}
    /// Gets ready for a turn that is about to come.
    fn warm(&mut self) {}
    /// Forgets the conversation.
    fn rest(&mut self) {}
}

/// Who does the work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    #[default]
    Claude,
    Codex,
    Hermes,
}
/// Every assistant, of which the chosen one works.
#[derive(Default)]
pub struct Brains {
    choice: Choice,
    claude: Claude,
    codex: Codex,
    hermes: Hermes,
}
impl Brains {
    fn chosen(&mut self) -> &mut dyn Brain {
        match self.choice {
            Choice::Claude => &mut self.claude,
            Choice::Codex => &mut self.codex,
            Choice::Hermes => &mut self.hermes,
        }
    }
}
impl Brain for Brains {
    fn turn(&mut self, message: Message, follow: &mut dyn Follow) -> Result<(), String> {
        self.chosen().turn(message, follow)
    }
    fn choose(&mut self, settings: &ComputerUse) {
        if self.choice != settings.assistant {
            self.chosen().rest();
            self.choice = settings.assistant;
        }
        self.chosen().choose(settings);
    }
    fn warm(&mut self) {
        self.chosen().warm();
    }
    fn rest(&mut self) {
        self.chosen().rest();
    }
}

/// A reply as it arrives, cut into lines.
#[derive(Default)]
pub struct Lines(String);
impl Lines {
    /// Passes on each line that `part` completes. Returns whether to go on.
    pub fn push(&mut self, part: &str, follow: &mut dyn Follow) -> bool {
        self.0.push_str(part);
        while let Some(end) = self.0.find('\n') {
            let whole: String = self.0.drain(..=end).collect();
            if !whole.trim().is_empty() && !follow.line(whole.trim()) {
                return false;
            }
        }
        true
    }
    /// Passes on the last line, which has no line break.
    pub fn end(&mut self, follow: &mut dyn Follow) -> bool {
        let rest = std::mem::take(&mut self.0);
        rest.trim().is_empty() || follow.line(rest.trim())
    }
}

/// A command-line assistant that stays running and speaks JSON, one value on each line.
pub struct Process {
    name: &'static str,
    running: Running,
    /// Lines for the process. A thread writes them, because a picture does not fit in the pipe
    /// and a process that stopped reading would block the writer.
    input: Sender<String>,
    events: Receiver<Value>,
}
impl Drop for Process {
    fn drop(&mut self) {
        self.running.stop();
    }
}
impl Process {
    pub fn start(assistant: Assistant, arguments: &[&str]) -> Result<Self, String> {
        let name = assistant.name();
        let failed = || format!("Cannot start {name}");
        let executable = assistant
            .executable()
            .ok_or_else(|| format!("{name} is not installed"))?;
        let mut command = command(&executable).ok_or_else(failed)?;
        command
            .args(arguments)
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let running = Running::start(&mut command).map_err(|_| failed())?;
        crate::log::info("computer use", &format!("Started {name}"));
        let (stdin, stdout, _) = running.pipes();
        let (mut stdin, stdout) = stdin.zip(stdout).ok_or_else(failed)?;
        let (input, lines) = channel::<String>();
        std::thread::spawn(move || {
            for line in lines {
                if writeln!(stdin, "{line}")
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        let (send, events) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str(&line)
                    && send.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            name,
            running,
            input,
            events,
        })
    }
    pub fn exited(&self) -> bool {
        self.running.exited()
    }
    pub fn send(&self, value: &Value) -> Result<(), String> {
        let sent = self.input.send(value.to_string());
        sent.map_err(|_| format!("{} stopped running", self.name))
    }
    /// The next event, or nothing when none came within a moment. `heard` is when the last one
    /// came.
    pub fn next(&self, heard: &mut Instant) -> Result<Option<Value>, String> {
        match self.events.recv_timeout(Duration::from_millis(20)) {
            Ok(event) => {
                *heard = Instant::now();
                Ok(Some(event))
            }
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => Ok(None),
            Err(RecvTimeoutError::Timeout) => Err(format!("{} did not answer", self.name)),
            Err(RecvTimeoutError::Disconnected) => Err(format!("{} stopped running", self.name)),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Follows a reply until `alive` says no or `keep` lines came.
    pub struct Listener<A: Fn() -> bool> {
        pub alive: A,
        pub keep: usize,
        pub lines: Vec<String>,
        /// The steps the user was asked about, and the answer.
        pub asked: Vec<String>,
        pub yes: bool,
        pub tools: Vec<String>,
    }
    impl<A: Fn() -> bool> Listener<A> {
        pub fn new(alive: A, keep: usize) -> Self {
            Self {
                alive,
                keep,
                lines: vec![],
                asked: vec![],
                yes: false,
                tools: vec![],
            }
        }
    }
    impl<A: Fn() -> bool> Follow for Listener<A> {
        fn alive(&self) -> bool {
            (self.alive)()
        }
        fn line(&mut self, line: &str) -> bool {
            self.lines.push(line.into());
            self.lines.len() < self.keep
        }
        fn ask(&mut self, step: &str) -> bool {
            self.asked.push(step.into());
            self.yes
        }
        fn uses(&mut self, tool: &str) {
            self.tools.push(tool.into());
        }
    }
    pub fn message(text: &str) -> Message {
        Message {
            text: text.into(),
            image: None,
        }
    }

    #[test]
    fn the_prompt_offers_to_remember_only_once_it_is_on() {
        let mut settings = ComputerUse::default();
        assert!(!prompt(&settings).contains(REMEMBER));
        settings.remember = true;
        assert!(prompt(&settings).contains(REMEMBER));
    }
    #[test]
    fn the_prompt_offers_drawing_only_while_it_is_on() {
        let mut settings = ComputerUse::default();
        let offers = |prompt: &str| DRAW.map(|line| prompt.contains(line));
        assert_eq!(offers(&prompt(&settings)), [true, true]);
        settings.draw = false;
        let without = prompt(&settings);
        assert_eq!(offers(&without), [false, false]);
        assert!(without.contains("{\"do\":\"press\""));
    }
    #[test]
    fn the_prompt_ends_with_what_the_user_wrote_about_themselves() {
        let mut settings = ComputerUse::default();
        assert!(!prompt(&settings).contains("about themselves"));
        settings.context = "I use Gmail in the browser.".into();
        assert!(prompt(&settings).ends_with("otherwise:\nI use Gmail in the browser."));
    }
}

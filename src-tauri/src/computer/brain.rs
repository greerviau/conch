//! The model: one long-lived `claude` process, signed in with the user's own account.

use crate::assistant::{Assistant, Running, command};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const PROMPT: &str = include_str!("prompt.md");
/// The longest wait for the next part of a reply.
const SILENCE: Duration = Duration::from_secs(60);
/// The longest wait for the end of a reply that was interrupted.
const INTERRUPTED: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 });

pub struct Message {
    pub text: String,
    /// Base64 JPEG of the window.
    pub image: Option<String>,
}

pub trait Brain: Send {
    /// Sends `message` and passes each complete line of the reply to `line`.
    /// Stops the reply as soon as `line` returns false or `alive` does.
    fn turn(
        &mut self,
        message: Message,
        alive: &dyn Fn() -> bool,
        line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String>;
    /// Uses `model` from the next turn on. Another model starts a new conversation.
    fn choose(&mut self, _model: &str) {}
    /// Forgets the conversation.
    fn rest(&mut self) {}
}

struct Process {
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

#[derive(Default)]
pub struct Claude {
    model: String,
    process: Option<Process>,
}

impl Claude {
    fn start(&self) -> Result<Process, String> {
        let failed = || "Cannot start Claude Code".to_string();
        let executable = Assistant::Claude
            .executable()
            .ok_or("Claude Code is not installed")?;
        let mut command = command(&executable).ok_or_else(failed)?;
        command
            .args([
                "--print",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--model",
                &self.model,
                "--effort",
                "low",
                "--system-prompt",
                PROMPT,
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--no-session-persistence",
            ])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let running = Running::start(&mut command).map_err(|_| failed())?;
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
        Ok(Process {
            running,
            input,
            events,
        })
    }
}

fn write(process: &Process, value: &Value) -> Result<(), String> {
    let sent = process.input.send(value.to_string());
    sent.map_err(|_| "Claude Code stopped running".into())
}

impl Brain for Claude {
    fn rest(&mut self) {
        self.process = None;
    }
    fn choose(&mut self, model: &str) {
        if self.model != model {
            self.model = model.into();
            self.process = None;
        }
    }
    fn turn(
        &mut self,
        message: Message,
        alive: &dyn Fn() -> bool,
        line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        if alive() && self.process.is_none() {
            self.process = Some(self.start()?);
        }
        // Nothing of a request that ended leaves the Mac.
        if !alive() {
            return Ok(());
        }
        let mut content = vec![json!({"type":"text","text":message.text})];
        if let Some(data) = message.image {
            content.push(json!({"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":data}}));
        }
        let process = self.process.as_ref().ok_or("Claude Code stopped running")?;
        let result = (|| {
            write(
                process,
                &json!({"type":"user","message":{"role":"user","content":content}}),
            )?;
            let (mut text, mut heard) = (String::new(), Instant::now());
            let mut stopped: Option<Instant> = None;
            loop {
                if stopped.is_none() && !alive() {
                    stopped = Some(Instant::now());
                    write(process, &interrupt())?;
                }
                if stopped.is_some_and(|at| at.elapsed() > INTERRUPTED) {
                    return Err("Claude Code did not stop".to_string());
                }
                let event = match process.events.recv_timeout(Duration::from_millis(20)) {
                    Ok(event) => event,
                    Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => continue,
                    Err(RecvTimeoutError::Timeout) => {
                        return Err("Claude Code did not answer".to_string());
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err("Claude Code stopped running".to_string());
                    }
                };
                heard = Instant::now();
                if event["type"] == "result" {
                    if stopped.is_some() {
                        return Ok(());
                    }
                    if event["api_error"] == "no_credential" {
                        return Err("Sign in to Claude Code to use it here".into());
                    }
                    if event["is_error"] == true {
                        return Err(event["result"]
                            .as_str()
                            .unwrap_or("Claude Code failed")
                            .to_string());
                    }
                    if !text.trim().is_empty() {
                        line(text.trim());
                    }
                    return Ok(());
                }
                if stopped.is_some() {
                    continue;
                }
                if let Some(part) = event["event"]["delta"]["text"].as_str() {
                    text.push_str(part);
                    while let Some(end) = text.find('\n') {
                        let whole: String = text.drain(..=end).collect();
                        if !whole.trim().is_empty() && !line(whole.trim()) {
                            stopped = Some(Instant::now());
                            write(process, &interrupt())?;
                            break;
                        }
                    }
                }
            }
        })();
        if result.is_err() {
            self.process = None;
        }
        result
    }
}

fn interrupt() -> Value {
    json!({"type":"control_request","request_id":"stop","request":{"subtype":"interrupt"}})
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::assistant::TEST_DIRECTORIES;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// Installs a fake `claude` that records its arguments and each message, and answers a
    /// message with `body`.
    fn install(dir: &Path, body: &str) -> Claude {
        script(
            dir,
            &format!("while read -r line; do\nprintf '%s\\n' \"$line\" >> input\n{body}\ndone"),
        )
    }
    fn script(dir: &Path, body: &str) -> Claude {
        let path = dir.join("claude");
        let script = format!(
            "#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho start >> starts\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > args\n{body}\n"
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        TEST_DIRECTORIES.with(|t| *t.borrow_mut() = Some(vec![dir.into()]));
        let mut claude = Claude::default();
        claude.choose("claude-opus-5-5");
        claude
    }
    fn part(text: &str) -> String {
        let delta = json!({"type":"stream_event","event":{"delta":{"text":text}}});
        format!("echo '{delta}'")
    }
    const END: &str = r#"echo '{"type":"result","is_error":false}'"#;
    fn ask(claude: &mut Claude, keep: usize) -> (Result<(), String>, Vec<String>) {
        let mut lines = vec![];
        let message = Message {
            text: "Open Mail".into(),
            image: None,
        };
        let result = claude.turn(message, &|| true, &mut |line| {
            lines.push(line.into());
            lines.len() < keep
        });
        (result, lines)
    }
    fn starts(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("starts"))
            .unwrap()
            .lines()
            .count()
    }
    #[test]
    fn each_line_of_a_reply_arrives_whole_and_the_next_request_continues_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let body = [part("{\\\"do\\\":"), part("1}\\n{2"), part("}"), END.into()].join("\n");
        let mut claude = install(dir.path(), &body.replace("\\\\\\\"", "\\\""));
        let (result, lines) = ask(&mut claude, 9);
        assert_eq!(result, Ok(()));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1], "{2}");
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        assert_eq!(starts(dir.path()), 1);
        claude.rest();
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        assert_eq!(starts(dir.path()), 2);
        let arguments = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert!(arguments.contains("--tools\n\n"), "{arguments}");
        assert!(arguments.contains("--setting-sources\n\n"));
        assert!(arguments.contains("--model\nclaude-opus-5-5\n"));
    }
    #[test]
    fn a_line_that_ends_the_turn_interrupts_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        // It ends the reply only when it is told to.
        let body = format!(
            "case \"$line\" in *interrupt*) {END} ;; *) {} ;; esac",
            part("{1}\\n{2}\\n")
        );
        let mut claude = install(dir.path(), &body);
        let (result, lines) = ask(&mut claude, 1);
        assert_eq!((result, lines), (Ok(()), vec!["{1}".to_string()]));
        let heard = std::fs::read_to_string(dir.path().join("input")).unwrap();
        assert!(heard.contains(r#""subtype":"interrupt""#), "{heard}");
        assert!(heard.contains("Open Mail"));
    }
    #[test]
    fn a_process_that_stops_reading_does_not_hold_up_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let mut claude = script(dir.path(), "exec sleep 60");
        let message = || Message {
            text: "a".repeat(1_000_000),
            image: None,
        };
        let start = Instant::now();
        let alive = || start.elapsed() < Duration::from_millis(200);
        let error = claude.turn(message(), &alive, &mut |_| true).unwrap_err();
        assert_eq!(error, "Claude Code did not stop");
        assert!(start.elapsed() < Duration::from_secs(20));
    }
    #[test]
    fn a_process_that_keeps_talking_does_not_hold_up_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let talk = format!("while true; do {}; sleep 0.1; done", part("{"));
        let mut claude = install(dir.path(), &talk);
        let message = Message {
            text: "Open Mail".into(),
            image: None,
        };
        let start = Instant::now();
        let alive = || start.elapsed() < Duration::from_millis(200);
        let error = claude.turn(message, &alive, &mut |_| true).unwrap_err();
        assert_eq!(error, "Claude Code did not stop");
    }
    #[test]
    fn a_request_that_ended_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut claude = install(dir.path(), END);
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        let message = Message {
            text: "a private draft".into(),
            image: None,
        };
        assert_eq!(claude.turn(message, &|| false, &mut |_| true), Ok(()));
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        let heard = std::fs::read_to_string(dir.path().join("input")).unwrap();
        assert!(!heard.contains("private"), "{heard}");
    }
    #[test]
    fn failures_name_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let signed_out = r#"echo '{"type":"result","is_error":true,"api_error":"no_credential","result":"Not logged in"}'"#;
        let mut claude = install(dir.path(), signed_out);
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Sign in to Claude Code to use it here");
        let mut claude = install(dir.path(), "exit 1");
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Claude Code stopped running");
        std::fs::remove_file(dir.path().join("claude")).unwrap();
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Claude Code is not installed");
    }
}

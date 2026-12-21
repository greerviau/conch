//! Computer use: an assistant that works in the windows of other apps at the user's request.
//! It shares only settings, shortcuts, and the log with dictation, and runs in its own thread,
//! so a failure here cannot stop a recording.

pub mod agent;
pub mod board;
pub mod brain;
pub mod claude;
pub mod codex;
pub mod desktop;
pub mod driver;
pub mod ears;
#[cfg(target_os = "macos")]
mod echo;
#[cfg(test)]
mod fake;
pub mod hand;
pub mod hermes;
mod ink;
pub mod judge;
pub mod keys;
pub mod listen;
pub mod marks;
mod memory;
pub mod phrase;
pub mod safety;
mod shot;
mod sound;
pub mod speech;
mod trace;
pub mod voice;
pub mod wake;
pub mod widget;

use crate::{
    app::{self, AppState},
    assistant::{Assistant, AssistantModel, CLAUDE_MODELS},
    lock::Locked,
    log,
    session::Phase,
    shortcuts::{Escape, NativeRegistry, Registry},
    storage::Settings,
};
use agent::{Agent, Control, Host, Own, Said};
use board::{Board, State as Progress};
use brain::{Brain, Brains, Choice};
use desktop::{Cua, Desktop};
use listen::Note;
use phrase::Phrase;
use serde::{Deserialize, Serialize};
use speech::Speaker;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use voice::Sight;
use wake::WakeModel;

/// How long the assistant and the driver stay running after a request.
const REST: Duration = Duration::from_secs(600);
/// How long an answer can stay in the widget, in seconds. With 0 it stays until the next one.
const LINGER: [u32; 5] = [15, 30, 60, 300, 0];
/// The longest request, in bytes.
const REQUEST_LIMIT: usize = 20_000;
/// The longest text about the user, in characters. It goes to the assistant with every request.
const CONTEXT: usize = 4000;
/// The longest wait for the end of a conversation when Conch quits.
const GOODBYE: Duration = Duration::from_secs(3);
const WAKE_WORD: &str = "Hey Jarvis";
/// The most wake words, and the longest one in characters.
const WAKE_WORDS: usize = 8;
const WAKE_LENGTH: usize = 40;

/// What happens while the user still speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Early {
    Nothing,
    /// Conch starts the assistant, reads the window in front, and opens an app that is named.
    #[default]
    Prepare,
    /// Conch opens a named app, and the assistant gets the words as they are spoken and begins
    /// with what is easy to undo.
    Act,
}

/// Where answers show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answers {
    /// Over the window that they are about. A long one is in the widget.
    #[default]
    Screen,
    Widget,
}

/// How large the answers on the screen are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerSize {
    #[default]
    Small,
    Medium,
    Large,
}

/// What Conch listens for as a wake word. Only one of the two runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeBy {
    /// The typed phrases, in what a recognizer wrote.
    #[default]
    Phrase,
    /// The openWakeWord files, in the sound itself.
    File,
}

/// The settings of computer use. Only its own commands change `enabled` and `shortcut`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerUse {
    pub enabled: bool,
    /// Opens the widget in any app.
    pub shortcut: String,
    pub assistant: Choice,
    /// The Claude model that does the work.
    pub model: String,
    /// The Codex model that does the work.
    pub codex_model: String,
    /// The address of the Hermes server.
    pub hermes: String,
    /// What the assistant always knows, in the user's words.
    pub context: String,
    /// Whether Conch remembers what the user asks it to, and what that was.
    pub remember: bool,
    pub memories: Vec<String>,
    /// Whether the microphone stays on for more requests until the widget closes.
    pub keep_open: bool,
    /// Whether a wake word starts a request.
    pub wake: bool,
    pub wake_by: WakeBy,
    pub wake_words: Vec<String>,
    /// Wake words that come from openWakeWord files.
    pub wake_models: Vec<WakeModel>,
    pub sensitivity: phrase::Sensitivity,
    /// Whether Jev judges what is meant for Conch and when a request is finished.
    pub judge: bool,
    pub early: Early,
    pub answers: Answers,
    pub answer_size: AnswerSize,
    /// Whether an answer can draw on the screen.
    pub draw: bool,
    /// Whether answers are spoken too.
    pub speak: bool,
    /// The voice of spoken answers, or `system` for the one of macOS.
    pub voice: String,
    pub quality: speech::Quality,
    /// Where the widget opens.
    pub position: widget::Position,
    pub size: widget::Size,
    /// Whether the widget leaves the screen while an app fills it.
    pub tuck: bool,
    /// How many seconds an answer stays, or 0 when it stays until the next one.
    pub linger: u32,
    /// What counts as a yes when Conch asks for one.
    pub approval: voice::Approval,
    /// Whether actions in a row skip the wait for what each one opens. Conch still waits for
    /// the last one before it reads the screen.
    pub quick: bool,
    /// The access of every application without a rule.
    pub access: safety::Access,
    /// The access of terminals, code editors, and System Settings without a rule.
    pub careful: safety::Access,
    pub apps: Vec<safety::AppRule>,
}
impl Default for ComputerUse {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: "CommandOrControl+Shift+KeyK".into(),
            assistant: Choice::default(),
            model: "claude-opus-5-5".into(),
            codex_model: codex::MODELS[0].id.into(),
            hermes: "http://127.0.0.1:8642".into(),
            context: String::new(),
            remember: false,
            memories: vec![],
            keep_open: false,
            wake: false,
            wake_by: WakeBy::default(),
            wake_words: vec![WAKE_WORD.into()],
            wake_models: vec![],
            sensitivity: phrase::Sensitivity::default(),
            judge: false,
            early: Early::default(),
            answers: Answers::default(),
            answer_size: AnswerSize::default(),
            draw: true,
            speak: false,
            voice: speech::VOICES[0].id.into(),
            quality: speech::Quality::default(),
            position: widget::Position::default(),
            size: widget::Size::default(),
            tuck: true,
            linger: 30,
            approval: voice::Approval::default(),
            quick: true,
            access: safety::Access::default(),
            careful: safety::Access::Every,
            apps: vec![],
        }
    }
}
/// The settings that the log names. The others hold words, names, or an address of the user.
const LOGGED: [&str; 21] = [
    "enabled",
    "assistant",
    "model",
    "codex_model",
    "remember",
    "keep_open",
    "wake",
    "wake_by",
    "sensitivity",
    "judge",
    "early",
    "answers",
    "draw",
    "speak",
    "size",
    "tuck",
    "linger",
    "approval",
    "quick",
    "access",
    "careful",
];
impl ComputerUse {
    /// The settings as the log shows them.
    fn choices(&self) -> String {
        let all = serde_json::to_value(self).unwrap_or_default();
        let lines = LOGGED.map(|name| format!("{name} {}", all[name].to_string().replace('"', "")));
        lines.join("\n")
    }
    /// The shortcut to register, while computer use is on.
    pub fn key(&self) -> Option<&str> {
        self.enabled.then_some(&self.shortcut)
    }
    pub fn rules(&self) -> safety::Rules {
        safety::Rules {
            access: self.access,
            careful: self.careful,
            apps: self.apps.clone(),
        }
    }
    /// The size of an answer on the screen, or nothing when answers are in the widget.
    pub fn answer_size(&self) -> Option<AnswerSize> {
        (self.answers == Answers::Screen).then_some(self.answer_size)
    }
    /// What happens while the user still speaks. Conch cannot stop Hermes from using its own
    /// tools, so Hermes gets only whole requests.
    pub fn early(&self) -> Early {
        match self.assistant {
            Choice::Hermes if self.early == Early::Act => Early::Prepare,
            _ => self.early,
        }
    }
    /// The phrases and the files to listen for. One of the two is always empty.
    pub fn wake_sources(&self) -> (&[String], &[WakeModel]) {
        match self.wake_by {
            WakeBy::Phrase => (&self.wake_words, &[]),
            WakeBy::File => (&[], &self.wake_models),
        }
    }
    /// How Conch listens.
    pub fn options(&self) -> voice::Options {
        let (words, models) = self.wake_sources();
        let mut names = words.iter().chain(models.iter().map(|model| &model.name));
        let name = names.next().cloned().unwrap_or_default();
        voice::Options {
            approval: self.approval,
            keep_open: self.keep_open,
            wake: self.wake && !name.is_empty(),
            phrases: words.iter().filter_map(|w| Phrase::new(w)).collect(),
            named: models
                .iter()
                .filter_map(|model| Phrase::new(&model.name))
                .collect(),
            sensitivity: self.sensitivity,
            name,
            judge: self.judge,
        }
    }
    /// Drops what cannot be used, such as a model that Conch does not offer, a rule without a
    /// name, and a wake word without letters.
    pub fn normalize(&mut self) {
        let default = Self::default();
        if !CLAUDE_MODELS.iter().any(|model| model.id == self.model) {
            self.model = default.model;
        }
        if !codex::MODELS
            .iter()
            .any(|model| model.id == self.codex_model)
        {
            self.codex_model = default.codex_model;
        }
        if !speech::VOICES.iter().any(|voice| voice.id == self.voice) {
            self.voice = default.voice;
        }
        if !LINGER.contains(&self.linger) {
            self.linger = default.linger;
        }
        // Never asking is a choice for one app at a time.
        if self.access == safety::Access::Free {
            self.access = default.access;
        }
        if self.careful == safety::Access::Free {
            self.careful = default.careful;
        }
        self.hermes = self.hermes.trim().into();
        let mut seen = vec![];
        self.wake_words = std::mem::take(&mut self.wake_words)
            .into_iter()
            .map(|words| words.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|words| words.chars().count() <= WAKE_LENGTH)
            .filter(|words| {
                let phrase = Phrase::new(words);
                let new = phrase.is_some() && !seen.contains(&phrase);
                seen.push(phrase);
                new
            })
            .take(WAKE_WORDS)
            .collect();
        for model in &mut self.wake_models {
            model.name = model.name.trim().chars().take(WAKE_LENGTH).collect();
        }
        self.wake_models.retain(WakeModel::usable);
        self.wake_models.truncate(WAKE_WORDS);
        if self.wake_words.is_empty() {
            self.wake_words = default.wake_words;
        }
        memory::tidy(&mut self.memories);
        self.context = self.context.trim().chars().take(CONTEXT).collect();
        for rule in &mut self.apps {
            rule.name = rule.name.trim().into();
        }
        self.apps.retain(|rule| !rule.name.is_empty());
    }
}

enum Order {
    /// Gets ready for a request that is still spoken, which can already name an app.
    Warm {
        app: Option<String>,
        /// Whether its window comes to the front.
        front: bool,
        /// The withdrawals when this was ordered. Another number calls it off.
        withdrawals: u64,
    },
    Run {
        request: String,
        epoch: u64,
        said: Said,
        sent: Instant,
    },
    Rest,
}
/// Computer use while Conch runs.
pub struct Computer {
    control: Arc<Control>,
    /// Lock it before a change of the epoch, so the events of an old request cannot follow the
    /// board of a new one.
    board: Mutex<Board>,
    /// The epoch of the request that reports events now.
    running: AtomicU64,
    orders: Mutex<Sender<Order>>,
    installing: AtomicBool,
    /// The settings that the log has.
    choices: Mutex<String>,
    /// How many hold Escape: the request that runs and the one that is spoken. The main thread
    /// never locks it.
    escape: Mutex<usize>,
    /// What the widget shows of the listening.
    sight: Mutex<Sight>,
    notes: OnceLock<Mutex<Sender<Note>>>,
    /// The microphone that listening was set up with.
    device: Mutex<String>,
    speaker: OnceLock<Speaker>,
    /// The last whole request of the conversation, which the judge gets with the next words.
    last: Mutex<String>,
    /// The words that the assistant last got while the user still spoke.
    begun: Mutex<String>,
    /// Whether Conch speaks.
    talking: AtomicBool,
    /// When it last stopped to speak.
    quiet: Mutex<Option<Instant>>,
    fetching: AtomicBool,
    /// Whether the assistant closed the widget in this request.
    closed: AtomicBool,
}
impl Computer {
    fn new() -> (Self, Receiver<Order>) {
        let (send, orders) = channel();
        let computer = Self {
            control: Arc::default(),
            board: Mutex::default(),
            running: AtomicU64::new(0),
            orders: Mutex::new(send),
            installing: AtomicBool::new(false),
            choices: Mutex::default(),
            escape: Mutex::default(),
            sight: Mutex::default(),
            notes: OnceLock::new(),
            device: Mutex::default(),
            speaker: OnceLock::new(),
            last: Mutex::default(),
            begun: Mutex::default(),
            talking: AtomicBool::new(false),
            quiet: Mutex::default(),
            fetching: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        };
        (computer, orders)
    }
    fn order(&self, order: Order) -> Result<(), String> {
        let sent = self.orders.locked().send(order);
        sent.map_err(|_| "Computer use stopped working. Quit Conch and open it again".into())
    }
    fn note(&self, note: Note) {
        if let Some(notes) = self.notes.get() {
            let _ = notes.locked().send(note);
        }
    }
    pub fn talking(&self) -> bool {
        self.talking.load(SeqCst)
    }
    /// Whether Conch spoke at any time after `since`.
    fn talked(&self, since: Instant) -> bool {
        self.talking() || self.quiet.locked().is_some_and(|quiet| quiet >= since)
    }
    fn talks(&self, yes: bool) {
        if !yes {
            *self.quiet.locked() = Some(Instant::now());
        }
        self.talking.store(yes, SeqCst);
    }
    /// Ends what Conch says.
    fn hush(&self) {
        if let Some(speaker) = self.speaker.get() {
            speaker.stop();
        }
    }
    /// Calls off everything that was spoken or prepared until now and was not sent.
    fn withdraw(&self) {
        let _board = self.board.locked();
        self.control.withdraw();
    }
    /// Replaces the request that runs, if any, with a typed one.
    fn submit(&self, request: &str) -> Result<Board, String> {
        self.place(request, Said::Whole, None)
    }
    /// Does the same with words that the user began to speak at `withdrawals`. They are dropped
    /// when the user has called them off since.
    fn place(&self, request: &str, said: Said, withdrawals: Option<u64>) -> Result<Board, String> {
        let request = request.trim();
        if request.is_empty() {
            return Err("Type a request first".into());
        }
        if request.len() > REQUEST_LIMIT {
            return Err("The request is too long".into());
        }
        let mut board = self.board.locked();
        if withdrawals.is_some_and(|before| before != self.control.withdrawals()) {
            return Err("The user called it off".into());
        }
        // Only the whole request replaces one that runs.
        if said == Said::Unfinished && board.state == Progress::Working {
            return Err("Something else runs".into());
        }
        // A whole request that goes on from the words that run lets their turn finish, so what
        // the assistant began for them counts.
        let went_on = said == Said::Whole
            && board.state == Progress::Working
            && board.early
            && goes_on(&self.begun.locked(), request);
        let epoch = if went_on {
            self.control.epoch()
        } else {
            self.control.interrupt()
        };
        self.control.go_on(went_on);
        self.control.drafting(false);
        self.closed.store(false, SeqCst);
        self.control.early(said == Said::Unfinished);
        self.order(Order::Run {
            request: request.into(),
            epoch,
            said,
            sent: Instant::now(),
        })?;
        if said == Said::Unfinished {
            *self.begun.locked() = request.into();
        } else {
            *self.last.locked() = request.into();
        }
        *board = std::mem::take(&mut *board).working(said);
        Ok(board.clone())
    }
    /// Whether `event` brings back a hidden widget.
    fn shows(&self, event: &agent::Event) -> bool {
        let end = matches!(event, agent::Event::Idle { .. });
        // An answer on the screen needs no widget, and neither does an end without one.
        let seen = {
            let board = self.board.locked();
            end && (board.onscreen || board.reply.is_empty()) && board.saved.is_empty()
        };
        event.needs_user() && !(end && self.closed.swap(false, SeqCst)) && !seen
    }
    /// Ends what was begun for words that came to nothing.
    fn drop_unfinished(&self) -> Option<Board> {
        let mut board = self.board.locked();
        if !board.early {
            return None;
        }
        self.control.stop();
        board.back();
        Some(board.clone())
    }
    /// Ends the request that runs. Returns nothing when none does.
    fn stop(&self) -> Option<Board> {
        let mut board = self.board.locked();
        self.control.withdraw();
        if board.state != Progress::Working {
            return None;
        }
        self.control.stop();
        board.stop();
        Some(board.clone())
    }
    /// Applies an event of the request that runs. Returns the board when the event counts.
    fn hear(&self, event: agent::Event) -> Option<Board> {
        let mut board = self.board.locked();
        if !self.control.current(self.running.load(SeqCst)) {
            return None;
        }
        if event == agent::Event::Ignored {
            let words = std::mem::take(&mut *self.last.locked());
            log::info(
                "computer use",
                "Took what was heard as meant for someone else",
            );
            self.note(Note::Ignored(words));
        }
        board.apply(event);
        Some(board.clone())
    }
}

fn show(app: &AppHandle, board: &Board) {
    let _ = app.emit("computer-state", board);
    let computer = app.state::<Computer>();
    let hearing = computer.sight.locked().hearing();
    stir(app, board.needs(), hearing, board.unread());
}
/// Tells the widget what goes on, for which it stays on a full screen.
fn stir(app: &AppHandle, works: bool, hearing: bool, unread: bool) {
    let talking = app.state::<Computer>().talking();
    widget::news(app, works || hearing || talking, unread);
}
/// The voice that the settings ask for, or the one of macOS until it is downloaded.
fn style(settings: &Settings, data: &Path) -> speech::Style {
    let chosen = &settings.computer_use;
    let voice = if speech::installed(data) {
        &chosen.voice
    } else {
        speech::SYSTEM
    };
    speech::Style {
        voice: voice.into(),
        quality: chosen.quality,
        language: settings.active().language.clone(),
    }
}
fn dictating(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.inner.locked().session.phase != Phase::Idle
}
/// Speaks `text` unless the user dictates, because the microphone would hear it.
fn say(app: &AppHandle, text: &str, settings: &Settings) {
    let computer = app.state::<Computer>();
    if let Some(speaker) = computer.speaker.get()
        && !dictating(app)
    {
        speaker.say(text, style(settings, &app.state::<AppState>().data));
        // A dictation that began meanwhile could not stop it yet.
        if dictating(app) {
            computer.hush();
        }
    }
}
/// Whether Conch speaks, and how long an answer stays, or nothing when it stays until the next one.
fn reading(app: &AppHandle) -> (bool, Option<Duration>) {
    let seconds = computer_linger(app.state());
    let stay = (seconds > 0).then(|| Duration::from_secs(seconds.into()));
    (app.state::<Computer>().talking(), stay)
}
/// Empties the widget after the answer left the screen.
fn left(app: &AppHandle) {
    let computer = app.state::<Computer>();
    let mut board = computer.board.locked();
    if board.leave() {
        show(app, &board);
    }
}
/// Speaks `text` when the user wants to hear answers.
fn answer(app: &AppHandle, text: &str) {
    let settings = app.state::<AppState>().inner.locked().settings.clone();
    if settings.computer_use.speak && !text.is_empty() {
        say(app, text, &settings);
    }
}
/// Makes room for a dictation: ends what Conch says, and what the user was saying to it.
pub fn quiet(app: &AppHandle) {
    if let Some(computer) = app.try_state::<Computer>() {
        computer.withdraw();
        computer.note(Note::Cancel);
        computer.hush();
    }
}
/// Ends everything before Conch quits or starts again.
pub fn shutdown(app: &AppHandle) {
    if app.try_state::<Computer>().is_some() {
        stop(app);
        hermes::shutdown(GOODBYE);
        shot::sweep(&std::env::temp_dir());
    }
}

/// Carries out orders one after the other until Conch quits.
fn work<D: Desktop, B: Brain>(app: &AppHandle, orders: &Receiver<Order>, agent: &mut Agent<D, B>) {
    let computer = app.state::<Computer>();
    // When the conversation is over. Only a request moves it.
    let mut until: Option<Instant> = None;
    let mut escape = None;
    // When the words that the user still spoke began, for a request that goes on from them.
    let mut began: Option<Instant> = None;
    loop {
        let wait = until.map_or(Duration::MAX, |at| {
            at.saturating_duration_since(Instant::now())
        });
        let order = match orders.recv_timeout(wait) {
            Ok(order) => order,
            Err(RecvTimeoutError::Timeout) => Order::Rest,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let settings = app.state::<AppState>().inner.locked().settings.clone();
        let (request, epoch, said, sent) = match order {
            Order::Run {
                request,
                epoch,
                said,
                sent,
            } => (request, epoch, said, sent),
            Order::Warm {
                app: name,
                front,
                withdrawals,
            } => {
                let wanted = || {
                    computer.control.withdrawals() == withdrawals && enabled(app) && !dictating(app)
                };
                if !wanted() {
                    continue;
                }
                until.get_or_insert_with(|| Instant::now() + REST);
                agent.brain.choose(&settings.computer_use);
                let warm =
                    std::panic::AssertUnwindSafe(|| agent.warm(name.as_deref(), front, &wanted));
                let _ = std::panic::catch_unwind(warm);
                continue;
            }
            Order::Rest => {
                agent.rest();
                computer.last.locked().clear();
                until = None;
                continue;
            }
        };
        // The assistant or the choice can have changed since the words were sent.
        if said == Said::Unfinished && settings.computer_use.early() != Early::Act {
            if let Some(board) = computer.drop_unfinished() {
                show(app, &board);
            }
            continue;
        }
        agent.brain.choose(&settings.computer_use);
        if settings.computer_use.speak
            && let Some(speaker) = computer.speaker.get()
        {
            speaker.warm();
        }
        computer.running.store(epoch, SeqCst);
        let start = began.take().unwrap_or_else(Instant::now);
        let fail = |error: &str| {
            log::error("computer use", error);
            if let Some(board) = computer.hear(agent::Event::Failed(error.into())) {
                show(app, &board);
                widget::reveal(app);
                answer(app, &board.reply);
            }
        };
        if escape.is_none() {
            // The main thread does the registration, so no lock may be held here or at the drop.
            escape = Escape::take(&computer.escape, NativeRegistry::find(app));
        }
        if escape.is_none() {
            fail(
                "Another app uses Esc as a shortcut, so nothing could stop a request. Close that app and try again.",
            );
            continue;
        }
        let queued = sent.elapsed().as_millis();
        let finished = run(agent, &request, epoch, said);
        let part = if said == Said::Unfinished {
            "an unfinished request"
        } else {
            "a request"
        };
        log::record(
            log::Level::Info,
            "computer use",
            &format!("The stages of {part}"),
            Some(&format!(
                "assistant {:?}\nMac {}\nqueue {queued} ms\n{}",
                settings.computer_use.assistant,
                trace::strain(),
                agent.watch.detail()
            )),
        );
        until = Some(Instant::now() + REST);
        if !finished {
            fail("Computer use failed. Send the request again.");
        }
        let state = computer.board.locked().clone();
        // The whole request goes on from here, with the same Esc.
        let goes_on = said == Said::Unfinished && computer.control.went_on();
        if goes_on {
            began = Some(start);
        }
        if !goes_on && (computer.control.current(epoch) || state.state != Progress::Working) {
            escape = None;
            // The steps and the words can hold what is on the screen, so only counts are logged.
            let message = format!(
                "A request ended {} after {} steps in {:.1} s",
                match state.state {
                    Progress::Failed => "with a failure",
                    Progress::Stopped => "with a stop",
                    _ => "normally",
                },
                state.steps.len(),
                start.elapsed().as_secs_f64()
            );
            let failed = state.state == Progress::Failed;
            let level = if failed {
                log::Level::Error
            } else {
                log::Level::Info
            };
            // The reply is the reason then, which Conch or the program of the assistant wrote.
            let reason = failed.then(|| trace::plain(&state.reply));
            log::record(level, "computer use", &message, reason.as_deref());
        }
    }
}
/// Whether `whole` says all of `words` first, because the user went on speaking.
fn goes_on(words: &str, whole: &str) -> bool {
    let count = words.split_whitespace().count();
    count > 0 && listen::settled(words, whole).split_whitespace().count() == count
}
/// Carries out one request. Returns false when it panicked; the thread and the next request
/// go on.
fn run<D: Desktop, B: Brain>(
    agent: &mut Agent<D, B>,
    request: &str,
    epoch: u64,
    said: Said,
) -> bool {
    let work = std::panic::AssertUnwindSafe(|| agent.run(request, epoch, said));
    let finished = std::panic::catch_unwind(work).is_ok();
    if !finished {
        agent.rest();
    }
    finished
}
/// Starts the threads that listen, work, and speak, and the widget when computer use is on.
pub fn setup(app: &AppHandle) {
    let (computer, orders) = Computer::new();
    let control = computer.control.clone();
    let (notes, inbox) = channel();
    let _ = computer.notes.set(Mutex::new(notes.clone()));
    let speaks = app.clone();
    let escape = Mutex::new(None);
    let speaking = move |yes: bool| {
        let computer = speaks.state::<Computer>();
        *escape.locked() = yes.then(|| listen::hold_escape(&speaks));
        let _ = speaks.emit("computer-talking", yes);
        computer.talks(yes);
        let board = computer.board.locked().clone();
        let hearing = computer.sight.locked().hearing();
        stir(&speaks, board.needs(), hearing, board.unread());
    };
    let voice = speech::Neural::new(app.state::<AppState>().data.clone());
    let speaker = Speaker::start(voice, speech::Speakers, speaking);
    let _ = computer.speaker.set(speaker);
    app.manage(computer);
    app.manage(marks::Marks::default());
    listen::start(app, notes, inbox);
    let (held, watched) = (control.clone(), app.clone());
    std::thread::spawn(move || {
        hand::watch(&held, || {
            watched.state::<Computer>().board.locked().state == Progress::Working
        });
    });
    let handle = app.clone();
    std::thread::spawn(move || {
        let (heard, ruled, busy) = (handle.clone(), handle.clone(), handle.clone());
        let (drawn, answered, owned) = (handle.clone(), handle.clone(), handle.clone());
        let (known, remembered, shooting) = (handle.clone(), handle.clone(), handle.clone());
        let host = Host {
            report: Box::new(move |event| {
                let needs_user = heard.state::<Computer>().shows(&event);
                let (ended, asks) = (
                    event == agent::Event::Idle { latest: true },
                    matches!(event, agent::Event::Ask(_)),
                );
                if let Some(board) = heard.state::<Computer>().hear(event) {
                    show(&heard, &board);
                    if needs_user {
                        widget::reveal(&heard);
                    }
                    if ended && !board.early {
                        answer(&heard, &board.reply);
                    } else if asks {
                        heard.state::<Computer>().note(Note::Asking);
                        answer(&heard, "I need your approval.");
                    }
                }
            }),
            rules: Box::new(move || {
                let state = ruled.state::<AppState>();
                let inner = state.inner.locked();
                inner.settings.computer_use.rules()
            }),
            dictating: Box::new(move || dictating(&busy)),
            draw: Box::new(move |mark, go| {
                let state = drawn.state::<AppState>();
                let allowed = state.inner.locked().settings.computer_use.draw;
                if mark.is_some() && !allowed {
                    return Err("the user turned off drawing".into());
                }
                marks::show(&drawn, mark, go)
            }),
            answer: Box::new(move |window, text, go| {
                let state = answered.state::<AppState>();
                let size = state.inner.locked().settings.computer_use.answer_size();
                marks::answer(&answered, window, text, size, go)
            }),
            own: Box::new(move |own| own_widget(&owned, own)),
            memory: Box::new(move || {
                let state = known.state::<AppState>();
                let inner = state.inner.locked();
                let settings = &inner.settings.computer_use;
                let memories = settings.remember.then(|| settings.memories.clone());
                memories.unwrap_or_default()
            }),
            shoot: Box::new(move |shot, capture, go| shot::take(&shooting, shot, capture, go)),
            remember: Box::new(move |text| {
                change(&remembered, |settings| {
                    if settings.remember {
                        memory::add(&mut settings.memories, text)
                    } else {
                        Err("the user turned off remembering".into())
                    }
                })
            }),
        };
        let app = handle.clone();
        let keyboard = Box::new(move |lend| widget::lend_keyboard(&app, lend));
        let app = handle.clone();
        let quick = Box::new(move || {
            let state = app.state::<AppState>();
            state.inner.locked().settings.computer_use.quick
        });
        let desktop = Cua::new(keyboard, quick);
        let mut agent = Agent::new(desktop, Brains::default(), control, host);
        work(&handle, &orders, &mut agent);
    });
    let settings = app.state::<AppState>().inner.locked().settings.clone();
    shot::sweep(&std::env::temp_dir());
    wake::sweep(
        &app.state::<AppState>().data,
        &settings.computer_use.wake_models,
    );
    configured(app);
    let Some(key) = settings.computer_use.key() else {
        return;
    };
    let failed = match widget::create(app) {
        Err(error) => Some(error),
        Ok(()) => match NativeRegistry::find(app).map(|mut keys| register(&mut keys, key)) {
            Some(Ok(())) => None,
            Some(Err(_)) => Some(
                "The computer use shortcut is in use. Choose another under Controls on Computer use"
                    .into(),
            ),
            None => Some("The computer use shortcut is unavailable".into()),
        },
    };
    if let Some(error) = failed {
        log::error("computer use", &error);
        app.state::<AppState>().inner.locked().error = error;
    }
}
fn register(registry: &mut impl Registry, key: &str) -> Result<(), String> {
    registry.register(key.parse().map_err(|_| "Invalid shortcut")?)
}
/// The shortcut of computer use went down or up.
pub fn key(app: &AppHandle, down: bool) {
    app.state::<Computer>().note(Note::Key(down));
}
/// Follows the settings about listening. Call it after they changed.
pub fn configured(app: &AppHandle) {
    let settings = app.state::<AppState>().inner.locked().settings.clone();
    widget::configure(app, &settings.computer_use);
    let computer = app.state::<Computer>();
    let choices = settings.computer_use.choices();
    if std::mem::replace(&mut *computer.choices.locked(), choices.clone()) != choices {
        let message = "Computer use settings";
        log::record(log::Level::Info, "computer use", message, Some(&choices));
    }
    let options = settings
        .computer_use
        .enabled
        .then(|| settings.computer_use.options());
    let before = std::mem::replace(&mut *computer.device.locked(), settings.microphone.clone());
    if before != settings.microphone {
        computer.note(Note::Device);
    }
    computer.note(Note::Configure(options));
}
/// Ends everything that computer use does: the request that runs, the one that is spoken, what
/// Conch says, and what it shows on the screen.
pub fn stop(app: &AppHandle) {
    let computer = app.state::<Computer>();
    if let Some(board) = computer.stop() {
        show(app, &board);
    }
    computer.note(Note::Cancel);
    computer.hush();
    marks::clear(app);
}
/// Escape also gives the keyboard back to the app that had it before the widget.
pub fn escape(app: &AppHandle) {
    stop(app);
    widget::release(app);
}
/// Hides the widget and turns off a microphone that stays open. A request that runs goes on.
fn hide(app: &AppHandle) {
    let computer = app.state::<Computer>();
    computer.withdraw();
    computer.control.drafting(false);
    computer.note(Note::Hidden);
    widget::hide(app);
}
/// Changes the settings of computer use that no other part of Conch follows, and saves them.
fn change<T>(
    app: &AppHandle,
    edit: impl FnOnce(&mut ComputerUse) -> Result<T, String>,
) -> Result<T, String> {
    let state = app.state::<AppState>();
    let mut inner = state.inner.locked();
    let mut settings = inner.settings.clone();
    let done = edit(&mut settings.computer_use)?;
    if settings != inner.settings {
        crate::storage::save(&state.data, &settings)?;
        inner.settings = settings;
    }
    Ok(done)
}
/// Does what the assistant was asked to do to the widget.
fn own_widget(app: &AppHandle, own: Own) -> Result<(), String> {
    let computer = app.state::<Computer>();
    if own != Own::Close && !computer.sight.locked().open {
        return Err("the microphone is not open, so nothing is heard".into());
    }
    match own {
        Own::Mute => computer.note(Note::Mute),
        Own::Off => computer.note(Note::Hidden),
        Own::Close => {
            {
                // A request that came meanwhile keeps its widget.
                let _board = computer.board.locked();
                if !computer.control.current(computer.running.load(SeqCst)) {
                    return Err("another request came".into());
                }
                computer.closed.store(true, SeqCst);
            }
            hide(app);
        }
    }
    Ok(())
}
fn enabled(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.inner.locked().settings.computer_use.enabled
}

/// What computer use needs on this Mac.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Needs {
    pub driver: bool,
    /// Whether the driver may use the mouse and keyboard.
    pub accessibility: bool,
    /// Whether the driver may see the screen.
    pub screen: bool,
    /// Whether the assistant that the user chose can work.
    pub assistant: bool,
    /// Whether Conch may hear what the Mac plays. Nothing needs it but an open microphone.
    pub sound: ears::Access,
    /// Why the assistant cannot work.
    pub problem: String,
}
/// Why the Hermes server at `address` cannot do the work. The key goes only to the address that
/// the user `saved`, because one that is still being typed can be anyone's.
fn hermes_problem(address: &str, saved: &str) -> Option<String> {
    match hermes::address(address) {
        Err(problem) => Some(problem),
        Ok(_) if address.trim() != saved => {
            Some("Save your changes, and Conch checks this address".into())
        }
        Ok(_) => hermes::problem(saved),
    }
}
impl Needs {
    fn read(assistant: Choice, hermes: &str, saved: &str) -> Self {
        let driver = driver::program().is_some();
        // A driver that fails to answer has no access to show.
        let (accessibility, screen) = if driver {
            Cua::default().permissions().unwrap_or_default()
        } else {
            (false, false)
        };
        let installed = |assistant: Assistant| match assistant.executable() {
            Some(_) => None,
            None => Some(format!("Install {} first", assistant.name())),
        };
        let problem = match assistant {
            Choice::Claude => installed(Assistant::Claude),
            Choice::Codex => installed(Assistant::Codex),
            Choice::Hermes => hermes_problem(hermes, saved),
        };
        Self {
            driver,
            accessibility,
            screen,
            assistant: problem.is_none(),
            sound: ears::access(),
            problem: problem.unwrap_or_default(),
        }
    }
    /// The first thing that is missing, as an instruction.
    fn missing(&self) -> Option<&str> {
        if !self.driver {
            Some("Download Cua Driver first")
        } else if !self.accessibility {
            Some("Allow Accessibility for Cua Driver first")
        } else if !self.screen {
            Some("Allow Screen Recording for Cua Driver first")
        } else if !self.assistant {
            Some(&self.problem)
        } else {
            None
        }
    }
}
async fn background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "Computer use failed".into())
}

#[tauri::command]
pub async fn computer_needs(
    app: AppHandle,
    assistant: Choice,
    hermes: String,
) -> Result<Needs, String> {
    let settings = app.state::<AppState>().inner.locked().settings.clone();
    background(move || Needs::read(assistant, &hermes, &settings.computer_use.hermes)).await
}
/// Downloads and installs Cua Driver.
#[tauri::command]
pub async fn computer_driver(app: AppHandle) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Computer use needs a Mac".into());
    }
    if app.state::<Computer>().installing.swap(true, SeqCst) {
        return Err("Cua Driver is already being downloaded".into());
    }
    let handle = app.clone();
    let result = background(move || {
        let data = handle.state::<AppState>().data.clone();
        driver::install(&data, |done, total| {
            let _ = handle.emit("driver-progress", (done, total));
        })
    })
    .await
    .and_then(|result| result);
    app.state::<Computer>().installing.store(false, SeqCst);
    match &result {
        Ok(()) => log::info("computer use", "Installed Cua Driver"),
        Err(error) => log::error("computer use", error),
    }
    result
}
/// Opens the driver's guide to its two permissions.
#[tauri::command]
pub fn computer_grant() -> Result<(), String> {
    driver::grant()
}
/// Asks for access to what the Mac plays, or opens its place in System Settings.
#[tauri::command]
pub fn computer_sound() {
    ears::ask();
}
/// Turns computer use on or off.
#[tauri::command]
pub async fn computer_enable(app: AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        if !cfg!(target_os = "macos") {
            return Err("Computer use needs a Mac".into());
        }
        let settings = app.state::<AppState>().inner.locked().settings.clone();
        let chosen = settings.computer_use;
        let needs = computer_needs(app.clone(), chosen.assistant, chosen.hermes).await?;
        if let Some(missing) = needs.missing() {
            return Err(missing.into());
        }
        widget::create(&app)?;
    }
    // Registering a shortcut waits for the main thread and holds the lock the main thread
    // takes, so it happens there.
    let (send, changed) = channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = send.send(app::change_shortcut(
            &handle,
            |settings| settings.computer_use.enabled = enabled,
            |settings| settings.computer_use.key(),
        ));
    })
    .map_err(|_| "Computer use failed")?;
    background(move || changed.recv().map_err(|_| "Computer use failed")).await???;
    if !enabled {
        stop(&app);
        hide(&app);
        // A thread that has ended has nothing to rest.
        let _ = app.state::<Computer>().order(Order::Rest);
    }
    configured(&app);
    let message = if enabled { "Turned on" } else { "Turned off" };
    log::info("computer use", message);
    Ok(())
}
#[tauri::command]
pub fn computer_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    app::change_shortcut(
        &app,
        |settings| settings.computer_use.shortcut = shortcut,
        |settings| settings.computer_use.key(),
    )?;
    configured(&app);
    Ok(())
}
#[tauri::command]
pub fn computer_open(app: AppHandle) -> Result<(), String> {
    if !enabled(&app) {
        return Err("Turn on computer use first".into());
    }
    widget::reveal(&app);
    Ok(())
}
#[tauri::command]
pub fn computer_drag(app: AppHandle) {
    widget::drag(&app);
}
#[tauri::command]
pub fn computer_hide(app: AppHandle) {
    hide(&app);
}
/// The user is done with the widget's text field.
#[tauri::command]
pub fn computer_release(app: AppHandle) {
    widget::release(&app);
}
#[tauri::command]
pub fn computer_fit(app: AppHandle, small: bool, height: f64) {
    widget::fit(&app, small, height);
}
#[tauri::command]
pub fn computer_look() -> widget::Look {
    widget::look()
}
#[tauri::command]
pub fn computer_state(computer: State<'_, Computer>) -> Board {
    computer.board.locked().clone()
}
#[tauri::command]
pub fn computer_submit(app: AppHandle, request: String) -> Result<(), String> {
    if !enabled(&app) {
        return Err("Turn on computer use first".into());
    }
    let board = app.state::<Computer>().submit(&request)?;
    show(&app, &board);
    Ok(())
}
/// How many seconds the widget keeps an answer, or 0 when it keeps it until the next one.
#[tauri::command]
pub fn computer_linger(state: State<'_, AppState>) -> u32 {
    state.inner.locked().settings.computer_use.linger
}
/// Empties the widget after a request that has ended. The conversation goes on.
#[tauri::command]
pub fn computer_clear(app: AppHandle) {
    let computer = app.state::<Computer>();
    let mut board = computer.board.locked();
    if board.clear() {
        show(&app, &board);
    }
}
/// Forgets what Conch remembers since the last request.
#[tauri::command]
pub fn computer_forget(app: AppHandle) -> Result<(), String> {
    let saved = app.state::<Computer>().board.locked().saved.clone();
    change(&app, |settings| {
        settings.memories.retain(|memory| *memory != saved);
        Ok(())
    })?;
    let computer = app.state::<Computer>();
    let mut board = computer.board.locked();
    board.saved.clear();
    show(&app, &board);
    Ok(())
}
/// The Stop button, which does the same as Escape. A microphone that stays open goes on.
#[tauri::command]
pub fn computer_stop(app: AppHandle) {
    stop(&app);
}
/// Turns off a microphone that stays open.
#[tauri::command]
pub fn computer_mic_off(computer: State<'_, Computer>) {
    computer.withdraw();
    computer.note(Note::Hidden);
}
/// Pauses the request while the user types the next one.
#[tauri::command]
pub fn computer_drafting(computer: State<'_, Computer>, yes: bool) {
    computer.control.drafting(yes);
    if yes {
        // Whoever types has stopped speaking.
        computer.withdraw();
        computer.note(Note::Cancel);
        computer.hush();
    }
}
#[tauri::command]
pub fn computer_voice(computer: State<'_, Computer>) -> Sight {
    computer.sight.locked().clone()
}
/// The microphone button of the widget.
#[tauri::command]
pub fn computer_listen(computer: State<'_, Computer>) {
    computer.note(Note::Button);
}
/// What the settings of computer use offer.
#[derive(Serialize)]
pub struct Choices {
    /// The installed applications, to name one in a rule.
    apps: Vec<String>,
    codex_models: &'static [AssistantModel],
    voices: &'static [speech::Voice],
    /// Whether the neural voice is downloaded, and how many bytes it has.
    speech: bool,
    speech_size: u64,
}
#[tauri::command]
pub fn computer_choices(state: State<'_, AppState>) -> Choices {
    let mut apps = listen::installed_apps();
    apps.sort_by_key(|app| app.to_lowercase());
    apps.dedup();
    Choices {
        apps,
        codex_models: &codex::MODELS,
        voices: &speech::VOICES,
        speech: speech::installed(&state.data),
        speech_size: speech::size(),
    }
}
/// Downloads the neural voice.
#[tauri::command]
pub async fn computer_speech(app: AppHandle) -> Result<(), String> {
    if app.state::<Computer>().fetching.swap(true, SeqCst) {
        return Err("The voice is already being downloaded".into());
    }
    let handle = app.clone();
    let result = background(move || {
        let data = handle.state::<AppState>().data.clone();
        speech::install(&data, |done, total| {
            let _ = handle.emit("speech-progress", (done, total));
        })
    })
    .await
    .and_then(|result| result);
    app.state::<Computer>().fetching.store(false, SeqCst);
    match &result {
        Ok(()) => log::info("computer use", "Installed the voice"),
        Err(error) => log::error("computer use", error),
    }
    result
}
/// Speaks a sentence with the voice of a draft of the settings.
#[tauri::command]
pub fn computer_sample(
    app: AppHandle,
    voice: String,
    quality: speech::Quality,
) -> Result<(), String> {
    if !speech::VOICES.iter().any(|offered| offered.id == voice) {
        return Err("Unknown voice".into());
    }
    let state = app.state::<AppState>();
    let mut settings = state.inner.locked().settings.clone();
    (settings.computer_use.voice, settings.computer_use.quality) = (voice, quality);
    let words = "Maya asked to meet at seven thirty on Friday. I wrote a reply for you to check.";
    say(&app, words, &settings);
    Ok(())
}
/// Copies an openWakeWord file that the user chooses and returns its wake word, which the
/// settings do not hold yet, or nothing when they choose none.
#[tauri::command]
pub async fn computer_wake_model(app: AppHandle) -> Result<Option<WakeModel>, String> {
    use tauri_plugin_dialog::DialogExt;
    background(move || {
        let chosen = app
            .dialog()
            .file()
            .set_title("Choose an openWakeWord file")
            .add_filter("openWakeWord", &["onnx"])
            .blocking_pick_file();
        let Some(path) = chosen else {
            return Ok(None);
        };
        let path = path.into_path().map_err(|_| "Cannot read this file")?;
        wake::import(&app.state::<AppState>().data, &path).map(Some)
    })
    .await?
}
/// Why Jev cannot be used, or nothing when it can.
#[tauri::command]
pub async fn computer_judge() -> Result<Option<String>, String> {
    background(judge::problem).await
}
#[tauri::command]
pub fn computer_answer(app: AppHandle, question: u64, yes: bool) {
    // The click gave the widget the keyboard, which the app that waits for the answer needs.
    widget::release(&app);
    app.state::<Computer>().control.answer(question, yes);
}

#[cfg(test)]
mod tests {
    use super::agent::{Event, Phase};
    use super::*;

    /// The end of the request would bring back a widget that the user asked to close.
    #[test]
    fn what_conch_said_between_two_looks_counts() {
        let (computer, _orders) = Computer::new();
        let before = Instant::now();
        assert!(!computer.talked(before));
        computer.talks(true);
        computer.talks(false);
        assert!(!computer.talking() && computer.talked(before));
        assert!(!computer.talked(Instant::now() + Duration::from_millis(1)));
    }
    #[test]
    fn a_widget_that_the_assistant_closed_stays_closed_until_the_next_request() {
        let (computer, _orders) = Computer::new();
        let end = Event::Idle { latest: true };
        computer.submit("close the widget").unwrap();
        computer.board.locked().reply = "Bye.".into();
        computer.closed.store(true, SeqCst);
        assert!(!computer.shows(&Event::Say("ok".into())));
        assert!(!computer.shows(&end));
        assert!(computer.shows(&end));
        computer.closed.store(true, SeqCst);
        computer.submit("write to Maya").unwrap();
        computer.board.locked().reply = "Written.".into();
        assert!(computer.shows(&end));
    }
    #[test]
    fn the_log_gets_the_choices_and_none_of_the_users_words() {
        let private = || "Maya".to_string();
        let settings = ComputerUse {
            context: private(),
            memories: vec![private()],
            wake_words: vec![private()],
            hermes: private(),
            apps: vec![safety::AppRule {
                name: private(),
                access: safety::Access::Blocked,
            }],
            ..ComputerUse::default()
        };
        let choices = settings.choices();
        assert!(!choices.contains("Maya"), "{choices}");
        assert!(!choices.contains("null"), "{choices}");
        assert!(choices.contains("\nassistant claude\n"), "{choices}");
        assert!(choices.contains("\njudge "), "{choices}");
    }
    #[test]
    fn an_end_without_words_does_not_bring_the_widget_back() {
        let (computer, _orders) = Computer::new();
        let end = Event::Idle { latest: true };
        computer.submit("play the video").unwrap();
        assert!(!computer.shows(&end));
        computer.board.locked().saved = "I take the 9:10".into();
        assert!(computer.shows(&end));
    }
    #[test]
    fn events_of_a_request_that_was_replaced_or_stopped_do_not_count() {
        let (computer, orders) = Computer::new();
        computer.submit("write to Maya").unwrap();
        let Ok(Order::Run { epoch: first, .. }) = orders.try_recv() else {
            panic!("the request was not ordered");
        };
        computer.running.store(first, SeqCst);
        let say = |text: &str| Event::Say(text.into());
        assert_eq!(computer.hear(say("Writing.")).unwrap().reply, "Writing.");

        computer.submit(" no, to Noah ").unwrap();
        assert_eq!(computer.hear(say("Wrote to Maya.")), None);
        assert_eq!(computer.hear(Event::Idle { latest: false }), None);
        assert_eq!(computer.board.locked().state, Progress::Working);
        let Ok(Order::Run { request, epoch, .. }) = orders.try_recv() else {
            panic!("the request was not ordered");
        };
        assert_eq!(request, "no, to Noah");
        computer.running.store(epoch, SeqCst);
        assert!(computer.hear(Event::Phase(Phase::Looking)).is_some());

        assert_eq!(computer.stop().unwrap().state, Progress::Stopped);
        assert_eq!(computer.hear(say("Wrote to Noah.")), None);
        assert_eq!(computer.stop(), None);
        assert_eq!(computer.board.locked().reply, "");
    }
    #[test]
    fn a_request_is_refused_when_nothing_can_carry_it_out() {
        let (computer, orders) = Computer::new();
        drop(orders);
        assert!(computer.submit("write to Maya").is_err());
        assert_eq!(computer.board.locked().state, Progress::Idle);
    }
    #[test]
    fn a_request_that_panics_does_not_end_the_thread() {
        /// Panics in the first turn and records the later ones.
        struct Broken(Arc<Mutex<Vec<String>>>);
        impl Brain for Broken {
            fn turn(
                &mut self,
                message: brain::Message,
                follow: &mut dyn brain::Follow,
            ) -> Result<(), String> {
                let turns = {
                    let mut heard = self.0.locked();
                    heard.push(message.text);
                    heard.len()
                };
                assert!(turns > 1, "broken");
                follow.line(r#"{"do":"done","say":"ok"}"#);
                Ok(())
            }
        }
        let host = Host {
            report: Box::new(|_| ()),
            rules: Box::new(Default::default),
            dictating: Box::new(|| false),
            draw: Box::new(|_, _| Ok(true)),
            answer: Box::new(|_, text, _| agent::Answer {
                text: text.into(),
                onscreen: false,
            }),
            own: Box::new(|_| Ok(())),
            memory: Box::new(Vec::new),
            remember: Box::new(|text| Ok(Some(text.into()))),
            shoot: Box::new(|_, _, _| Ok(String::new())),
        };
        let heard = Arc::new(Mutex::new(vec![]));
        let brain = Broken(heard.clone());
        let mut agent = Agent::new(fake::Fake::default(), brain, Arc::default(), host);
        assert!(!run(&mut agent, "write to Maya", 0, Said::Whole));
        assert!(run(&mut agent, "write to Noah", 0, Said::Whole));
        assert!(heard.locked()[1].contains("User: write to Noah"));
    }
    #[test]
    fn spoken_words_are_dropped_once_the_user_has_called_them_off() {
        for call_off in [
            |computer: &Computer| computer.withdraw(),
            |computer: &Computer| drop(computer.stop()),
        ] {
            let (computer, orders) = Computer::new();
            let before = computer.control.withdrawals();
            call_off(&computer);
            assert!(
                computer
                    .place("write to Maya", Said::Whole, Some(before))
                    .is_err()
            );
            assert!(orders.try_recv().is_err());
            assert_eq!(computer.board.locked().state, Progress::Idle);
            let now = Some(computer.control.withdrawals());
            assert!(computer.place("write to Maya", Said::Whole, now).is_ok());
        }
    }
    #[test]
    fn unfinished_words_replace_nothing_and_leave_nothing_behind() {
        let (computer, orders) = Computer::new();
        assert_eq!(computer.drop_unfinished(), None);
        computer
            .place("open the notes", Said::Unfinished, None)
            .unwrap();
        assert_eq!(*computer.last.locked(), "");
        assert!(computer.board.locked().early);
        let Ok(Order::Run { epoch, .. }) = orders.try_recv() else {
            panic!("the request was not ordered");
        };
        assert!(computer.control.current(epoch));
        // The user said nothing that was meant for Conch after all.
        let board = computer.drop_unfinished().unwrap();
        assert_eq!((board.state, board.early), (Progress::Idle, false));
        assert!(!computer.control.current(epoch));

        computer.submit("write to Maya").unwrap();
        let refused = computer.place("open the notes", Said::Unfinished, None);
        assert!(refused.is_err());
        assert_eq!(*computer.last.locked(), "write to Maya");
        assert_eq!(computer.drop_unfinished(), None);
        assert_eq!(computer.board.locked().state, Progress::Working);
    }
    #[test]
    fn a_whole_request_that_goes_on_from_the_unfinished_words_lets_them_finish() {
        let (computer, orders) = Computer::new();
        let run = |orders: &Receiver<Order>| match orders.try_recv() {
            Ok(Order::Run { epoch, .. }) => epoch,
            _ => panic!("the request was not ordered"),
        };
        computer
            .place("Open the notes and", Said::Unfinished, None)
            .unwrap();
        let early = run(&orders);
        computer
            .place("open the notes, and write hello", Said::Whole, None)
            .unwrap();
        assert_eq!(run(&orders), early);
        assert!(computer.control.current(early));
        assert!(computer.control.went_on());
        assert!(!computer.board.locked().early);

        // The user said something else in the end, so the first words count for nothing.
        computer
            .place("Open the mail and", Said::Unfinished, None)
            .unwrap_err();
        computer.control.stop();
        *computer.board.locked() = Board::default();
        computer
            .place("Open the mail and", Said::Unfinished, None)
            .unwrap();
        let early = run(&orders);
        computer
            .place("open the notes instead", Said::Whole, None)
            .unwrap();
        assert_ne!(run(&orders), early);
        assert!(!computer.control.current(early));
        assert!(!computer.control.went_on());
    }
    #[test]
    fn the_judge_never_gets_words_that_were_for_someone_else_as_the_last_request() {
        let (computer, _orders) = Computer::new();
        computer
            .place("did you feed the cat", Said::Overheard, None)
            .unwrap();
        assert_eq!(*computer.last.locked(), "did you feed the cat");
        let epoch = computer.control.interrupt();
        computer.running.store(epoch, SeqCst);
        computer.hear(Event::Ignored).unwrap();
        assert_eq!(*computer.last.locked(), "");
    }
    #[test]
    fn hermes_gets_only_whole_requests() {
        let early = |assistant, early| {
            let settings = ComputerUse {
                assistant,
                early,
                ..ComputerUse::default()
            };
            settings.early()
        };
        assert_eq!(early(Choice::Claude, Early::Act), Early::Act);
        assert_eq!(early(Choice::Hermes, Early::Act), Early::Prepare);
        assert_eq!(early(Choice::Hermes, Early::Nothing), Early::Nothing);
    }
    #[test]
    fn the_hermes_key_goes_only_to_the_saved_address() {
        let saved = "http://127.0.0.1:8642";
        let typed = hermes_problem("http://127.0.0.1:9", saved).unwrap();
        assert!(typed.contains("Save"), "{typed}");
        assert!(
            !hermes_problem("not an address", saved)
                .unwrap()
                .contains("Save")
        );
    }
    #[test]
    fn settings_keep_usable_wake_word_files_and_a_short_text_about_the_user() {
        let model = |file: &str, name: &str| WakeModel {
            file: file.into(),
            name: name.into(),
        };
        let file = format!("{}.onnx", uuid::Uuid::new_v4());
        let mut settings = ComputerUse {
            context: format!("  {}", "\u{e9}".repeat(CONTEXT + 1)),
            wake_models: vec![model(&file, " Hey Conch "), model("../a.onnx", "No")],
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.context.chars().count(), CONTEXT);
        assert_eq!(settings.wake_models, [model(&file, "Hey Conch")]);
    }
    #[test]
    fn only_the_chosen_kind_of_wake_word_is_listened_for() {
        let model = WakeModel {
            file: format!("{}.onnx", uuid::Uuid::new_v4()),
            name: "Hey Conch".into(),
        };
        let mut settings = ComputerUse {
            wake: true,
            wake_models: vec![model.clone()],
            ..Default::default()
        };
        let conch = Phrase::new("Hey Conch").unwrap();
        let typed = settings.options();
        assert_eq!(typed.phrases, [Phrase::new(WAKE_WORD).unwrap()]);
        assert_eq!((typed.named.len(), &*typed.name), (0, WAKE_WORD));
        assert_eq!(settings.wake_sources(), (&[WAKE_WORD.into()][..], &[][..]));

        settings.wake_by = WakeBy::File;
        let file = settings.options();
        assert_eq!((file.phrases.len(), &*file.name), (0, "Hey Conch"));
        assert_eq!(file.named, [conch]);
        assert_eq!(settings.wake_sources(), (&[][..], &[model][..]));

        // Without a file there is nothing to hear, and no phrase takes its place.
        settings.wake_models.clear();
        settings.normalize();
        let none = settings.options();
        assert!(!none.wake && none.phrases.is_empty() && none.name.is_empty());
        assert_eq!(settings.wake_words, [WAKE_WORD]);
    }
    #[test]
    fn an_empty_or_huge_request_is_refused_and_stops_nothing() {
        let (computer, orders) = Computer::new();
        computer.submit("write to Maya").unwrap();
        assert!(computer.submit(" \n").is_err());
        assert!(computer.submit(&"a".repeat(REQUEST_LIMIT + 1)).is_err());
        assert_eq!(computer.board.locked().state, Progress::Working);
        assert!(orders.try_recv().is_ok() && orders.try_recv().is_err());
    }
    #[test]
    fn the_first_missing_need_is_named() {
        let mut needs = Needs {
            driver: false,
            accessibility: false,
            screen: false,
            assistant: false,
            sound: ears::Access::Denied,
            problem: "Install Claude Code first".into(),
        };
        let mut named = vec![];
        for step in 0..5 {
            named.push(needs.missing().unwrap_or("nothing").to_string());
            match step {
                0 => needs.driver = true,
                1 => needs.accessibility = true,
                2 => needs.screen = true,
                _ => needs.assistant = true,
            }
        }
        assert_eq!(
            named,
            [
                "Download Cua Driver first",
                "Allow Accessibility for Cua Driver first",
                "Allow Screen Recording for Cua Driver first",
                "Install Claude Code first",
                "nothing"
            ]
        );
    }
    #[test]
    fn answers_are_small_until_the_user_chooses_another_size() {
        let read = |text: &str| serde_json::from_str::<ComputerUse>(text).unwrap();
        assert_eq!(read("{}").answer_size(), Some(AnswerSize::Small));
        let chosen = read(r#"{"answer_size": "large"}"#);
        assert_eq!(chosen.answer_size(), Some(AnswerSize::Large));
        // In the widget, they have the size of its other words.
        let widget = read(r#"{"answer_size": "large", "answers": "widget"}"#);
        assert_eq!(widget.answer_size(), None);
    }
    #[test]
    fn settings_drop_an_unknown_model_and_a_rule_without_a_name() {
        let rule = |name: &str| safety::AppRule {
            name: name.into(),
            access: safety::Access::Blocked,
        };
        let mut settings = ComputerUse {
            model: "gone".into(),
            linger: 7,
            access: safety::Access::Free,
            careful: safety::Access::Free,
            apps: vec![rule(" Mail "), rule("  ")],
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.model, "claude-opus-5-5");
        assert_eq!(settings.linger, 30);
        assert_eq!(settings.apps, [rule("Mail")]);
        assert!(settings.rules().blocked("Mail"));
        // Never asking is a choice for one app.
        assert_eq!(settings.access, safety::Access::Sensitive);
        assert_eq!(settings.careful, safety::Access::Every);
        assert_eq!(settings.key(), None);
    }
    #[test]
    fn settings_keep_only_wake_words_that_can_be_heard_and_never_none() {
        let kept = |words: &[&str]| {
            let mut settings = ComputerUse {
                wake_words: words.iter().map(|word| word.to_string()).collect(),
                codex_model: "gone".into(),
                voice: "gone".into(),
                ..Default::default()
            };
            settings.normalize();
            assert_eq!(settings.codex_model, codex::MODELS[0].id);
            assert_eq!(settings.voice, speech::VOICES[0].id);
            assert_eq!(settings.options().phrases.len(), settings.wake_words.len());
            settings.wake_words
        };
        assert_eq!(
            kept(&[
                "  Hey   Conch ",
                "...",
                "hey conch",
                "Okay Friday",
                &"a".repeat(41)
            ]),
            ["Hey Conch", "Okay Friday"]
        );
        assert_eq!(kept(&[" ", "!"]), [WAKE_WORD]);
        let many: Vec<String> = (b'a'..=b'z')
            .map(|c| format!("Hey {}", (c as char).to_string().repeat(3)))
            .collect();
        let many: Vec<&str> = many.iter().map(|word| &**word).collect();
        assert_eq!(kept(&many).len(), WAKE_WORDS);
    }
}

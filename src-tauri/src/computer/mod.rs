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
#[cfg(test)]
mod fake;
pub mod hermes;
pub mod listen;
pub mod marks;
pub mod phrase;
pub mod safety;
pub mod speech;
pub mod voice;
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
use agent::{Agent, Control, Host};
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

/// How long the assistant and the driver stay running after a request.
const REST: Duration = Duration::from_secs(600);
/// The longest request, in bytes.
const REQUEST_LIMIT: usize = 20_000;
const WAKE_WORD: &str = "Hey Jarvis";
/// The most wake words, and the longest one in characters.
const WAKE_WORDS: usize = 8;
const WAKE_LENGTH: usize = 40;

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
    pub listening: voice::Listening,
    /// What the user says first in open mic.
    pub wake_words: Vec<String>,
    pub sensitivity: phrase::Sensitivity,
    /// Whether a request right after an answer needs no wake word.
    pub follow_up: bool,
    /// Whether Conch opens apps and reads windows before the user has finished speaking.
    pub early: bool,
    /// Whether an answer can circle things on the screen.
    pub point: bool,
    /// Whether answers are spoken too.
    pub speak: bool,
    /// The voice of spoken answers, or `system` for the one of macOS.
    pub voice: String,
    pub quality: speech::Quality,
    /// The access of every application without a rule.
    pub access: safety::Access,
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
            listening: voice::Listening::default(),
            wake_words: vec![WAKE_WORD.into()],
            sensitivity: phrase::Sensitivity::default(),
            follow_up: true,
            early: true,
            point: true,
            speak: false,
            voice: speech::VOICES[0].id.into(),
            quality: speech::Quality::default(),
            access: safety::Access::default(),
            apps: vec![],
        }
    }
}
impl ComputerUse {
    /// The shortcut to register, while computer use is on.
    pub fn key(&self) -> Option<&str> {
        self.enabled.then_some(&self.shortcut)
    }
    pub fn rules(&self) -> safety::Rules {
        safety::Rules {
            access: self.access,
            apps: self.apps.clone(),
        }
    }
    /// How Conch listens.
    pub fn options(&self) -> voice::Options {
        voice::Options {
            mode: self.listening,
            phrases: self
                .wake_words
                .iter()
                .filter_map(|w| Phrase::new(w))
                .collect(),
            sensitivity: self.sensitivity,
            follow_up: self.follow_up,
            wake: self.wake_words.first().cloned().unwrap_or_default(),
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
        if self.wake_words.is_empty() {
            self.wake_words = default.wake_words;
        }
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
    },
    Run {
        request: String,
        epoch: u64,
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
    /// How many hold Escape: the request that runs and the one that is spoken. The main thread
    /// never locks it.
    escape: Mutex<usize>,
    /// What the widget shows of the listening.
    sight: Mutex<Sight>,
    notes: OnceLock<Mutex<Sender<Note>>>,
    /// The microphone that listening was set up with.
    device: Mutex<String>,
    speaker: OnceLock<Speaker>,
    /// Whether Conch speaks, and whether it was told to be quiet.
    talking: AtomicBool,
    hushed: AtomicBool,
    fetching: AtomicBool,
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
            escape: Mutex::default(),
            sight: Mutex::default(),
            notes: OnceLock::new(),
            device: Mutex::default(),
            speaker: OnceLock::new(),
            talking: AtomicBool::new(false),
            hushed: AtomicBool::new(false),
            fetching: AtomicBool::new(false),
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
    /// Ends what Conch says.
    fn hush(&self) {
        self.hushed.store(true, SeqCst);
        if let Some(speaker) = self.speaker.get() {
            speaker.stop();
        }
    }
    fn say(&self, text: &str, settings: &Settings, data: &Path) {
        if let Some(speaker) = self.speaker.get() {
            self.hushed.store(false, SeqCst);
            speaker.say(text, style(settings, data));
        }
    }
    /// Replaces the request that runs, if any, with a new one.
    fn submit(&self, request: &str) -> Result<Board, String> {
        let request = request.trim();
        if request.is_empty() {
            return Err("Type a request first".into());
        }
        if request.len() > REQUEST_LIMIT {
            return Err("The request is too long".into());
        }
        let mut board = self.board.locked();
        let epoch = self.control.interrupt();
        self.control.drafting(false);
        self.order(Order::Run {
            request: request.into(),
            epoch,
        })?;
        *board = Board::working();
        Ok(board.clone())
    }
    /// Ends the request that runs. Returns nothing when none does.
    fn stop(&self) -> Option<Board> {
        let mut board = self.board.locked();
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
        board.apply(event);
        Some(board.clone())
    }
}

fn show(app: &AppHandle, board: &Board) {
    let _ = app.emit("computer-state", board);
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
/// Speaks the end of a request when the user wants that, and then listens for the next one.
fn answered(app: &AppHandle, board: &Board) {
    let computer = app.state::<Computer>();
    let state = app.state::<AppState>();
    let settings = state.inner.locked().settings.clone();
    if settings.computer_use.speak && !board.reply.is_empty() {
        computer.say(&board.reply, &settings, &state.data);
    } else {
        computer.note(Note::Answered);
    }
}

/// Carries out orders one after the other until Conch quits.
fn work<D: Desktop, B: Brain>(app: &AppHandle, orders: &Receiver<Order>, agent: &mut Agent<D, B>) {
    let computer = app.state::<Computer>();
    let mut used = false;
    let mut escape = None;
    loop {
        let wait = if used { REST } else { Duration::MAX };
        let order = match orders.recv_timeout(wait) {
            Ok(order) => order,
            Err(RecvTimeoutError::Timeout) => Order::Rest,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let settings = app.state::<AppState>().inner.locked().settings.clone();
        let (request, epoch) = match order {
            Order::Run { request, epoch } => (request, epoch),
            Order::Warm { app } => {
                used = true;
                agent.brain.choose(&settings.computer_use);
                let warm = std::panic::AssertUnwindSafe(|| agent.warm(app.as_deref()));
                let _ = std::panic::catch_unwind(warm);
                continue;
            }
            Order::Rest => {
                agent.rest();
                used = false;
                continue;
            }
        };
        used = true;
        agent.brain.choose(&settings.computer_use);
        if settings.computer_use.speak
            && let Some(speaker) = computer.speaker.get()
        {
            speaker.warm();
        }
        computer.running.store(epoch, SeqCst);
        let start = Instant::now();
        let fail = |error: &str| {
            log::error("computer use", error);
            if let Some(board) = computer.hear(agent::Event::Failed(error.into())) {
                show(app, &board);
                widget::reveal(app);
                answered(app, &board);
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
        if !run(agent, &request, epoch) {
            fail("Computer use failed. Send the request again.");
        }
        let state = computer.board.locked().clone();
        if computer.control.current(epoch) || state.state != Progress::Working {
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
            log::info("computer use", &message);
        }
    }
}
/// Carries out one request. Returns false when it panicked; the thread and the next request
/// go on.
fn run<D: Desktop, B: Brain>(agent: &mut Agent<D, B>, request: &str, epoch: u64) -> bool {
    let work = std::panic::AssertUnwindSafe(|| agent.run(request, epoch));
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
        computer.talking.store(yes, SeqCst);
        let finished = computer.board.locked().state != Progress::Working;
        // After a stop, and after the words about a question, no new request is expected.
        if !yes && finished && !computer.hushed.load(SeqCst) {
            computer.note(Note::Answered);
        }
    };
    let voice = speech::Neural::new(app.state::<AppState>().data.clone());
    let speaker = Speaker::start(voice, speech::Speakers, speaking);
    let _ = computer.speaker.set(speaker);
    app.manage(computer);
    app.manage(marks::Marks::default());
    listen::start(app, notes, inbox);
    let handle = app.clone();
    std::thread::spawn(move || {
        let (heard, ruled, busy) = (handle.clone(), handle.clone(), handle.clone());
        let pointed = handle.clone();
        let host = Host {
            report: Box::new(move |event| {
                let needs_user = event.needs_user();
                let (ended, asks) = (
                    event == agent::Event::Idle { latest: true },
                    matches!(event, agent::Event::Ask(_)),
                );
                if let Some(board) = heard.state::<Computer>().hear(event) {
                    show(&heard, &board);
                    if needs_user {
                        widget::reveal(&heard);
                    }
                    if ended {
                        answered(&heard, &board);
                    } else if asks {
                        let state = heard.state::<AppState>();
                        let settings = state.inner.locked().settings.clone();
                        if settings.computer_use.speak {
                            let words = "I need your approval.";
                            heard.state::<Computer>().say(words, &settings, &state.data);
                        }
                    }
                }
            }),
            rules: Box::new(move || {
                let state = ruled.state::<AppState>();
                let inner = state.inner.locked();
                inner.settings.computer_use.rules()
            }),
            dictating: Box::new(move || {
                let state = busy.state::<AppState>();
                let inner = state.inner.locked();
                inner.session.phase != Phase::Idle
            }),
            point: Box::new(move |mark| {
                let state = pointed.state::<AppState>();
                let allowed = state.inner.locked().settings.computer_use.point;
                if mark.is_some() && !allowed {
                    return Err("the user turned off pointing".into());
                }
                marks::show(&pointed, mark)
            }),
        };
        let app = handle.clone();
        let desktop = Cua::new(Box::new(move |lend| widget::lend_keyboard(&app, lend)));
        let mut agent = Agent::new(desktop, Brains::default(), control, host);
        work(&handle, &orders, &mut agent);
    });
    let settings = app.state::<AppState>().inner.locked().settings.clone();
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
    let computer = app.state::<Computer>();
    let options = settings
        .computer_use
        .enabled
        .then(|| settings.computer_use.options());
    let before = std::mem::replace(&mut *computer.device.locked(), settings.microphone.clone());
    if before != settings.microphone {
        // An open microphone starts again with the other device.
        computer.note(Note::Configure(None));
    }
    computer.note(Note::Configure(options));
}
/// Opens the widget with the cursor in it, or hides it when it already has the keyboard.
pub fn toggle(app: &AppHandle) {
    if widget::focused(app) {
        hide(app);
    } else {
        widget::open(app);
    }
}
/// Ends everything that computer use does: the request that runs, the one that is spoken, what
/// Conch says, and the circles on the screen.
pub fn stop(app: &AppHandle) {
    let computer = app.state::<Computer>();
    if let Some(board) = computer.stop() {
        show(app, &board);
    }
    computer.note(Note::Cancel);
    computer.hush();
    marks::clear(app);
}
/// Hides the widget. A request that runs goes on.
fn hide(app: &AppHandle) {
    app.state::<Computer>().control.drafting(false);
    widget::hide(app);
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
    /// Why it cannot.
    pub problem: String,
}
impl Needs {
    fn read(assistant: Choice, hermes: &str) -> Self {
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
            Choice::Hermes => hermes::problem(hermes),
        };
        Self {
            driver,
            accessibility,
            screen,
            assistant: problem.is_none(),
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
pub async fn computer_needs(assistant: Choice, hermes: String) -> Result<Needs, String> {
    background(move || Needs::read(assistant, &hermes)).await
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
/// Turns computer use on or off.
#[tauri::command]
pub async fn computer_enable(app: AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        if !cfg!(target_os = "macos") {
            return Err("Computer use needs a Mac".into());
        }
        let settings = app.state::<AppState>().inner.locked().settings.clone();
        let chosen = settings.computer_use;
        let needs = computer_needs(chosen.assistant, chosen.hermes).await?;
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
    )
}
#[tauri::command]
pub fn computer_open(app: AppHandle) -> Result<(), String> {
    if !enabled(&app) {
        return Err("Turn on computer use first".into());
    }
    widget::open(&app);
    Ok(())
}
#[tauri::command]
pub fn computer_hide(app: AppHandle) {
    hide(&app);
}
#[tauri::command]
pub fn computer_fit(app: AppHandle, height: f64) {
    widget::fit(&app, height);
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
#[tauri::command]
pub fn computer_stop(app: AppHandle) {
    stop(&app);
}
/// Pauses the request while the user types the next one.
#[tauri::command]
pub fn computer_drafting(computer: State<'_, Computer>, yes: bool) {
    computer.control.drafting(yes);
    if yes {
        // Whoever types has stopped speaking.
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
    codex_models: &'static [AssistantModel],
    voices: &'static [speech::Voice],
    /// Whether the neural voice is downloaded, and how many bytes it has.
    speech: bool,
    speech_size: u64,
}
#[tauri::command]
pub fn computer_choices(state: State<'_, AppState>) -> Choices {
    Choices {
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
    let computer = app.state::<Computer>();
    let words = "Maya asked to meet at seven thirty on Friday. I wrote a reply for you to check.";
    computer.say(words, &settings, &state.data);
    Ok(())
}
#[tauri::command]
pub fn computer_answer(computer: State<'_, Computer>, question: u64, yes: bool) {
    computer.control.answer(question, yes);
}

#[cfg(test)]
mod tests {
    use super::agent::{Event, Phase};
    use super::*;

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
        let Ok(Order::Run { request, epoch }) = orders.try_recv() else {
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
            point: Box::new(|_| Ok(true)),
        };
        let heard = Arc::new(Mutex::new(vec![]));
        let brain = Broken(heard.clone());
        let mut agent = Agent::new(fake::Fake::default(), brain, Arc::default(), host);
        assert!(!run(&mut agent, "write to Maya", 0));
        assert!(run(&mut agent, "write to Noah", 0));
        assert!(heard.locked()[1].contains("User: write to Noah"));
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
    fn settings_drop_an_unknown_model_and_a_rule_without_a_name() {
        let rule = |name: &str| safety::AppRule {
            name: name.into(),
            access: safety::Access::Blocked,
        };
        let mut settings = ComputerUse {
            model: "gone".into(),
            apps: vec![rule(" Mail "), rule("  ")],
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.model, "claude-opus-5-5");
        assert_eq!(settings.apps, [rule("Mail")]);
        assert!(settings.rules().blocked("Mail"));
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

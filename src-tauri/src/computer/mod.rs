//! Computer use: an assistant that works in the windows of other apps at the user's request.
//! It shares only settings, shortcuts, and the log with dictation, and runs in its own thread,
//! so a failure here cannot stop a recording.

pub mod agent;
pub mod board;
pub mod brain;
pub mod desktop;
pub mod driver;
#[cfg(test)]
mod fake;
pub mod safety;
pub mod widget;

use crate::{
    app::{self, AppState},
    assistant::{Assistant, CLAUDE_MODELS},
    lock::Locked,
    log,
    session::Phase,
    shortcuts::{Escape, NativeRegistry, Registry},
};
use agent::{Agent, Control, Host};
use board::{Board, State as Progress};
use brain::{Brain, Claude};
use desktop::{Cua, Desktop};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// How long the assistant and the driver stay running after a request.
const REST: Duration = Duration::from_secs(600);
/// The longest request, in bytes.
const REQUEST_LIMIT: usize = 20_000;

/// The settings of computer use. Only its own commands change `enabled` and `shortcut`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerUse {
    pub enabled: bool,
    /// Opens the widget in any app.
    pub shortcut: String,
    /// The Claude model that does the work.
    pub model: String,
    /// The access of every application without a rule.
    pub access: safety::Access,
    pub apps: Vec<safety::AppRule>,
}
impl Default for ComputerUse {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: "CommandOrControl+Shift+KeyK".into(),
            model: "claude-opus-5-5".into(),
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
    /// Drops what cannot be used: a model Conch does not offer and a rule without a name.
    pub fn normalize(&mut self) {
        if !CLAUDE_MODELS.iter().any(|model| model.id == self.model) {
            self.model = Self::default().model;
        }
        for rule in &mut self.apps {
            rule.name = rule.name.trim().into();
        }
        self.apps.retain(|rule| !rule.name.is_empty());
    }
}

enum Order {
    Run { request: String, epoch: u64 },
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
        };
        (computer, orders)
    }
    fn order(&self, order: Order) -> Result<(), String> {
        let sent = self.orders.locked().send(order);
        sent.map_err(|_| "Computer use stopped working. Quit Conch and open it again".into())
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
        let Order::Run { request, epoch } = order else {
            agent.rest();
            used = false;
            continue;
        };
        used = true;
        let settings = app.state::<AppState>().inner.locked().settings.clone();
        agent.brain.choose(&settings.computer_use.model);
        computer.running.store(epoch, SeqCst);
        let start = Instant::now();
        let fail = |error: &str| {
            log::error("computer use", error);
            if let Some(board) = computer.hear(agent::Event::Failed(error.into())) {
                show(app, &board);
                widget::reveal(app);
            }
        };
        if escape.is_none() {
            // The main thread does the registration, so no lock may be held here or at the drop.
            escape = Escape::take(NativeRegistry::find(app));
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
/// Starts the thread that carries out requests, and the widget when computer use is on.
pub fn setup(app: &AppHandle) {
    let (computer, orders) = Computer::new();
    let control = computer.control.clone();
    app.manage(computer);
    let handle = app.clone();
    std::thread::spawn(move || {
        let (heard, ruled, busy) = (handle.clone(), handle.clone(), handle.clone());
        let host = Host {
            report: Box::new(move |event| {
                let needs_user = event.needs_user();
                if let Some(board) = heard.state::<Computer>().hear(event) {
                    show(&heard, &board);
                    if needs_user {
                        widget::reveal(&heard);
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
        };
        let app = handle.clone();
        let desktop = Cua::new(Box::new(move |lend| widget::lend_keyboard(&app, lend)));
        let mut agent = Agent::new(desktop, Claude::default(), control, host);
        work(&handle, &orders, &mut agent);
    });
    let settings = app.state::<AppState>().inner.locked().settings.clone();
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
/// Opens the widget with the cursor in it, or hides it when it already has the keyboard.
pub fn toggle(app: &AppHandle) {
    if widget::focused(app) {
        hide(app);
    } else {
        widget::open(app);
    }
}
pub fn stop(app: &AppHandle) {
    if let Some(board) = app.state::<Computer>().stop() {
        show(app, &board);
    }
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
    pub assistant: bool,
}
impl Needs {
    fn read() -> Self {
        let driver = driver::program().is_some();
        // A driver that fails to answer has no access to show.
        let (accessibility, screen) = if driver {
            Cua::default().permissions().unwrap_or_default()
        } else {
            (false, false)
        };
        Self {
            driver,
            accessibility,
            screen,
            assistant: Assistant::Claude.executable().is_some(),
        }
    }
    /// The first thing that is missing, as an instruction.
    fn missing(&self) -> Option<&'static str> {
        if !self.driver {
            Some("Download Cua Driver first")
        } else if !self.accessibility {
            Some("Allow Accessibility for Cua Driver first")
        } else if !self.screen {
            Some("Allow Screen Recording for Cua Driver first")
        } else if !self.assistant {
            Some("Install Claude Code first")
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
pub async fn computer_needs() -> Result<Needs, String> {
    background(Needs::read).await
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
        if let Some(missing) = background(Needs::read).await?.missing() {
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
                _: &dyn Fn() -> bool,
                line: &mut dyn FnMut(&str) -> bool,
            ) -> Result<(), String> {
                let turns = {
                    let mut heard = self.0.locked();
                    heard.push(message.text);
                    heard.len()
                };
                assert!(turns > 1, "broken");
                line(r#"{"do":"done","say":"ok"}"#);
                Ok(())
            }
        }
        let host = Host {
            report: Box::new(|_| ()),
            rules: Box::new(Default::default),
            dictating: Box::new(|| false),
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
        };
        let mut named = vec![];
        for step in 0..5 {
            named.push(needs.missing().unwrap_or("nothing"));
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
}

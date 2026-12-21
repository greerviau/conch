//! The loop: show the model a window, run its actions one by one, and obey the user first.

use super::{
    brain::{Brain, Follow, Message},
    desktop::{Desktop, View, Window},
    hand,
    ink::{self, Stroke},
    memory,
    safety::{self, Access, Frame, Rules, Scene, Verdict},
    shot, sound, trace,
};
use crate::lock::Locked;
use crate::log;
use crate::timing::Stopwatch;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const ROUNDS: usize = 30;
/// How long an app can take to show a window before Conch asks for one.
const REOPEN: Duration = Duration::from_millis(1500);
/// Characters typed between two checks for a stop.
const CHUNK: usize = 12;
/// The longest note beside a drawing, in characters.
const NOTE: usize = 160;
/// The most characters that the model can look for in a window.
const QUERY: usize = 80;
/// How long a page that a link opened can take to come and to stop changing.
const SETTLE: Duration = Duration::from_secs(3);
/// The time between two readings that have to agree.
const STEADY: Duration = Duration::from_millis(200);
/// The most lines of one drawing, and the most points of one line.
const STROKES: usize = 12;
const POINTS: usize = 200;
/// What only holds other elements, so its frame says nothing about where text is.
const GROUPS: [&str; 6] = [
    "AXWindow",
    "AXWebArea",
    "AXGroup",
    "AXScrollArea",
    "AXSplitGroup",
    "AXImage",
];

/// How much of a request the user has said, and to whom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Said {
    #[default]
    Whole,
    /// A microphone that stays open heard it without a wake word, so it can be meant for someone else.
    Overheard,
    /// The user still speaks. Only what is easy to undo happens until they have finished.
    Unfinished,
}
/// What can happen before the user has finished. Each still needs to be one that Conch would
/// not ask about.
const EARLY: [&str; 7] = [
    "open", "window", "arrange", "press", "scroll", "look", "wait",
];
/// The names that the log uses for actions. Any other word of the model stays out of it.
const ACTIONS: [&str; 26] = [
    "open",
    "window",
    "arrange",
    "press",
    "double",
    "context",
    "drag",
    "type",
    "set",
    "key",
    "media",
    "volume",
    "menu",
    "scroll",
    "look",
    "find",
    "point",
    "draw",
    "screenshot",
    "remember",
    "widget",
    "say",
    "done",
    "ignore",
    "wait",
    "ask",
];
const LATER: &str = "the user has not finished speaking, so wait for the whole request";

/// What the user wants right now. The widget changes it while the agent works.
#[derive(Default)]
pub struct Control {
    /// Every stop and every new message makes a new epoch. An action of an old epoch never runs.
    epoch: AtomicU64,
    drafting: AtomicBool,
    speaking: AtomicBool,
    /// Whether the request that runs was sent while the user still speaks, so their speech does
    /// not hold it up.
    early: AtomicBool,
    /// The epoch that the last stop made, or 0 when the request after it has begun. A stop ends
    /// the requests before it, while a new message only redirects them.
    ended: AtomicU64,
    /// How often the user called off what was no request yet: words that are still spoken or
    /// recognized, and what Conch prepares for them.
    withdrawn: AtomicU64,
    asked: Mutex<Asked>,
    /// Whether the user moves the mouse in the app that the agent works in.
    mouse: AtomicBool,
    /// Whether the user said yes to the action that runs. Their way back from the button leads
    /// over the window, so the mouse does not hold up that one.
    approved: AtomicBool,
    /// The process of the app that the agent works in, or 0.
    place: AtomicI64,
    /// Whether the user finished a request that goes on from the words of the one that runs.
    /// That one finishes its turn and begins no other.
    went_on: AtomicBool,
}
/// The question on the widget. It takes one answer, so a later click cannot overrule a no.
#[derive(Default)]
struct Asked {
    number: u64,
    open: bool,
    answer: Option<bool>,
}
impl Control {
    /// The epoch of the newest message or stop.
    pub fn epoch(&self) -> u64 {
        self.epoch.load(SeqCst)
    }
    pub fn interrupt(&self) -> u64 {
        self.epoch.fetch_add(1, SeqCst) + 1
    }
    /// Ends the request. The next one starts with the app in front again.
    pub fn stop(&self) {
        // It is set before the epoch changes, so a request that sees the change sees the stop.
        self.ended.store(self.epoch.load(SeqCst) + 1, SeqCst);
        self.interrupt();
    }
    /// Calls off everything that was spoken or prepared until now.
    pub fn withdraw(&self) {
        self.withdrawn.fetch_add(1, SeqCst);
    }
    /// What to compare later to see whether the user called it off.
    pub fn withdrawals(&self) -> u64 {
        self.withdrawn.load(SeqCst)
    }
    pub fn drafting(&self, yes: bool) {
        self.drafting.store(yes, SeqCst);
    }
    pub fn speaking(&self, yes: bool) {
        self.speaking.store(yes, SeqCst);
    }
    pub fn mouse(&self, yes: bool) {
        self.mouse.store(yes, SeqCst);
    }
    /// The process of the app that the agent works in, or 0.
    pub fn place(&self) -> i64 {
        self.place.load(SeqCst)
    }
    pub fn early(&self, yes: bool) {
        self.early.store(yes, SeqCst);
    }
    pub fn go_on(&self, yes: bool) {
        self.went_on.store(yes, SeqCst);
    }
    pub fn went_on(&self) -> bool {
        self.went_on.load(SeqCst)
    }
    pub fn answer(&self, question: u64, yes: bool) {
        let mut asked = self.asked.locked();
        if asked.open && asked.number == question && asked.answer.is_none() {
            asked.answer = Some(yes);
        }
    }
    pub fn current(&self, epoch: u64) -> bool {
        self.epoch.load(SeqCst) == epoch
    }
    fn ask(&self) -> u64 {
        let mut asked = self.asked.locked();
        *asked = Asked {
            number: asked.number + 1,
            open: true,
            answer: None,
        };
        asked.number
    }
}

/// What the agent tells the widget. None of it goes to the log, because it can hold what is on
/// the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Phase(Phase),
    /// The application the agent acts in now, or nothing for an action outside of a window.
    /// Reading a window is no work in it: the one in front is read for every request.
    App(String),
    Step(Step),
    Ask(Question),
    /// The question with this number no longer waits for an answer.
    Asked(u64),
    Say(String),
    Answer(Answer),
    /// Something that Conch remembers from now on.
    Saved(String),
    Failed(String),
    /// The words were meant for someone else, so the request ends without a trace.
    Ignored,
    /// What was begun for the first words of a request has ended, with the error when it failed.
    /// The rest is still to come.
    Spoken(Option<String>),
    /// A request ended. `latest` is false when a newer one replaced it.
    Idle {
        latest: bool,
    },
}
impl Event {
    /// Whether the user has to see this, so a hidden widget comes back.
    pub fn needs_user(&self) -> bool {
        matches!(self, Self::Ask(_) | Self::Idle { latest: true })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Looking,
    Thinking,
    /// The user is typing in the widget.
    Typing,
    /// The user is speaking to the widget.
    Speaking,
    /// The user is dictating, which comes first.
    Dictating,
    /// The user moves the mouse in the app that the agent works in.
    Mouse,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Running,
    Done,
    Failed,
    Stopped,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub text: String,
    pub state: StepState,
}
/// An action that waits for the user's yes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Question {
    pub number: u64,
    pub step: String,
    /// Why Conch asks, as the end of "Conch asks because it would".
    pub reason: String,
    pub app: String,
    pub window: String,
    /// The filled-in fields of the window, whole.
    pub fields: Vec<String>,
    /// Whether Conch could read only a part of the window, so fields can be missing.
    pub partial: bool,
}

/// The last words of a request.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    /// Whether they are on the screen instead of in the widget.
    pub onscreen: bool,
}
/// Something to draw on the screen over a window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub window: i64,
    /// Where the window was when the mark was placed. The mark is wrong once it moved.
    pub bounds: Frame,
    pub ink: Vec<Stroke>,
    /// What the note beside it says.
    pub note: String,
    /// What the note goes beside.
    pub about: Frame,
    /// Where the window has text, which a note covers only when it must.
    pub text: Vec<Frame>,
}

/// Remembers something, and returns it as it is kept, or nothing when Conch knew it already.
type Keep = dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync;
/// Draws a mark, or removes all of them. The last one tells whether the request still runs, for
/// a look right before something appears.
type Draw = dyn Fn(Option<Mark>, &dyn Fn() -> bool) -> Result<bool, String> + Send + Sync;
/// Shows the last words of a request over the window that they are about, while it still runs.
type Tell = dyn Fn(Option<&Window>, &str, &dyn Fn() -> bool) -> Answer + Send + Sync;
/// A picture that the user asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    /// The window that it shows, or nothing for the whole main screen.
    pub window: Option<Window>,
    /// Whether the drawings of Conch stay in it.
    pub marks: bool,
    /// Whether it also goes into a file.
    pub file: bool,
}
/// Takes a picture with the function that writes it into a file, and returns where it went.
type Shoot = dyn Fn(
        &Shot,
        &mut dyn FnMut(&Path) -> Result<(), String>,
        &dyn Fn() -> bool,
    ) -> Result<String, String>
    + Send
    + Sync;
/// What the agent needs from the rest of Conch.
pub struct Host {
    pub report: Box<dyn Fn(Event) + Send + Sync>,
    /// The access rules now, so a change applies to the next action of a running task.
    pub rules: Box<dyn Fn() -> Rules + Send + Sync>,
    /// Whether a dictation is recording or being prepared. Both type into the same windows.
    pub dictating: Box<dyn Fn() -> bool + Send + Sync>,
    /// Draws a mark on the screen, or removes all of them. Returns whether it could: another
    /// window can cover the place.
    pub draw: Box<Draw>,
    /// Shows the last words of a request on the screen, over the window they are about. Without
    /// words, what the notes say is the answer.
    pub answer: Box<Tell>,
    /// Puts a picture on the clipboard, and into a file when the user wants one.
    pub shoot: Box<Shoot>,
    /// What the user asked Conch to remember, or nothing while that is off.
    pub memory: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    /// Remembers one more thing, or tells why it cannot.
    pub remember: Box<Keep>,
    /// Does something to the widget itself, or tells why it cannot.
    pub own: Box<dyn Fn(Own) -> Result<(), String> + Send + Sync>,
}
/// What the assistant can do to the widget when the user asks for it in words of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Own {
    /// Sends nothing more of what the open microphone hears until the user unmutes it.
    Mute,
    /// Turns off a microphone that stays open.
    Off,
    /// Hides the widget, which turns off that microphone too.
    Close,
}

pub struct Agent<D: Desktop, B: Brain> {
    pub desktop: D,
    pub brain: B,
    control: Arc<Control>,
    host: Host,
    target: Option<Window>,
    /// The windows there were at the last look, so a new one of the same app is noticed.
    known: Vec<i64>,
    /// What an interrupted task had already done, for the next message.
    undelivered: Vec<String>,
    /// The words that the next reading of the window looks for, when the model asked for them.
    query: Option<String>,
    /// The window before a link was pressed, with the words its reading looked for, until the
    /// page that the link opens has come.
    loading: Option<(Print, Option<String>)>,
    interrupted: bool,
    /// Whether the interrupted request goes on when the words that interrupted it were for
    /// someone else.
    task: bool,
    /// Whether the user said no to the last request, which ended it.
    denied: bool,
    /// Whether the last request was an unfinished one, which the next one completes.
    begun: bool,
    /// The stages of the latest request. They name no words of the user, the model, or a window.
    pub watch: Stopwatch,
}

#[derive(Debug, PartialEq)]
enum Next {
    Ignored,
    Continue,
    Look {
        image: bool,
    },
    Done,
    Stopped,
    /// The user said no, which ends the request.
    Denied,
    /// The whole request took over before these words reached the assistant.
    Handed,
}

const INTERRUPTION: &str = "The user interrupted the previous task. It stopped after:\n";
const ENDED: &str = "The user stopped the previous task or said no to it. Do not go on with it unless they ask for that. It stopped after:\n";

/// The local day and time, such as "Tuesday, December 15 2026, 19:08".
fn now() -> Option<String> {
    time(c"%A, %B %d %Y, %H:%M")
}
/// The local time in a form of `strftime`.
#[cfg(unix)]
pub fn time(form: &std::ffi::CStr) -> Option<String> {
    let mut text = [0u8; 80];
    let length = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        let mut parts = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut parts).is_null() {
            return None;
        }
        libc::strftime(text.as_mut_ptr().cast(), text.len(), form.as_ptr(), &parts)
    };
    Some(String::from_utf8_lossy(&text[..length]).into_owned())
}
#[cfg(not(unix))]
pub fn time(_: &std::ffi::CStr) -> Option<String> {
    None
}

/// Marks text from outside as content: every line gets the mark that the prompt explains.
fn quoted(text: &str) -> String {
    let breaks = |c: char| c.is_control() && c != '\t' || matches!(c, '\u{2028}' | '\u{2029}');
    let lines: Vec<_> = text.split(breaks).map(|line| format!("| {line}")).collect();
    lines.join("\n")
}
/// An action that can follow itself at once.
struct Repeat {
    action: Value,
    /// The roles of what the window showed when it was judged.
    shape: Vec<String>,
    /// Whether the one before it left the window like that.
    steady: bool,
}
/// Whether `action` is one that moves something by a step: a press of such a control, or a key.
/// Any other button can become another one a moment later, such as Next and then Send, so only one
/// whose name says that it steps counts.
fn repeats(action: &Value, row: Option<&safety::Row>) -> bool {
    static STEP: LazyLock<Regex> = LazyLock::new(|| {
        let step = r"(?i)^\s*[+\-\u{2212}]\s*$|^\s*(increase|decrease|increment|decrement|zoom in|zoom out|volume up|volume down)\b|\b(forward|back|backward|backwards|rewind|seek)\b.*\b\d+ ?(s|sec|secs|seconds?)\b";
        Regex::new(step).unwrap()
    });
    let moves = |row: &safety::Row| match &*row.role {
        "AXSlider" | "AXIncrementor" => true,
        "AXButton" => STEP.is_match(&row.label),
        _ => false,
    };
    const STEPS: [&str; 6] = ["left", "right", "up", "down", "pageup", "pagedown"];
    let steps = |keys: Vec<String>| {
        keys.split_last().is_some_and(|(key, held)| {
            STEPS.contains(&&**key) && held.iter().all(|key| key == "shift")
        })
    };
    match action["do"].as_str() {
        Some("press") => row.is_some_and(moves),
        Some("key") => safety::keys(action).is_ok_and(steps),
        _ => false,
    }
}
/// Whether a request leaves the drawings of the one before it. A screenshot can be of them, and
/// an unfinished sentence can still become a request for one.
fn spares(request: &str, said: Said) -> bool {
    said != Said::Overheard && (said == Said::Unfinished || shot::wanted(request))
}
/// What the agent has to wait for, if anything.
fn held(control: &Control, host: &Host) -> Option<Phase> {
    if control.drafting.load(SeqCst) {
        Some(Phase::Typing)
    } else if control.speaking.load(SeqCst) && !control.early.load(SeqCst) {
        Some(Phase::Speaking)
    } else if (host.dictating)() {
        Some(Phase::Dictating)
    } else {
        let mouse = control.mouse.load(SeqCst) && !control.approved.load(SeqCst);
        mouse.then_some(Phase::Mouse)
    }
}
/// Waits while the user is typing in the widget, dictating, or using the mouse. Returns whether it had to wait, or
/// nothing when the task no longer runs.
fn clear(control: &Control, host: &Host, epoch: u64, watch: &mut Stopwatch) -> Option<bool> {
    let mut shown = None;
    while control.current(epoch) {
        let held = held(control, host);
        let Some(phase) = held else { break };
        if shown != held {
            shown = held;
            (host.report)(Event::Phase(phase));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if shown.is_some() {
        watch.lap("pause");
    }
    if shown.is_some() && control.current(epoch) {
        (host.report)(Event::Phase(Phase::Thinking));
    }
    control.current(epoch).then_some(shown.is_some())
}
/// Why an action is off after a pause: the user can have changed what it was decided for.
const PAUSED: &str = "the user turned to something else meanwhile, so look again";

/// The last check before input is sent. Every call of the desktop that acts follows one. `rules`
/// are those the action was judged by.
fn ready(control: &Control, host: &Host, epoch: u64, rules: &Rules) -> Result<(), String> {
    if (host.rules)() != *rules {
        return Err("the user changed what you may do".into());
    }
    let held = held(control, host).is_some();
    // Nothing may come between this check and the input.
    if !control.current(epoch) {
        Err("the user stopped it".into())
    } else if held {
        Err(PAUSED.into())
    } else {
        Ok(())
    }
}

impl<D: Desktop, B: Brain> Agent<D, B> {
    pub fn new(desktop: D, brain: B, control: Arc<Control>, host: Host) -> Self {
        Self {
            desktop,
            brain,
            control,
            host,
            target: None,
            known: vec![],
            undelivered: vec![],
            query: None,
            loading: None,
            interrupted: false,
            task: false,
            denied: false,
            begun: false,
            watch: Stopwatch::start(Instant::now()),
        }
    }
    fn tell(&self, event: Event) {
        (self.host.report)(event);
    }
    /// Gets ready while the user still speaks, so the request that comes is answered sooner.
    /// `app` is an application that the request already names. Nothing else is touched. Each
    /// part begins only while `wanted` says yes.
    /// Starts the assistant, opens `app`, and reads the window in front. With `front`, the window
    /// of the app comes to the front, as the assistant would bring it there.
    pub fn warm(&mut self, app: Option<&str>, front: bool, wanted: &dyn Fn() -> bool) {
        if !wanted() {
            return;
        }
        self.brain.warm();
        if !wanted() {
            return;
        }
        if let Some(app) = app
            && (self.host.rules)().access(app) <= safety::Access::Sensitive
        {
            // When the assistant already works, it would bring the app there too.
            let _ = if front {
                self.desktop.activate(app)
            } else {
                self.desktop.open_app(app).map(drop)
            };
        }
        if !wanted() {
            return;
        }
        // A browser builds its list of elements only after the first reading, which is slow.
        let front = self
            .desktop
            .windows()
            .unwrap_or_default()
            .into_iter()
            .next();
        let rules = (self.host.rules)();
        if let Some(front) = front.filter(|front| !rules.blocked(&front.app) && wanted()) {
            let _ = self.desktop.view(&front, false, "conch", None);
        }
    }
    /// Forgets the conversation and ends the programs it used.
    pub fn rest(&mut self) {
        self.brain.rest();
        self.desktop.rest();
        self.target = None;
        self.undelivered.clear();
        (self.interrupted, self.begun) = (false, false);
        (self.task, self.denied) = (false, false);
        (self.query, self.loading) = (None, None);
    }

    pub fn run(&mut self, request: &str, epoch: u64, said: Said) {
        // What the model looked for and the page it waited for belong to the request before.
        (self.query, self.loading) = (None, None);
        self.watch = Stopwatch::start(Instant::now());
        if !self.control.current(epoch) {
            // A newer message came first, so the model gets these words with it. After a stop
            // it never does.
            if self.control.ended.load(SeqCst) <= epoch && said != Said::Unfinished {
                self.undelivered
                    .push(format!("The user wrote, then interrupted: {request}"));
                self.interrupted = true;
                self.task |= said == Said::Whole;
            }
            self.idle(epoch);
            return;
        }
        if said != Said::Overheard && !spares(request, said) {
            let _ = (self.host.draw)(None, &|| true);
        }
        // What the note takes, which stays for the whole request when the note is never sent.
        let kept = (
            self.undelivered.clone(),
            self.interrupted,
            self.begun,
            self.denied,
            self.task,
        );
        let mut note = String::new();
        let begun = std::mem::take(&mut self.begun);
        let stopped = self.control.ended.swap(0, SeqCst) > 0;
        let ended = std::mem::take(&mut self.denied) || stopped;
        let task = std::mem::take(&mut self.task) && !ended;
        if begun && !stopped {
            let done = std::mem::take(&mut self.undelivered);
            if !done.is_empty() {
                note.push_str("While the user was still speaking you did this:\n");
                note.push_str(&done.join("\n"));
                note.push('\n');
            }
        } else if std::mem::take(&mut self.interrupted) {
            note.push_str(if ended { ENDED } else { INTERRUPTION });
            let done = std::mem::take(&mut self.undelivered);
            note.push_str(&if done.is_empty() {
                "nothing".into()
            } else {
                done.join("\n")
            });
            note.push('\n');
        } else {
            self.target = None;
        }
        if stopped {
            self.target = None;
            self.undelivered.clear();
        }
        let memory = (self.host.memory)();
        if !memory.is_empty() {
            note.push_str(&format!(
                "The user asked you to remember:\n- {}\n",
                memory.join("\n- ")
            ));
        }
        if let Some(now) = now() {
            note.push_str(&format!("Now: {now}\n"));
        }
        let who = match said {
            Said::Whole => "User",
            Said::Overheard => "Overheard",
            Said::Unfinished => "Speaking",
        };
        note.push_str(&format!("{who}: {request}"));
        let outcome = self.work(note, request, epoch, said, task);
        if said == Said::Unfinished {
            if let Ok(Next::Handed) = outcome {
                (
                    self.undelivered,
                    self.interrupted,
                    self.begun,
                    self.denied,
                    self.task,
                ) = kept;
            } else {
                self.task = task;
                self.begun = true;
            }
            // The board decides under its lock whether the error still counts.
            self.tell(Event::Spoken(outcome.err()));
            return;
        }
        match outcome {
            Ok(Next::Ignored) => {
                self.tell(Event::Ignored);
                return;
            }
            Ok(Next::Stopped) => {
                self.interrupted = true;
                self.task = task || said == Said::Whole || !self.undelivered.is_empty();
            }
            Ok(Next::Denied) => {
                (self.interrupted, self.denied) = (true, true);
                self.target = None;
            }
            Ok(_) => {}
            Err(error) => self.tell(Event::Failed(error)),
        }
        self.idle(epoch);
    }
    fn idle(&self, epoch: u64) {
        let latest = self.control.current(epoch);
        self.tell(Event::Idle { latest });
    }

    fn work(
        &mut self,
        mut note: String,
        request: &str,
        epoch: u64,
        said: Said,
        task: bool,
    ) -> Result<Next, String> {
        let mut image = false;
        // Whether the drawings of an earlier request are still there.
        let mut old = spares(request, said);
        let mut sent = false;
        for _ in 0..ROUNDS {
            // Nothing is read or sent while the user types or dictates.
            if self.free(epoch).is_none() {
                return Ok(Next::Stopped);
            }
            self.tell(Event::Phase(Phase::Looking));
            if let Some((before, query)) = self.loading.take() {
                self.settle(&before, query.as_deref(), epoch);
                self.watch.lap("page");
                // The user can have begun to type or dictate meanwhile.
                if self.free(epoch).is_none() {
                    return Ok(Next::Stopped);
                }
            }
            let rules = (self.host.rules)();
            let seen = self.observe(image, &rules);
            self.watch.lap("read");
            let (view, seen) = seen?;
            let picture = if view.image.is_some() {
                " and a picture"
            } else {
                ""
            };
            let count = view.rows.len();
            let app = self.target.as_ref();
            let app = app.map_or("no window", |window| &window.app);
            self.watch.note(format!("{count} elements{picture}, {app}"));
            let Some(paused) = self.free(epoch) else {
                return Ok(Next::Stopped);
            };
            if paused || (self.host.rules)() != rules {
                // What was read may be old by now, or no longer allowed. Read it again.
                continue;
            }
            // The whole request takes over from here.
            if said == Said::Unfinished && self.control.went_on() {
                return Ok(if sent { Next::Done } else { Next::Handed });
            }
            sent = true;
            self.tell(Event::Phase(Phase::Thinking));
            let message = Message {
                text: format!("{note}\n\n{seen}"),
                image: view.image.clone(),
            };
            let (mut next, mut results) = (Next::Continue, vec![]);
            let control = self.control.clone();
            // The brain is moved out so its callback can use the rest of the agent.
            let outcome = {
                let Self {
                    brain,
                    desktop,
                    host,
                    target,
                    query,
                    loading,
                    watch,
                    ..
                } = self;
                let hands = Hands {
                    desktop,
                    host,
                    target,
                    control: &control,
                    shown: &view,
                    view: view.clone(),
                    // The user can have changed the window while the model was thinking.
                    stale: true,
                    players: None,
                    opener: None,
                    acted: false,
                    last: None,
                    pressed: None,
                    old: &mut old,
                    query,
                    loading,
                    request,
                    epoch,
                    said,
                    task,
                    watch,
                };
                let mut reader = Reader {
                    hands,
                    next: &mut next,
                    results: &mut results,
                };
                brain.turn(message, &mut reader)
            };
            self.watch.lap("end of reply");
            if said == Said::Unfinished {
                // The next message has to name everything that happened before it.
                self.undelivered.extend(results.iter().cloned());
            } else {
                self.undelivered = results.clone();
            }
            // A refusal stays one, whatever the user said right after it.
            if next == Next::Denied {
                return Ok(next);
            }
            if !self.control.current(epoch) {
                return Ok(Next::Stopped);
            }
            outcome?;
            match next {
                Next::Done => {
                    if said != Said::Unfinished {
                        self.undelivered.clear();
                    }
                    return Ok(Next::Done);
                }
                Next::Stopped | Next::Denied | Next::Ignored | Next::Handed => return Ok(next),
                Next::Look { image: picture } => image = picture,
                Next::Continue => image = false,
            }
            note = format!(
                "Results:\n{}",
                if results.is_empty() {
                    "none".into()
                } else {
                    results.join("\n")
                }
            );
        }
        if said == Said::Unfinished {
            return Ok(Next::Done);
        }
        self.tell(Event::Say(
            "I stopped because this was taking too many steps.".into(),
        ));
        Ok(Next::Done)
    }

    /// Waits while the user comes first, and returns whether it had to, or nothing after a stop.
    fn free(&mut self, epoch: u64) -> Option<bool> {
        clear(&self.control, &self.host, epoch, &mut self.watch)
    }
    /// Waits until the page that a link opened has replaced `before`, and then until two readings
    /// a moment apart agree, so the model does not see a page that is still coming.
    /// The readings look for the same words as the one that found the link, so they compare.
    fn settle(&mut self, before: &Print, query: Option<&str>, epoch: u64) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let start = Instant::now();
        let (mut changed, mut last) = (false, None::<Print>);
        // A reading can take long, so none starts when the time is nearly up.
        while self.control.current(epoch) && start.elapsed() + STEADY < SETTLE {
            // Nothing is read while the user types or dictates, or once the app is not allowed.
            if held(&self.control, &self.host).is_some() {
                return;
            }
            let all = self.desktop.windows().unwrap_or_default();
            let same = |window: &Window| window.id == target.id && window.pid == target.pid;
            let Some(window) = all.into_iter().find(same) else {
                return;
            };
            if (self.host.rules)().blocked(&window.app) {
                return;
            }
            let Ok(view) = self.desktop.view(&window, false, "conch-check", query) else {
                return;
            };
            let now = Print::of(&window, &view);
            changed |= !before.holds(&now, None);
            if changed && last.as_ref().is_some_and(|last| last.holds(&now, None)) {
                return;
            }
            last = Some(now);
            std::thread::sleep(STEADY);
        }
    }
    fn observe(&mut self, image: bool, rules: &Rules) -> Result<(View, String), String> {
        let all = self.desktop.windows()?;
        let front_blocked = all.first().is_some_and(|front| rules.blocked(&front.app));
        let fresh = |window: &&Window| !self.known.contains(&window.id);
        let windows: Vec<_> = all.iter().filter(|w| !rules.blocked(&w.app)).collect();
        let target = match &self.target {
            // A window that the app opened since the last look, then the same window, then
            // another one of the app. Never another app: the model has to choose that.
            Some(old) => {
                let mut own = windows.iter().copied().filter(|w| w.pid == old.pid);
                let front = own.clone().next().filter(fresh);
                front
                    .or_else(|| own.clone().find(|window| window.id == old.id))
                    .or_else(|| own.next())
            }
            None if front_blocked => None,
            None => windows.first().copied(),
        };
        let target = target.cloned();
        let others = windows
            .iter()
            .filter(|window| Some(window.id) != target.as_ref().map(|target| target.id))
            .take(12)
            .map(|window| quoted(&format!("{} {} - {}", window.id, window.app, window.title)))
            .collect::<Vec<_>>()
            .join("\n");
        self.known = all.iter().map(|window| window.id).collect();
        let Some(target) = target else {
            let problem = if self.target.is_some() {
                "The window you worked in is closed, or the user blocked its app."
            } else if front_blocked {
                "The user blocked the app in front."
            } else {
                "No window is open that you may use."
            };
            let seen = format!(
                "{problem} Choose a window, open an app, or finish.\n\nOther windows:\n{others}"
            );
            return Ok((View::default(), seen));
        };
        self.target = Some(target.clone());
        self.control.place.store(target.pid, SeqCst);
        let query = self.query.take();
        let (view, body) = match self.desktop.view(&target, image, "conch", query.as_deref()) {
            Ok(view) => {
                let mut body = quoted(&view.tree);
                if let Some(query) = &query {
                    // As JSON, so the words cannot break the line.
                    let query = Value::from(query.as_str());
                    body = format!("Only the elements with {query} and what holds them:\n{body}");
                } else if view.partial {
                    body.push_str(
                        "\nThe list stops early. To use what it leaves out, find it by its words.",
                    );
                }
                (view, body)
            }
            Err(error) => {
                let error = quoted(&error);
                (
                    View::default(),
                    format!("The window could not be read:\n{error}"),
                )
            }
        };
        let name = quoted(&format!("{} - {}", target.app, target.title));
        let place = share(&target.bounds, &self.desktop.screens()).unwrap_or_default();
        let picture = if view.image.is_some() {
            format!("Picture: {} by {} pixels\n", view.size.0, view.size.1)
        } else {
            String::new()
        };
        let seen = format!(
            "Window {}:\n{name}\n{place}{picture}Elements:\n{body}\n\nOther windows:\n{others}",
            target.id
        );
        Ok((view, seen))
    }
}

/// Carries out a reply of the model as it arrives.
struct Reader<'a, D: Desktop> {
    hands: Hands<'a, D>,
    next: &'a mut Next,
    results: &'a mut Vec<String>,
}
impl<D: Desktop> Follow for Reader<'_, D> {
    fn alive(&self) -> bool {
        self.hands.alive()
    }
    fn line(&mut self, line: &str) -> bool {
        self.hands.watch.lap("reply");
        let before = self.results.len();
        *self.next = self.hands.run(line, self.results);
        let action = serde_json::from_str::<Value>(line);
        let other = if action.is_ok() {
            "unknown action"
        } else {
            "no action"
        };
        let action = action.unwrap_or_default();
        let mut known = ACTIONS.into_iter();
        let known = known.find(|name| action["do"] == *name);
        self.hands.watch.lap(known.unwrap_or(other));
        let pressed = self.hands.pressed.take();
        // The reason can repeat a name that the model made up.
        if known.is_some() {
            let end = self.results[before..].last();
            let end = end.and_then(|end| trace::outcome(end));
            let notes = pressed.map(str::to_string).into_iter().chain(end);
            let notes = notes.collect::<Vec<_>>().join(", ");
            if !notes.is_empty() {
                self.hands.watch.note(notes);
            }
        }
        *self.next == Next::Continue
    }
    fn ask(&mut self, step: &str) -> bool {
        self.hands.watch.lap("reply");
        if self.hands.said == Said::Unfinished {
            self.results.push(format!("NOT DONE: {LATER}"));
            *self.next = Next::Done;
            return false;
        }
        let reason = "act outside of this Mac or of Conch";
        let answer = self.hands.confirm(step, reason, Aim::Elsewhere);
        let yes = answer == Ok(true);
        let state = if yes {
            StepState::Done
        } else {
            StepState::Stopped
        };
        self.hands.step(step, state);
        *self.next = match answer {
            Ok(true) => Next::Continue,
            Ok(false) if !self.hands.refused() => Next::Stopped,
            Ok(false) => self.hands.denied(step),
            Err(problem) => {
                self.results.push(format!("NOT DONE: {problem}"));
                Next::Look { image: false }
            }
        };
        yes
    }
    fn uses(&mut self, tool: &str) {
        self.hands.last = None;
        self.hands.step(&format!("Use {tool}"), StepState::Done);
    }
}

struct Hands<'a, D: Desktop> {
    desktop: &'a mut D,
    host: &'a Host,
    target: &'a mut Option<Window>,
    control: &'a Control,
    /// The view the model answers. Its ids mean these elements.
    shown: &'a View,
    /// The latest view, whose elements the actions use.
    view: View,
    /// Whether an action since `view` can have changed the window.
    stale: bool,
    /// The apps that the action reached when it was judged, if it is for no single one.
    players: Option<Vec<String>>,
    /// The app that opens the address of the action, when it was judged.
    opener: Option<String>,
    /// Whether an action ran since `shown`, which can explain a difference from it.
    acted: bool,
    /// The last line of this reply, when it was an action that needed no yes and can repeat.
    /// A failed one ends the reply.
    last: Option<Repeat>,
    /// What kind of element the action pressed, for the log.
    pressed: Option<&'static str>,
    /// Whether the drawings of an earlier request are still there for a screenshot.
    old: &'a mut bool,
    /// The words that the next reading looks for.
    query: &'a mut Option<String>,
    /// The window before a link was pressed, with the words its reading looked for.
    loading: &'a mut Option<(Print, Option<String>)>,
    request: &'a str,
    epoch: u64,
    said: Said,
    /// Whether the request interrupted a task that goes on.
    task: bool,
    watch: &'a mut Stopwatch,
}
impl<D: Desktop> Hands<'_, D> {
    fn tell(&self, event: Event) {
        (self.host.report)(event);
    }
    fn step(&self, text: &str, state: StepState) {
        let text = text.into();
        self.tell(Event::Step(Step { text, state }));
    }
    /// Ends a step that did not work, or that the user paused.
    fn fail(&self, text: &str) {
        let paused = held(self.control, self.host).is_some();
        let state = if paused {
            StepState::Stopped
        } else {
            StepState::Failed
        };
        self.step(text, state);
    }
    fn denied(&self, step: &str) -> Next {
        self.tell(Event::Say(format!("Not done: {step}")));
        Next::Denied
    }
    fn alive(&self) -> bool {
        self.control.current(self.epoch)
    }
    /// Whether the user said no to the last question.
    fn refused(&self) -> bool {
        self.control.asked.locked().answer == Some(false)
    }
    fn ready(&self, rules: &Rules) -> Result<(), String> {
        ready(self.control, self.host, self.epoch, rules)
    }
    fn run(&mut self, line: &str, results: &mut Vec<String>) -> Next {
        self.control.approved.store(false, SeqCst);
        let last = self.last.take();
        let Ok(action) = serde_json::from_str::<Value>(line) else {
            results.push("FAILED: a line was not a JSON action".into());
            return Next::Look { image: false };
        };
        let Some(paused) = clear(self.control, self.host, self.epoch, self.watch) else {
            return Next::Stopped;
        };
        let kind = action["do"].as_str().unwrap_or_default().to_string();
        let text = |key: &str| action[key].as_str().unwrap_or_default().to_string();
        let early = self.said == Said::Unfinished;
        match kind.as_str() {
            // The words for the user come with the whole request.
            "say" if early => return Next::Continue,
            "done" | "wait" if early => return Next::Done,
            "ignore" if !self.task => return Next::Ignored,
            "ignore" => {
                results.push(
                    "NOT DONE ignore: the task you were doing is not finished. Go on with it"
                        .into(),
                );
                return Next::Look { image: false };
            }
            "say" => {
                self.tell(Event::Say(text("text")));
                return Next::Continue;
            }
            "done" => {
                let answer =
                    (self.host.answer)(self.target.as_ref(), &text("say"), &|| self.alive());
                if !self.alive() {
                    return Next::Stopped;
                }
                self.tell(Event::Answer(answer));
                return Next::Done;
            }
            "look" => {
                return Next::Look {
                    image: action["image"] == true,
                };
            }
            // Only reads the window again, with fewer elements.
            "find" => {
                let words = text("text");
                let words: String = words.trim().chars().take(QUERY).collect();
                if words.is_empty() {
                    results.push("FAILED find: it needs the words to look for".into());
                } else {
                    *self.query = Some(words);
                }
                return Next::Look { image: false };
            }
            _ => {}
        }
        // Results name an element by its id: its label is content from the window.
        let id = action["id"].as_u64();
        let name = match id {
            Some(id) => format!("{kind} [{id}]"),
            None => kind.clone(),
        };
        let mut result = |outcome: &str, detail: &str| {
            results.push(format!("{outcome} {name}:\n{}", quoted(detail)));
        };
        if paused {
            result("NOT DONE", PAUSED);
            return Next::Look { image: false };
        }
        // Nothing that follows changes a pause, and playing again undoes it.
        let pause = kind == "media" && action["action"] == "pause";
        if early && !EARLY.contains(&&*kind) && !pause {
            result("NOT DONE", LATER);
            return Next::Done;
        }
        if kind == "widget" {
            return self.widget(&text("action"), results);
        }
        if kind == "remember" {
            // The words can come from a window, which must not decide what Conch remembers.
            if !memory::wanted(self.request) {
                result("NOT DONE", "the user did not ask you to remember something");
                return Next::Look { image: false };
            }
            let words = text("text");
            if !memory::said(&words, self.request) {
                let step = format!("Remember \"{words}\"");
                let reason = "remember words you did not say";
                if let Some(next) = self.settle(&step, reason, Aim::Elsewhere, &mut result) {
                    return next;
                }
            }
            return match (self.host.remember)(&words) {
                Ok(new) => {
                    if let Some(text) = new {
                        self.tell(Event::Saved(text));
                    }
                    result("OK", "Conch remembers it");
                    Next::Continue
                }
                Err(problem) => {
                    result("NOT DONE", &problem);
                    Next::Look { image: false }
                }
            };
        }
        // An action can open something a moment later, so the next one waits for that. Once the
        // same step was seen to open nothing, such as one of a slider, more of them do not wait.
        // The element is read and judged again all the same.
        let last = last.filter(|last| last.action == action);
        if last.as_ref().is_some_and(|last| last.steady) {
            self.desktop.hurry();
        }
        let rules = (self.host.rules)();
        let elsewhere = matches!(
            kind.as_str(),
            "open" | "window" | "media" | "volume" | "arrange" | "screenshot"
        );
        if self.stale
            && !elsewhere
            && let Err(error) = {
                let read = self.refresh(&rules);
                self.watch.lap("read again");
                read
            }
        {
            result("NOT DONE", &error);
            return Next::Look { image: false };
        }
        let row = match id.filter(|_| !elsewhere) {
            None => None,
            Some(id) => {
                let shown = self.shown.rows.iter().find(|row| u64::from(row.id) == id);
                let now = shown.and_then(|shown| again(shown, self.shown, &self.view));
                match shown.zip(now) {
                    // An edit replaces the whole text, so the model must have seen it.
                    Some((shown, now))
                        if kind == "set" && !self.acted && shown.value != now.value =>
                    {
                        result("NOT DONE", "its text changed after you saw it");
                        return Next::Look { image: false };
                    }
                    Some((_, now)) => Some(now.clone()),
                    None => {
                        result(
                            "NOT DONE",
                            "the latest view has no such element, or another one",
                        );
                        return Next::Look { image: false };
                    }
                }
            }
        };
        if kind == "press" {
            self.pressed = row.as_ref().map(|row| trace::role(&row.role));
        }
        let ends = if kind == "drag" {
            match ends(&action, self.shown, &self.view) {
                Ok(ends) => Some(ends),
                Err(problem) => {
                    result("NOT DONE", &problem);
                    return Next::Look { image: false };
                }
            }
        } else {
            None
        };
        if early && kind == "press" && !row.as_ref().is_some_and(safety::easy_to_undo) {
            result("NOT DONE", LATER);
            return Next::Done;
        }
        let moves = if kind == "arrange" {
            match self.arrangement(&action, &rules) {
                Ok(moves) => Some(moves),
                Err(problem) => {
                    result("NOT DONE", &problem);
                    return Next::Look { image: false };
                }
            }
        } else {
            None
        };
        let shot = if kind == "screenshot" {
            match self.shot(&action, &rules) {
                Ok(shot) => Some(shot),
                Err(problem) => {
                    result("NOT DONE", &problem);
                    return Next::Look { image: false };
                }
            }
        } else {
            None
        };
        let onto = ends.as_ref().and_then(|ends| ends.onto.as_ref());
        let step = match (&moves, &shot) {
            (Some(moves), _) => moves.name(),
            (_, Some(shot)) => {
                let window = shot.window.as_ref();
                let what = window.map_or("the screen", |window| &window.app);
                let file = if shot.file {
                    " and save it as a file"
                } else {
                    ""
                };
                format!("Take a screenshot of {what}{file}")
            }
            _ => describe(
                &action,
                row.as_ref().map(safety::Row::name),
                onto.map(safety::Row::name),
            ),
        };
        let draws = matches!(kind.as_str(), "point" | "draw");
        if !draws && !elsewhere {
            // The marks show how things are, and this can change them.
            let _ = (self.host.draw)(None, &|| true);
        }
        // The window that the action is for as a whole.
        let whole = match (&moves, &shot) {
            (Some(moves), _) => Some(&moves.window),
            (_, Some(shot)) => shot.window.as_ref(),
            _ => None,
        };
        let (app, title) = whole
            .or(self.target.as_ref().filter(|_| shot.is_none()))
            .map(|window| (window.app.clone(), window.title.clone()))
            .unwrap_or_default();
        self.players = match &shot {
            Some(shot) if shot.window.is_none() => match self.desktop.showing() {
                Ok(apps) => Some(apps),
                Err(problem) => {
                    result("NOT DONE", &problem);
                    return Next::Look { image: false };
                }
            },
            _ if kind == "media" => self.desktop.players(),
            _ => None,
        };
        self.opener = action["url"]
            .as_str()
            .filter(|_| kind == "open")
            .and_then(|url| self.desktop.opener(url));
        let scene = Scene {
            row: row.as_ref(),
            onto,
            under: ends.as_ref().map_or(&[], |ends| &ends.under),
            app: &app,
            title: &title,
            request: self.request,
            apps: self.players.clone(),
            opener: self.opener.clone(),
        };
        let strict = if early {
            rules.unfinished()
        } else {
            rules.clone()
        };
        match safety::review(&action, &scene, &strict) {
            Verdict::Allow => {
                if repeats(&action, row.as_ref()) {
                    let roles = self.view.rows.iter().map(|row| row.role.clone());
                    let shape: Vec<_> = roles.collect();
                    self.last = Some(Repeat {
                        action: action.clone(),
                        steady: last.is_some_and(|last| last.shape == shape),
                        shape,
                    });
                }
                self.step(&step, StepState::Running);
            }
            Verdict::Refuse(reason) => {
                result("REFUSED", &reason);
                return Next::Look { image: false };
            }
            Verdict::Ask(_) if early => {
                result("NOT DONE", LATER);
                return Next::Done;
            }
            Verdict::Ask(reason) => {
                let aim = match whole {
                    Some(window) => Aim::Window(window),
                    None if elsewhere => Aim::Elsewhere,
                    None => Aim::Target(row.as_ref().map(|row| row.id)),
                };
                if let Some(next) = self.settle(&step, &reason, aim, &mut result) {
                    return next;
                }
            }
        }
        if !draws && shot.is_none() {
            (self.stale, self.acted) = (true, true);
        }
        self.tell(Event::App(if elsewhere { String::new() } else { app }));
        let outcome = match (moves, ends, shot) {
            (_, _, Some(shot)) => self.shoot(&shot, &rules),
            (Some(moves), ..) => self.arrange(&moves, &rules),
            (_, Some(ends), _) => self.drag(&action, &ends, &rules),
            _ => self.act(&kind, &action, row.as_ref().map(|row| row.id), &rules),
        };
        match outcome {
            Err(error) if !self.alive() => {
                result("STOPPED", &error);
                self.step(&step, StepState::Stopped);
                Next::Stopped
            }
            Err(error) => {
                result("FAILED", &error);
                self.fail(&step);
                Next::Look { image: false }
            }
            Ok(detail) => {
                result("DONE", &detail);
                self.step(&step, StepState::Done);
                match kind.as_str() {
                    "open" | "window" | "scroll" | "context" => Next::Look { image: false },
                    _ => Next::Continue,
                }
            }
        }
    }

    /// Asks for a yes. Returns what comes next unless the user gave it.
    fn settle(
        &mut self,
        step: &str,
        reason: &str,
        aim: Aim,
        result: &mut dyn FnMut(&str, &str),
    ) -> Option<Next> {
        match self.confirm(step, reason, aim) {
            Ok(true) => None,
            Ok(false) if !self.refused() => Some(Next::Stopped),
            Ok(false) => {
                result("NOT DONE", "the user said no");
                Some(self.denied(step))
            }
            Err(problem) => {
                self.fail(step);
                result("NOT DONE", &problem);
                Some(Next::Look { image: false })
            }
        }
    }
    /// The picture that a `screenshot` asks for.
    fn shot(&mut self, action: &Value, rules: &Rules) -> Result<Shot, String> {
        let window = match (action["of"].as_str(), action["window"].as_i64()) {
            (Some("screen"), _) => None,
            (_, Some(id)) => Some(id),
            _ => Some(self.target.as_ref().ok_or("no window is open")?.id),
        };
        Ok(Shot {
            window: window.map(|id| self.open_window(id, rules)).transpose()?,
            marks: action["drawings"] == true,
            file: action["file"] == true,
        })
    }
    fn shoot(&mut self, shot: &Shot, rules: &Rules) -> Result<String, String> {
        let (control, host, epoch) = (self.control, self.host, self.epoch);
        let desktop = &mut *self.desktop;
        let judged = self.players.clone().unwrap_or_default();
        let strictest = judged.iter().map(|app| rules.access(app)).max();
        // An app can come onto the screen after the decision, also while the picture is taken.
        let clear = |desktop: &mut D| {
            if shot.window.is_some() {
                return Ok(());
            }
            for app in desktop.showing()? {
                let access = rules.access(&app);
                if access == Access::Blocked {
                    return Err(shot::in_view(&app));
                }
                let stricter = access == Access::Every || Some(access) > strictest;
                if stricter && !judged.contains(&app) {
                    return Err(format!("{app} came onto the screen, so try again"));
                }
            }
            Ok(())
        };
        let mut take = |file: &Path| {
            clear(desktop)?;
            ready(control, host, epoch, rules)?;
            desktop.picture(shot.window.as_ref(), file)?;
            clear(desktop)
        };
        (host.shoot)(shot, &mut take, &|| {
            ready(control, host, epoch, rules).is_ok()
        })
    }
    /// A window that is open and not blocked.
    fn open_window(&mut self, id: i64, rules: &Rules) -> Result<Window, String> {
        let windows = self.desktop.windows()?.into_iter();
        let mut windows = windows.filter(|window| !rules.blocked(&window.app));
        let found = windows.find(|window| window.id == id);
        found.ok_or("no such window".into())
    }
    /// Puts the window where `moves` says, unless the user uses the mouse in it.
    fn arrange(&mut self, moves: &Moves, rules: &Rules) -> Result<String, String> {
        let pid = moves.window.pid;
        let before = self.control.place.swap(pid, SeqCst);
        if before != pid {
            // The mouse was only looked at in the other app.
            std::thread::sleep(hand::NOTICE);
        }
        let done = self.place(moves, rules);
        self.control.place.store(before, SeqCst);
        done
    }
    fn place(&mut self, moves: &Moves, rules: &Rules) -> Result<String, String> {
        if !self.stays(&moves.window)? {
            return Err("the window changed meanwhile, so look again".into());
        }
        self.ready(rules)?;
        self.desktop.place(&moves.window, &moves.to)
    }
    /// The window that an `arrange` is for, and where it has to go. What the action leaves out
    /// stays as it is.
    fn arrangement(&mut self, action: &Value, rules: &Rules) -> Result<Moves, String> {
        let id = match action["window"].as_i64() {
            Some(id) => id,
            None => self.target.as_ref().ok_or("no window is open")?.id,
        };
        let window = self.open_window(id, rules)?;
        let screens = self.desktop.screens();
        let now = on(&window.bounds, &screens).ok_or("no such screen")?;
        let screen = match action["screen"].as_u64() {
            None => now,
            Some(number) => (number as usize)
                .checked_sub(1)
                .filter(|index| *index < screens.len())
                .ok_or("no such screen")?,
        };
        let parts = ["x", "y", "width", "height"];
        let wrong = |name: &&str| !action[*name].is_null() && action[*name].as_f64().is_none();
        let silent = parts.iter().all(|name| action[*name].is_null());
        if parts.iter().any(wrong) || silent && action["screen"].is_null() {
            return Err("say where, as parts of the screen from 0 to 1".into());
        }
        let was = part(&window.bounds, &screens[now]);
        let [x, y, width, height] = parts.map(|name| action[name].as_f64());
        let to = &screens[screen];
        let x = x.unwrap_or(was.x).clamp(0.0, 1.0 - SMALLEST);
        let y = y.unwrap_or(was.y).clamp(0.0, 1.0 - SMALLEST);
        let width = width
            .unwrap_or(was.width)
            .clamp(SMALLEST, (1.0 - x).max(SMALLEST));
        let height = height
            .unwrap_or(was.height)
            .clamp(SMALLEST, (1.0 - y).max(SMALLEST));
        let frame = Frame {
            x: to.x + x * to.width,
            y: to.y + y * to.height,
            width: width * to.width,
            height: height * to.height,
        };
        Ok(Moves {
            window,
            to: frame,
            part: Frame {
                x,
                y,
                width,
                height,
            },
            screen: screen + 1,
        })
    }
    /// Drags between the ends as they are now. They can have moved since `judged`, but what lies
    /// there must be the same.
    fn drag(&mut self, action: &Value, judged: &Ends, rules: &Rules) -> Result<String, String> {
        let window = self.same_window(rules)?;
        *self.target = Some(window.clone());
        let (control, host, epoch, shown) = (self.control, self.host, self.epoch, self.shown);
        let place = |view: &View| {
            let ends = ends(action, shown, view)?;
            if !ends.alike(judged) {
                return Err("something else is there now, so look again".into());
            }
            ready(control, host, epoch, rules)?;
            Ok((ends.from, ends.to))
        };
        self.desktop.drag(&window, &place)
    }
    /// Does what the user wants of Conch itself.
    fn widget(&mut self, action: &str, results: &mut Vec<String>) -> Next {
        let own = match action {
            "mute" => Own::Mute,
            "stop_listening" => Own::Off,
            "close" => Own::Close,
            _ => {
                results.push(
                    "FAILED widget: the action is mute, stop_listening, or close. Only the user can unmute"
                        .into(),
                );
                return Next::Look { image: false };
            }
        };
        if let Err(problem) = (self.host.own)(own) {
            results.push(format!("NOT DONE widget: {problem}"));
            return Next::Look { image: false };
        }
        results.push(format!("DONE widget {action}"));
        // An answer would open the widget again.
        if own == Own::Close {
            Next::Done
        } else {
            Next::Continue
        }
    }
    /// Reads the window again, so an id means what is there now.
    fn refresh(&mut self, rules: &Rules) -> Result<(), String> {
        let window = self.same_window(rules)?;
        let query = self.view.query.clone();
        self.view = self
            .desktop
            .view(&window, false, "conch", query.as_deref())?;
        *self.target = Some(window);
        self.stale = false;
        Ok(())
    }
    /// The target as it is now, if it is still open and allowed.
    fn same_window(&mut self, rules: &Rules) -> Result<Window, String> {
        let old = self.target.clone().ok_or("no window is open")?;
        let mut windows = self.desktop.windows()?.into_iter();
        let window = windows.find(|window| window.id == old.id && window.pid == old.pid);
        let window = window.ok_or("the window closed")?;
        if rules.blocked(&window.app) {
            return Err("the user blocked this app".into());
        }
        Ok(window)
    }

    /// Asks for a yes and waits for it without a time limit. What the action is about must still
    /// be the same when the question appears and when the yes comes.
    fn confirm(&mut self, step: &str, reason: &str, aim: Aim) -> Result<bool, String> {
        self.last = None;
        let (element, moves) = match aim {
            Aim::Elsewhere => (None, None),
            Aim::Window(window) => (None, Some(window)),
            Aim::Target(element) => (element, None),
        };
        let judged = self.target.as_ref();
        let judged = judged.filter(|_| matches!(aim, Aim::Target(_)));
        let mut judged = judged.map(|window| Print::of(window, &self.view));
        // A reading of the elements with some words leaves out what else changes, so the
        // whole window is read too and must stay the same as well.
        if let (Some(it), Some(window), Some(_)) =
            (&mut judged, self.target.clone(), &self.view.query)
        {
            let whole = self.desktop.view(&window, false, "conch-check", None);
            let whole = whole.inspect_err(|_| self.watch.lap("check"))?;
            it.around = Some(Box::new(Print::of(&window, &whole)));
        }
        let same = self.holds(judged.as_ref(), element);
        if same != Ok(true) {
            self.watch.lap("check");
        }
        if !same? {
            return Err("the window changed just now".into());
        }
        let number = self.control.ask();
        self.tell(Event::Ask(Question {
            number,
            step: step.into(),
            reason: reason.into(),
            app: match (&judged, moves) {
                (Some(it), _) => it.app.clone(),
                (_, Some(window)) => window.app.clone(),
                _ => String::new(),
            },
            window: match (&judged, moves) {
                (Some(it), _) => it.title.clone(),
                (_, Some(window)) => window.title.clone(),
                _ => String::new(),
            },
            // Only an action that does something with the fields needs a look at them.
            fields: judged
                .as_ref()
                .filter(|it| reason != safety::control(&it.app))
                .map(Print::all_fields)
                .unwrap_or_default(),
            partial: judged
                .as_ref()
                .is_some_and(|it| it.around.as_deref().unwrap_or(it).partial),
        }));
        self.watch.lap("check");
        let answer = loop {
            if !self.alive() {
                break None;
            }
            // An answer that was given counts, whatever the user did right after it.
            if let Some(yes) = self.control.asked.locked().answer {
                break Some(yes);
            }
            // Typing or dictating means that the user is busy with something newer than this.
            // Speech and the mouse can be about the question itself.
            let busy = held(self.control, self.host);
            if busy.is_some_and(|phase| !matches!(phase, Phase::Speaking | Phase::Mouse)) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        self.watch.lap("question");
        let given = match answer {
            Some(true) => "yes",
            Some(false) => "no",
            None => "no answer",
        };
        self.watch.note(given.into());
        self.control.asked.locked().open = false;
        self.tell(Event::Asked(number));
        if !self.alive() || answer == Some(false) {
            return Ok(false);
        }
        if answer.is_none() {
            return Err("the user turned to something else before answering".into());
        }
        self.control.approved.store(true, SeqCst);
        // What the user says can replace the request, so their words come first.
        while self.alive() && self.control.speaking.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // The comparison comes last, so nothing slow lies between it and the action.
        self.step(step, StepState::Running);
        let same = match moves {
            Some(window) => self.stays(window),
            None => self.holds(judged.as_ref(), element),
        };
        self.watch.lap("check");
        if !same? {
            log::info(
                "computer use",
                "A yes did not count, because the window had changed",
            );
            return Err(
                "the window changed while the user was deciding, so their yes no longer counts"
                    .into(),
            );
        }
        // A stop can have come during the wait or the comparison.
        Ok(self.alive())
    }

    /// Whether a window is still the same one in the same place.
    fn stays(&mut self, was: &Window) -> Result<bool, String> {
        let windows = self.desktop.windows()?;
        let now = windows.iter().find(|window| window.id == was.id);
        Ok(now.is_some_and(|now| {
            (now.pid, &now.app, now.bounds) == (was.pid, &was.app, was.bounds)
                && still(&now.title) == still(&was.title)
        }))
    }
    /// Whether the target still means what it did in `judged`.
    fn holds(&mut self, judged: Option<&Print>, element: Option<u32>) -> Result<bool, String> {
        let Some(judged) = judged else {
            return Ok(true);
        };
        // A window can be read while it is being drawn.
        for look in 0..LOOKS {
            if look > 0 {
                std::thread::sleep(Duration::from_millis(150));
            }
            let window = self.same_window(&(self.host.rules)())?;
            // The reading with the element comes last, right before the action.
            if let Some(around) = &judged.around {
                let whole = self.desktop.view(&window, false, "conch-check", None)?;
                if !around.same(&Print::of(&window, &whole), None, element.is_none()) {
                    continue;
                }
            }
            let query = self.view.query.as_deref();
            let view = self.desktop.view(&window, false, "conch-check", query)?;
            if judged.holds(&Print::of(&window, &view), element) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn act(
        &mut self,
        kind: &str,
        action: &Value,
        row: Option<u32>,
        rules: &Rules,
    ) -> Result<String, String> {
        let token = row.map(|id| format!("{}:{id}", self.view.snapshot));
        let token = token.as_deref();
        let element = || token.ok_or("it needs the id of an element");
        let text = action["text"].as_str().unwrap_or_default();
        if kind == "open" {
            return self.open(action, rules);
        }
        if kind == "window" {
            let window = self.open_window(action["id"].as_i64().unwrap_or_default(), rules)?;
            self.ready(rules)?;
            // Some windows refuse, and the app works behind the others too.
            let _ = self.desktop.raise(&window);
            self.control.place.store(window.pid, SeqCst);
            *self.target = Some(window);
            return Ok("ok".into());
        }
        if kind == "media" {
            // The key goes to whatever plays now.
            if self.desktop.players() != self.players {
                return Err("another app plays now".into());
            }
            self.ready(rules)?;
            return self
                .desktop
                .media(action["action"].as_str().unwrap_or_default());
        }
        if kind == "volume" {
            let was = self.desktop.sound()?;
            let next = was.after(action)?;
            self.ready(rules)?;
            let now = self.desktop.set_sound(&next)?;
            return Ok(format!(
                "the volume was {} and is {}",
                was.name(),
                now.name()
            ));
        }
        let (control, host, epoch) = (self.control, self.host, self.epoch);
        let window = self.target.clone().ok_or("no window is open")?;
        if kind == "point" {
            return self.point(&window, action, row, rules);
        }
        if kind == "draw" {
            return self.draw(&window, action, rules);
        }
        // A link loads a page, which can come after the next reading.
        let link = row.and_then(|id| self.view.rows.iter().find(|row| row.id == id));
        if matches!(kind, "press" | "double") && link.is_some_and(|row| row.role == "AXLink") {
            let before = Print::of(&window, &self.view);
            *self.loading = Some((before, self.view.query.clone()));
        }
        // Nothing may come between this and the input.
        self.ready(rules)?;
        match kind {
            "press" => self.desktop.press(element()?),
            "double" => self.desktop.double(element()?),
            "context" => {
                // A menu brings its window to the front, which the driver refuses to do.
                let _ = self.desktop.raise(&window);
                self.ready(rules)?;
                self.desktop.context(element()?)
            }
            "set" => self.desktop.set(element()?, text),
            "key" => {
                let again = || ready(control, host, epoch, rules).is_ok();
                self.desktop
                    .key(&window, token, &safety::keys(action)?, &again)
            }
            "menu" => self.desktop.menu(&window, &list(action, "path")),
            "scroll" => self.desktop.scroll(
                &window,
                token,
                action["direction"].as_str().unwrap_or("down"),
            ),
            "type" => {
                let characters: Vec<char> = text.chars().collect();
                let mut detail = "ok".to_string();
                for (index, chunk) in characters.chunks(CHUNK).enumerate() {
                    let typed = |error| {
                        let typed: String = characters[..index * CHUNK].iter().collect();
                        format!("{error}; only this was typed: {typed:?}")
                    };
                    self.ready(rules).map_err(typed)?;
                    let chunk: String = chunk.iter().collect();
                    let again = || ready(control, host, epoch, rules).is_ok();
                    let sent = self.desktop.type_text(&window, element()?, &chunk, &again);
                    detail = sent.map_err(typed)?;
                }
                Ok(detail)
            }
            _ => Err("unknown action".into()),
        }
    }

    /// Draws a loop around an element or a place in the picture.
    fn point(
        &mut self,
        window: &Window,
        action: &Value,
        row: Option<u32>,
        rules: &Rules,
    ) -> Result<String, String> {
        let view = &self.view;
        let frame = if let Some(id) = row {
            let row = view.rows.iter().find(|row| row.id == id);
            row.ok_or("no such element")?.frame
        } else {
            let (x, y) = spot(action, self.shown, &self.view)?;
            square((x, y), 12.0)
        };
        let frame = frame
            .within(&view.bounds)
            .ok_or("it is outside of the visible part of the window, so scroll to it first")?;
        let ring = ink::ring(&frame);
        let about = ink::extent(&ring.points);
        self.mark(window, vec![ring], about, action, rules)
    }
    /// Draws the lines of the action over the picture that the model saw.
    fn draw(&mut self, window: &Window, action: &Value, rules: &Rules) -> Result<String, String> {
        if self.acted && self.shown.image.is_some() {
            return Err("the window can have changed after the picture, so look again".into());
        }
        let strokes = action["strokes"].as_array().filter(|all| !all.is_empty());
        let strokes = strokes.ok_or("it needs \"strokes\", each with a \"path\"")?;
        let ink = strokes
            .iter()
            .take(STROKES)
            .map(|stroke| {
                let path = stroke["path"].as_array().filter(|path| path.len() > 1);
                let path = path.ok_or("a path needs at least two points")?;
                let points = path
                    .iter()
                    .take(POINTS)
                    .map(|point| over(&point[0], &point[1], self.shown, &self.view));
                Ok(Stroke {
                    points: points.collect::<Result<_, _>>()?,
                    closed: stroke["closed"] == true,
                    arrow: stroke["arrow"] == true,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        // The note says what an arrow means, so it stands where the arrow comes from.
        let about = match ink.iter().find(|stroke| stroke.arrow) {
            Some(arrow) => square(arrow.points[0], 4.0),
            None => {
                let points: Vec<_> = ink.iter().flat_map(|s| s.points.clone()).collect();
                ink::extent(&points)
            }
        };
        self.mark(window, ink, about, action, rules)
    }
    fn mark(
        &mut self,
        window: &Window,
        ink: Vec<Stroke>,
        about: Frame,
        action: &Value,
        rules: &Rules,
    ) -> Result<String, String> {
        let note = action["text"].as_str().unwrap_or_default();
        // A frame around other things is mostly empty.
        let text = |row: &&safety::Row| {
            let (label, value) = (&row.label, &row.value);
            let empty = label.is_empty() && value.is_empty();
            !empty && !GROUPS.contains(&&*row.role)
        };
        let mark = Mark {
            window: window.id,
            bounds: self.view.bounds,
            ink,
            note: note.trim().chars().take(NOTE).collect(),
            about,
            text: self
                .view
                .rows
                .iter()
                .filter(text)
                .map(|r| r.frame)
                .collect(),
        };
        if std::mem::take(self.old) {
            let _ = (self.host.draw)(None, &|| true);
        }
        if !(self.host.draw)(Some(mark.clone()), &|| self.alive())? {
            self.ready(rules)?;
            self.desktop.raise(window)?;
            if !(self.host.draw)(Some(mark), &|| self.alive())? {
                return Err("another window covers it".into());
            }
        }
        Ok("ok".into())
    }

    fn open(&mut self, action: &Value, rules: &Rules) -> Result<String, String> {
        if let Some(url) = action["url"].as_str() {
            let before = self.desktop.windows()?.first().cloned();
            if self.desktop.opener(url) != self.opener {
                return Err("another app opens that address now".into());
            }
            self.ready(rules)?;
            self.desktop.open_url(url)?;
            *self.target = None;
            // The browser needs a moment to come forward.
            let start = Instant::now();
            while self.alive() && start.elapsed() < Duration::from_secs(4) {
                std::thread::sleep(Duration::from_millis(150));
                if self.desktop.windows()?.first().cloned() != before {
                    break;
                }
            }
            return Ok("opened".into());
        }
        let name = action["app"].as_str().ok_or("open needs an app or a url")?;
        self.ready(rules)?;
        let pid = self.desktop.open_app(name)?;
        let start = Instant::now();
        let mut reopened = false;
        loop {
            if !self.alive() {
                return Err("stopped while it was opening".into());
            }
            if let Some(window) = self
                .desktop
                .windows()?
                .into_iter()
                .find(|window| window.pid == pid)
            {
                // The name in the request can differ from the one macOS shows.
                if (self.host.rules)().blocked(&window.app) {
                    return Err(safety::off_limits(&window.app));
                }
                self.ready(rules)?;
                // Some windows refuse, and the app works behind the others too.
                let _ = self.desktop.raise(&window);
                *self.target = Some(window);
                return Ok("opened".into());
            }
            // An app that just started takes longer to show its window than one that runs.
            if !reopened && start.elapsed() > REOPEN {
                reopened = true;
                self.ready(rules)?;
                self.desktop.reopen_app(name)?;
            }
            if start.elapsed() > Duration::from_secs(8) {
                return Err(format!("{name:?} opened no window on this Space"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// What the user decides about when Conch asks.
enum Aim<'a> {
    /// Something outside of any window.
    Elsewhere,
    /// The target, as `self.view` shows it, with the element that the action uses, if any.
    Target(Option<u32>),
    /// A window as a whole.
    Window(&'a Window),
}
/// Where a window has to go.
struct Moves {
    window: Window,
    to: Frame,
    /// The same in parts of the screen.
    part: Frame,
    /// The number of the screen, from 1.
    screen: usize,
}
impl Moves {
    fn name(&self) -> String {
        let (app, screen) = (&self.window.app, self.screen);
        let percent = |part: f64| (part * 100.0).round();
        let Frame {
            x,
            y,
            width,
            height,
        } = self.part;
        let [x, y, width, height] = [x, y, width, height].map(percent);
        let half = match [x, y, width, height].map(|part| part as u8) {
            [0, 0, 100, 100] => return format!("Make {app} fill screen {screen}"),
            [0, 0, 50, 100] => "left",
            [50, 0, 50, 100] => "right",
            [0, 0, 100, 50] => "top",
            [0, 50, 100, 50] => "bottom",
            _ => {
                return format!(
                    "Move {app} to screen {screen}, {width}% by {height}% of it, {x}% from the left and {y}% from the top"
                );
            }
        };
        format!("Move {app} to the {half} half of screen {screen}")
    }
}
/// The two ends of a drag.
struct Ends {
    from: (f64, f64),
    to: (f64, f64),
    /// The element at the second one.
    onto: Option<safety::Row>,
    /// Everything that lies under either of them.
    under: Vec<safety::Row>,
}
impl Ends {
    /// Whether the same things lie there. Their numbers and places can be other ones.
    fn alike(&self, other: &Self) -> bool {
        let name =
            |row: &safety::Row| (row.role.clone(), row.label.clone(), row.identifier.clone());
        let all = |ends: &Self| {
            let rows = ends.onto.iter().chain(&ends.under);
            rows.map(name).collect::<Vec<_>>()
        };
        all(self) == all(other)
    }
}

/// Where a drag begins and ends in `view`, and what is there.
fn ends(action: &Value, shown: &View, view: &View) -> Result<Ends, String> {
    let place = |id: &Value| {
        let id = id.as_u64().ok_or("it needs the id of an element")?;
        let seen = shown.rows.iter().find(|row| u64::from(row.id) == id);
        let now = seen.and_then(|seen| again(seen, shown, view));
        let now = now.ok_or("the latest view has no such element, or another one")?;
        let seen = now.frame.within(&view.bounds);
        let seen = seen.ok_or("one end of it is out of sight, so scroll to it first")?;
        Ok::<_, String>((middle(&seen), now.clone()))
    };
    let (from, _) = place(&action["id"])?;
    // The mouse reaches whatever lies at a place, also what is behind something smaller. The
    // title of a whole window or page says nothing about a place in it.
    let at = |at: (f64, f64)| {
        let covers = move |row: &&safety::Row| {
            let (x, y) = (at.0 - row.frame.x, at.1 - row.frame.y);
            let whole = matches!(row.role.as_str(), "AXWindow" | "AXWebArea");
            let inside = (0.0..row.frame.width).contains(&x);
            !whole && inside && (0.0..row.frame.height).contains(&y)
        };
        view.rows.iter().filter(covers)
    };
    let (to, onto) = if action["to"].is_null() {
        let to = spot(action, shown, view)?;
        // The smallest one is what the user sees there.
        let size = |row: &&safety::Row| row.frame.width * row.frame.height;
        let row = at(to).min_by(|a, b| size(a).total_cmp(&size(b)));
        (to, row.cloned())
    } else {
        let (to, row) = place(&action["to"])?;
        (to, Some(row))
    };
    Ok(Ends {
        from,
        to,
        onto,
        under: at(from).chain(at(to)).cloned().collect(),
    })
}
/// A place on the screen that the action names by `x` and `y` in the picture of the window.
fn spot(action: &Value, shown: &View, view: &View) -> Result<(f64, f64), String> {
    if action["x"].is_null() || action["y"].is_null() {
        return Err("it needs the id of an element, or x and y in a picture".into());
    }
    over(&action["x"], &action["y"], shown, view)
}
/// Where a point of the picture that the model saw is on the screen.
fn over(x: &Value, y: &Value, shown: &View, view: &View) -> Result<(f64, f64), String> {
    let point = x.as_f64().zip(y.as_f64());
    let (x, y) = point.ok_or("a point is two numbers, x and y")?;
    if shown.image.is_none() || shown.size.0 <= 0.0 {
        return Err("look with a picture first".into());
    }
    if shown.bounds != view.bounds {
        return Err("the window moved after the picture".into());
    }
    let inside = |at: f64, size: f64| (-1.0..=size + 1.0).contains(&at);
    if !inside(x, shown.size.0) || !inside(y, shown.size.1) {
        return Err("a point is outside of the picture".into());
    }
    // The picture can be smaller than the window.
    let scale = view.bounds.width / shown.size.0;
    Ok((view.bounds.x + x * scale, view.bounds.y + y * scale))
}

/// The smallest part of a screen that a window gets, in each direction.
const SMALLEST: f64 = 0.1;
/// The square with `at` in the middle that goes `room` far from it.
fn square(at: (f64, f64), room: f64) -> Frame {
    Frame {
        x: at.0 - room,
        y: at.1 - room,
        width: 2.0 * room,
        height: 2.0 * room,
    }
}
fn middle(frame: &Frame) -> (f64, f64) {
    (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0)
}
/// The screen that the middle of a window is on, or the first one when it is on none.
fn on(window: &Frame, screens: &[Frame]) -> Option<usize> {
    let (x, y) = middle(window);
    let holds = |screen: &Frame| {
        (screen.x..screen.x + screen.width).contains(&x)
            && (screen.y..screen.y + screen.height).contains(&y)
    };
    let found = screens.iter().position(holds);
    found.or((!screens.is_empty()).then_some(0))
}
/// Where `window` is on `screen`, in parts of it.
fn part(window: &Frame, screen: &Frame) -> Frame {
    Frame {
        x: (window.x - screen.x) / screen.width,
        y: (window.y - screen.y) / screen.height,
        width: window.width / screen.width,
        height: window.height / screen.height,
    }
}
/// Where a window is, for the model.
fn share(window: &Frame, screens: &[Frame]) -> Option<String> {
    let number = on(window, screens)?;
    let at = part(window, &screens[number]);
    Some(format!(
        "Place: screen {} of {}, x {:.2}, y {:.2}, width {:.2}, height {:.2}\n",
        number + 1,
        screens.len(),
        at.x,
        at.y,
        at.width,
        at.height
    ))
}

/// How many elements before and after the position of a player can belong to it.
const PLAYER: usize = 15;
/// `text` of a window without what changes by itself while something plays: the position, the
/// times next to it, and what a browser adds to the name of a tab. A slider counts as the position
/// by its name, or without one by its time and a button that plays or pauses. Any other slider is
/// a choice of the user and stays.
fn still(text: &str) -> String {
    static TAB: LazyLock<Regex> = LazyLock::new(|| {
        let added = r" - Audio (?:playing|muted)| - (?:High m|M)emory usage - [\d.,]+ [KMG]B";
        Regex::new(added).unwrap()
    });
    static POSITION: LazyLock<Regex> = LazyLock::new(|| {
        let name = r#"(?i)^AXSlider "[^"]*\b(?:seek|scrub\w*|timeline|playhead|position|progress|elapsed)\b"#;
        Regex::new(name).unwrap()
    });
    static UNNAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^AXSlider(?: "")? = "-?\d{1,2}(?::\d{2}){1,2}\b"#).unwrap());
    static BUTTON: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)^AXButton "(?:play|pause)\b"#).unwrap());
    static NEXT_TO_IT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"^AX(?:ProgressIndicator|ValueIndicator|LevelIndicator)\b.*$"#,
            r#"|^AXStaticText(?: "[^"]*")? = "-?\d{1,2}(?::\d{2}){1,2}(?: (?:/|of) \d{1,2}(?::\d{2}){1,2})?""#,
        ))
        .unwrap()
    });
    let lines: Vec<_> = text.lines().map(|line| TAB.replace_all(line, "")).collect();
    let near = |index: usize| index.saturating_sub(PLAYER)..(index + PLAYER + 1).min(lines.len());
    let position = |(index, line): (usize, &Cow<str>)| {
        let beside = || lines[near(index)].iter().any(|line| BUTTON.is_match(line));
        POSITION.is_match(line) || UNNAMED.is_match(line) && beside()
    };
    let plays: Vec<_> = lines.iter().enumerate().map(position).collect();
    let still = lines.iter().enumerate().map(|(index, line)| {
        if plays[index] {
            "".into()
        } else if plays[near(index)].contains(&true) {
            NEXT_TO_IT.replace_all(line, "")
        } else {
            line.clone()
        }
    });
    still.collect::<Vec<_>>().join("\n")
}

/// How many lines around an element tell it from another one of the same name.
const AROUND: usize = 5;
/// The lines right before and right after the element `id`, without their numbers.
fn around(view: &View, id: u32) -> Option<[Vec<String>; 2]> {
    let (number, lines) = (format!("[{id}] "), view.tree.lines().collect::<Vec<_>>());
    let at = lines.iter().position(|line| {
        let line = line.trim_start().trim_start_matches("- ");
        line.starts_with(&number)
    })?;
    let plain = |lines: &[&str]| {
        let lines = lines.iter().map(|line| {
            let text = line.split_once("] ").map_or(*line, |(_, text)| text);
            durations(text).2
        });
        lines.collect()
    };
    let after = lines.len().min(at + 1 + AROUND);
    Some([
        plain(&lines[at.saturating_sub(AROUND)..at]),
        plain(&lines[at + 1..after]),
    ])
}
/// The element `shown` of the view `from` in the view `to`. An app that adds or removes others
/// gives it another number, and another element its old one. Of several with one name it is the one
/// that has the same lines around it.
fn again<'a>(shown: &safety::Row, from: &View, to: &'a View) -> Option<&'a safety::Row> {
    let same = |row: &&safety::Row| {
        row.role == shown.role && row.label == shown.label && row.identifier == shown.identifier
    };
    let all: Vec<_> = to.rows.iter().filter(same).collect();
    let before: Vec<_> = from.rows.iter().filter(same).collect();
    if all.len() == 1 && before.len() == 1 {
        return Some(all[0]);
    }
    let was = around(from, shown.id)?;
    // Both sides count: after an element went away, the one before it is followed by the same
    // lines. At the top of a window, new lines come where there were none.
    let next_to_it = |row: &&&safety::Row| {
        around(to, row.id).is_some_and(|is| {
            let top = was[0].len() < AROUND && !was[0].is_empty();
            was[1] == is[1] && (was[0] == is[0] || top && is[0].ends_with(&was[0]))
        })
    };
    let mut found = all.iter().filter(next_to_it);
    match (found.next(), found.next()) {
        (Some(one), None) => Some(one),
        // Nothing tells them apart, so the window has to be as it was.
        (Some(_), Some(_)) if from.tree == to.tree => {
            all.into_iter().find(|row| row.id == shown.id)
        }
        _ => None,
    }
}
/// How far apart two elements can be in the same place, in points.
const PLACE: f64 = 3.0;
/// The shortest text that counts as the same one when words were added to its end. A shorter one
/// can be a list of people.
const GROWS: usize = 80;

/// The seconds that the durations in `text` have together, the size of their smallest unit, and
/// `text` without them. "$2m" is none, and "just now" is one of no seconds.
fn durations(text: &str) -> (f64, f64, String) {
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        let unit = r"\d+(?:\.\d+)? ?(?:h|hours?|m|min|mins|minutes?|s|secs?|seconds?)\b";
        let now = r#""(?:just )?now""#;
        Regex::new(&format!(
            r"[$\x{{20ac}}\x{{a3}}\x{{a5}}] ?[\d.,]+ ?\w*|{now}|\b{unit}(?: ?{unit})*(?: ago\b)?"
        ))
        .unwrap()
    });
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?) ?([hms])").unwrap());
    let (mut sum, mut step) = (0.0, f64::MAX);
    let money = |run: &str| run.starts_with(['$', '\u{20ac}', '\u{a3}', '\u{a5}']);
    for run in RUN.find_iter(text).filter(|run| !money(run.as_str())) {
        if run.as_str().starts_with('"') {
            step = step.min(60.0);
        }
        for part in PART.captures_iter(run.as_str()) {
            let size = match &part[2] {
                "h" => 3600.0,
                "m" => 60.0,
                _ => 1.0,
            };
            sum += part[1].parse::<f64>().unwrap_or_default() * size;
            step = size.min(step);
        }
    }
    let rest = RUN.replace_all(text, |run: &regex::Captures| match &run[0] {
        money_run if money(money_run) => money_run.to_string(),
        now if now.starts_with('"') => "\"#\"".into(),
        _ => "#".into(),
    });
    (sum, step, rest.into_owned())
}
/// Whether `old` can have become `new` by itself within `passed` seconds: a duration went on, or
/// a long text is still being written.
fn went_on(old: &str, new: &str, passed: f64) -> bool {
    let (before, small, rest) = durations(old);
    let (after, smaller, other) = durations(new);
    // Hours do not tick while somebody reads a question. They are a choice.
    let step = small.min(smaller);
    if rest == other && rest != old && step <= 60.0 && (after - before).abs() <= passed + step {
        return true;
    }
    let (Some(start), true) = (old.strip_suffix('"'), old.starts_with("AXStaticText")) else {
        return false;
    };
    let text = start.split_once('"').map_or("", |(_, text)| text);
    text.chars().count() >= GROWS
        && new.starts_with(start)
        // More digits would make it another number.
        && !start.ends_with(|last: char| last.is_ascii_digit())
}

/// How often a window that changed is read again before a yes is lost.
const LOOKS: usize = 3;
/// The most words of a text that says one thing, such as a name or a price, and of one that says it
/// without any word that stays.
const FEW: usize = 6;
const BARE: usize = 2;
/// Whether `new` says the same as `old` about something else: another number, or another name.
fn alike(old: &str, new: &str) -> bool {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
    let (Some((kind, old)), Some((other, new))) = (old.split_once(' '), new.split_once(' ')) else {
        return false;
    };
    let numbered = |text: &str| NUMBER.replace_all(text, "#").into_owned();
    let words = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words = words.filter(|word| !word.is_empty());
        words.map(str::to_lowercase).collect()
    };
    let (before, after) = (words(old), words(new));
    let most = before.len().max(after.len());
    let shared = before.iter().filter(|word| after.contains(word)).count();
    let all = shared > 0 && shared == before.len().min(after.len());
    let few = most <= FEW && shared > 0 && (all || 2 * shared >= most);
    kind == other && (numbered(old) == numbered(new) || few || most <= BARE)
}

/// The short text right after each text that a window shows once, such as the name after "To".
fn values(lines: &[Line]) -> HashMap<&str, &str> {
    let text = |line: &&Line| line.text.starts_with("AXStaticText");
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for line in lines {
        *seen.entry(&line.text).or_default() += 1;
    }
    let pairs = lines
        .windows(2)
        .filter(|pair| pair.iter().all(|l| text(&l)));
    pairs
        .filter(|pair| seen[&*pair[0].text] == 1)
        .filter(|pair| count(&pair[1].text) <= BARE)
        .map(|pair| (&*pair[0].text, &*pair[1].text))
        .collect()
}
/// The words of the text of a line, without the kind of its element.
fn count(line: &str) -> usize {
    let text = line.split_once(' ').map_or("", |(_, text)| text);
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|word| !word.is_empty()).count()
}

/// How many lines that both have come before each line of `old`, and before each line of `new`.
/// Lines with the same number are in the same place, however far the others were moved.
fn places(old: &[Line], new: &[Line]) -> (Vec<usize>, Vec<usize>) {
    let same = |a: usize, b: usize| old[a].text == new[b].text;
    // The longest common part of what follows each pair of lines.
    let mut rest = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for a in (0..old.len()).rev() {
        for b in (0..new.len()).rev() {
            rest[a][b] = if same(a, b) {
                rest[a + 1][b + 1] + 1
            } else {
                rest[a + 1][b].max(rest[a][b + 1])
            };
        }
    }
    let (mut before, mut after) = (vec![0; old.len()], vec![0; new.len()]);
    let (mut a, mut b, mut common) = (0, 0, 0);
    while a < old.len() || b < new.len() {
        if a < old.len() && b < new.len() && same(a, b) {
            (before[a], after[b]) = (common, common);
            (a, b, common) = (a + 1, b + 1, common + 1);
        } else if b == new.len() || a < old.len() && rest[a + 1][b] >= rest[a][b + 1] {
            before[a] = common;
            a += 1;
        } else {
            after[b] = common;
            b += 1;
        }
    }
    (before, after)
}

/// One line of a window, with its element if it has one.
#[derive(Clone)]
struct Line {
    /// Its number from the top.
    at: usize,
    id: Option<u32>,
    text: String,
    frame: Option<Frame>,
}
/// What a window shows, without the parts that differ between two readings of the same thing.
#[derive(Clone)]
struct Print {
    app: String,
    title: String,
    lines: Vec<Line>,
    fields: Vec<String>,
    partial: bool,
    read: Instant,
    /// The whole window, when the reading had only the elements with some words.
    around: Option<Box<Print>>,
}
impl Print {
    fn of(window: &Window, view: &View) -> Self {
        let parts = view.tree.lines().map(|line| {
            line.split_once("] ").map_or((None, line), |(start, text)| {
                (
                    start.rsplit('[').next().and_then(|id| id.parse().ok()),
                    text,
                )
            })
        });
        let (ids, texts): (Vec<Option<u32>>, Vec<_>) = parts.unzip();
        let frame = |id: u32| view.rows.iter().find(|row| row.id == id).map(|r| r.frame);
        let texts = still(&texts.join("\n"));
        let lines = ids.into_iter().zip(texts.split('\n'));
        Self {
            app: window.app.clone(),
            title: still(&window.title),
            lines: lines
                .enumerate()
                .map(|(at, (id, text))| Line {
                    at,
                    id,
                    text: text.into(),
                    frame: id.and_then(frame),
                })
                .collect(),
            fields: view
                .rows
                .iter()
                .filter(|row| safety::text_field(&row.role) && !row.value.is_empty())
                .map(|row| format!("{}: {}", row.name(), row.value))
                .collect(),
            partial: view.partial,
            read: Instant::now(),
            around: None,
        }
    }
    /// The filled-in fields of the whole window, and those that only the found elements have.
    /// A field in both readings counts once, and two alike in one count twice.
    fn all_fields(&self) -> Vec<String> {
        let Some(around) = &self.around else {
            return self.fields.clone();
        };
        let (mut fields, mut left) = (around.fields.clone(), around.fields.clone());
        for field in &self.fields {
            match left.iter().position(|it| it == field) {
                Some(at) => drop(left.swap_remove(at)),
                None => fields.push(field.clone()),
            }
        }
        fields
    }
    /// Whether a yes to this still counts for `now`. A window can go on by itself: a duration
    /// counts up, and a conversation gets new lines, which move the others. What the question
    /// showed, the `element` that the action uses, and everything that still has its place must
    /// be the same. An action without an element goes wherever the keyboard is, so nothing may
    /// be added or gone for it.
    fn holds(&self, now: &Self, element: Option<u32>) -> bool {
        self.same(now, element, element.is_none())
    }
    /// What `holds` decides, also for a reading without `element`. With `keys`, the action goes
    /// wherever the keyboard is.
    fn same(&self, now: &Self, element: Option<u32>, keys: bool) -> bool {
        if (&self.app, &self.title, &self.fields, self.partial)
            != (&now.app, &now.title, &now.fields, now.partial)
        {
            return false;
        }
        let passed = now.read.saturating_duration_since(self.read).as_secs_f64();
        let without = |lines: &'_ [Line], others: &[Line]| {
            let mut left: Vec<&str> = others.iter().map(|line| &*line.text).collect();
            let mut rest = vec![];
            for line in lines {
                match left.iter().position(|text| *text == line.text) {
                    Some(at) => drop(left.swap_remove(at)),
                    None => rest.push(line.clone()),
                }
            }
            rest
        };
        let (gone, new) = (
            without(&self.lines, &now.lines),
            without(&now.lines, &self.lines),
        );
        if keys && self.lines.len() != now.lines.len() {
            return false;
        }
        if element.is_some() && gone.iter().any(|line| line.id == element) {
            return false;
        }
        // A dialog takes over the window. What has no place cannot be told from a replacement.
        let dialog = |line: &Line| {
            ["AXSheet", "AXDialog"]
                .iter()
                .any(|d| line.text.starts_with(d))
        };
        let loose = |lines: &[Line]| lines.iter().any(|line| line.frame.is_none());
        if new.iter().any(dialog) || loose(&gone) && loose(&new) {
            return false;
        }
        // A text of another length keeps its left end, its right one, or its middle.
        let near = |a: &Frame, b: &Frame| {
            let ends = [
                a.x - b.x,
                a.x + a.width - b.x - b.width,
                a.x + a.width / 2.0 - b.x - b.width / 2.0,
            ];
            (a.y - b.y).abs() <= PLACE && ends.iter().any(|end| end.abs() <= PLACE)
        };
        // New lines move the others, so a text can have changed and moved.
        let (before, after) = if gone.is_empty() || new.is_empty() {
            (vec![], vec![])
        } else {
            places(&self.lines, &now.lines)
        };
        let (was, is) = (values(&self.lines), values(&now.lines));
        let changed = |(label, old): (&&str, &&str)| {
            is.get(label)
                .is_some_and(|new| new != old && !went_on(old, new, passed))
        };
        if was.iter().any(changed) {
            return false;
        }
        let moved = |old: &Line| {
            new.iter().any(|new| {
                before[old.at] == after[new.at]
                    && alike(&old.text, &new.text)
                    && !went_on(&old.text, &new.text, passed)
            })
        };
        !gone.iter().any(moved)
            && gone.iter().all(|old| {
                let mut here = new.iter().filter(|new| {
                    let places = old.frame.as_ref().zip(new.frame.as_ref());
                    places.is_some_and(|(a, b)| near(a, b))
                });
                if keys {
                    return here.any(|new| went_on(&old.text, &new.text, passed));
                }
                here.all(|new| went_on(&old.text, &new.text, passed))
            })
    }
}
fn list(action: &Value, name: &str) -> Vec<String> {
    let items = action[name].as_array().into_iter().flatten();
    let items = items.filter_map(|item| item.as_str());
    items.map(str::to_string).collect()
}

/// The action in words, whole: an approval must show everything it would do.
fn describe(action: &Value, name: Option<&str>, onto: Option<&str>) -> String {
    let name = name.unwrap_or_default();
    let word = |key: &str| action[key].as_str().unwrap_or_default();
    match action["do"].as_str().unwrap_or_default() {
        "open" => format!("Open {}{}", word("app"), word("url")),
        "window" => "Switch window".into(),
        "press" => format!("Press {name}"),
        "double" => format!("Double-click {name}"),
        "context" => format!("Open the menu of {name}"),
        "drag" => format!("Drag {name} to {}", onto.unwrap_or("another place")),
        "type" => format!("Type \"{}\" in {name}", word("text")),
        "set" => format!("Set {name} to \"{}\"", word("text")),
        "key" => format!(
            "Press {}{}",
            safety::keys(action).unwrap_or_default().join("+"),
            if name.is_empty() {
                String::new()
            } else {
                format!(" in {name}")
            }
        ),
        "menu" => format!("Choose {}", list(action, "path").join(" > ")),
        "scroll" => format!("Scroll {}", word("direction")),
        "media" => match word("action") {
            "next" => "Skip to the next one".into(),
            "previous" => "Go back to the one before".into(),
            "play" => "Play".into(),
            _ => "Pause".into(),
        },
        "volume" => sound::step(action),
        "draw" if word("text").is_empty() => "Draw".into(),
        "draw" => format!("Draw {}", word("text")),
        "point" if name.is_empty() => format!("Point at {}", word("text")),
        "point" => format!("Point at {name}"),
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;

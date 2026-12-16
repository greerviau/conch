//! Listens to the user: connects the decisions of `voice` to the microphone, the recognizer, and
//! the agent.

use super::phrase::{self, Phrase, Sensitivity};
use super::voice::{Act, Job, Listening, Options, Sight, Voice};
use super::{Computer, Order, ears, widget};
use crate::{
    app::{self, AppState},
    audio,
    lock::Locked,
    log,
    pipeline::Recognizer,
    platform,
    session::Phase,
    shortcuts::{Escape, NativeRegistry},
};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering::SeqCst},
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// How long the loop waits for news while the microphone is on.
const TICK: Duration = Duration::from_millis(30);

/// What happened.
pub enum Note {
    /// The shortcut went down or up.
    Key(bool),
    /// The microphone button of the widget.
    Button,
    /// The user stopped everything or began to type.
    Cancel,
    /// Conch finished an answer.
    Answered,
    /// The settings now, or nothing while computer use is off.
    Configure(Option<Options>),
    /// Audio and the end of the capture with this number.
    Audio(u64, Vec<f32>),
    Closed(u64, Option<String>),
    Recognized(u64, Result<String, String>),
}
#[derive(Clone, Copy, Default)]
pub struct Situation {
    /// Whether a request runs or Conch speaks.
    pub busy: bool,
    /// Whether a question waits for the user.
    pub asking: bool,
    pub dictating: bool,
}
/// What listening needs from the rest of Conch.
pub trait Room {
    fn situation(&self) -> Situation;
    /// Starts or stops the microphone. `open` is for open mic, which hears while Conch speaks.
    fn microphone(&mut self, capture: u64, on: bool, open: bool);
    /// Does everything else that listening asks for.
    fn act(&mut self, act: Act);
    fn show(&mut self, sight: &Sight);
}

/// Listens until no more notes can come.
pub fn serve(notes: &Receiver<Note>, room: &mut impl Room) {
    let mut voice = Voice::default();
    let mut shown = Sight::default();
    let (mut capture, mut open, mut dictated) = (0, false, false);
    let mut on = false;
    loop {
        let note = if voice.idle() {
            match notes.recv() {
                Ok(note) => Some(note),
                Err(_) => return,
            }
        } else {
            match notes.recv_timeout(TICK) {
                Ok(note) => Some(note),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        let now = room.situation();
        voice.situation(now.busy, now.asking);
        let mut acts = vec![];
        // Dictation comes first: Conch listens to nothing else meanwhile.
        if now.dictating && !dictated {
            acts.extend(voice.cancel());
        }
        dictated = now.dictating;
        acts.extend(match note {
            None => voice.tick(Instant::now()),
            Some(Note::Key(_) | Note::Button) if !on => vec![],
            Some(Note::Key(true)) if now.dictating => vec![Act::Widget],
            Some(Note::Key(down)) => voice.key(down, Instant::now()),
            Some(Note::Button) if now.dictating && !open => vec![],
            Some(Note::Button) => voice.button(),
            Some(Note::Cancel) => voice.cancel(),
            Some(Note::Answered) => {
                voice.answered();
                vec![]
            }
            Some(Note::Configure(Some(options))) => {
                (on, open) = (true, options.mode == Listening::OpenMic);
                voice.configure(options)
            }
            Some(Note::Configure(None)) => {
                on = false;
                voice.quit()
            }
            Some(Note::Audio(number, samples)) if number == capture && !now.dictating => {
                voice.feed(&samples)
            }
            Some(Note::Closed(number, error)) if number == capture => voice.closed(error),
            Some(Note::Recognized(number, text)) => voice.recognized(number, text),
            Some(Note::Audio(..) | Note::Closed(..)) => vec![],
        });
        for act in acts {
            perform(act, room, &mut capture, open);
        }
        let sight = voice.sight();
        if sight != shown {
            room.show(&sight);
            shown = sight;
        }
    }
}
fn perform(act: Act, room: &mut impl Room, capture: &mut u64, open: bool) {
    match act {
        Act::Microphone(on) => {
            // Audio that is still on its way belongs to the capture before.
            *capture += u64::from(on);
            room.microphone(*capture, on, open);
        }
        act => room.act(act),
    }
}

/// The installed application that unfinished `words` ask to open, such as "open Mail and write".
/// A sentence that says not to is left alone, and so is one that could still name another app.
pub fn named_app<'a>(words: &str, apps: &'a [String]) -> Option<&'a str> {
    let spoken = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words = words.filter(|word| !word.is_empty());
        words.map(crate::fold::fold).collect()
    };
    let words = spoken(words);
    let negative = [
        "don", "not", "never", "without", "dont", "instead", "wait", "if", "when",
    ];
    if words.iter().any(|word| negative.contains(&&**word)) {
        return None;
    }
    let mut rest = &words[..];
    for polite in [
        "please", "can", "could", "you", "now", "then", "and", "just",
    ] {
        if rest.first().is_some_and(|word| word == polite) {
            rest = &rest[1..];
        }
    }
    let verbs: [&[&str]; 6] = [
        &["open", "up"],
        &["open"],
        &["launch"],
        &["start"],
        &["switch", "to"],
        &["go", "to"],
    ];
    let verb = verbs.iter().find(|verb| {
        let start = rest.get(..verb.len());
        start.is_some_and(|start| start.iter().zip(**verb).all(|(a, b)| a == b))
    })?;
    rest = &rest[verb.len()..];
    if rest
        .first()
        .is_some_and(|word| word == "the" || word == "my")
    {
        rest = &rest[1..];
    }
    let mut best: Option<(&str, usize)> = None;
    for app in apps {
        let name = spoken(app);
        let length = name.len();
        // Another word has to follow, or "Mail" could still become "Mailchimp" or "Mail Merge".
        if length > 0
            && rest.len() > length
            && rest[..length] == name[..]
            && best.is_none_or(|(_, longest)| length > longest)
        {
            best = Some((app, length));
        }
    }
    best.map(|(app, _)| app)
}
/// The names of the installed applications.
fn installed_apps() -> Vec<String> {
    let home = std::env::home_dir().map(|home| home.join("Applications"));
    let folders = [
        "/Applications",
        "/Applications/Utilities",
        "/System/Applications",
        "/System/Applications/Utilities",
    ];
    let folders = folders.into_iter().map(Into::into).chain(home);
    let files = folders.filter_map(|folder| std::fs::read_dir(folder).ok());
    files
        .flatten()
        .flatten()
        .filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            name.strip_suffix(".app").map(str::to_string)
        })
        .collect()
}

/// Recognizes what can start with one of the wake words `words`. `recognize` takes words to
/// expect. A small model writes a name it does not expect as another word, and with the name as
/// a hint it sometimes writes the name by itself. So the hint is used only when the first
/// result already sounds close.
fn hear_wake(
    words: &[String],
    sensitivity: Sensitivity,
    recognize: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let phrases: Vec<_> = words.iter().filter_map(|w| Phrase::new(w)).collect();
    let woken = |text: &str| phrase::woken(text, &phrases, sensitivity).is_some();
    let heard = recognize("")?;
    if woken(&heard) || !phrase::near(&heard, &phrases) {
        return Ok(heard);
    }
    let again = recognize(&words.join(", "))?;
    Ok(if woken(&again) { again } else { heard })
}

/// Work for the thread that recognizes speech.
enum Work {
    Job(Job),
    /// A request begins, which detects its language again.
    Begin,
}
fn recognize(app: &AppHandle, work: &Receiver<Work>, notes: &Sender<Note>) {
    let state = app.state::<AppState>();
    let mut request: Option<Recognizer> = None;
    let mut next = None;
    loop {
        let Some(job) = next.take().or_else(|| work.recv().ok()) else {
            return;
        };
        let mut job = match job {
            Work::Begin => {
                // A failure shows with the first words.
                request = app::request_recognizer(&state).ok();
                continue;
            }
            Work::Job(job) => job,
        };
        // Only the latest one is still of use.
        while let Ok(later) = work.try_recv() {
            match later {
                Work::Job(later) => job = later,
                begin => {
                    next = Some(begin);
                    break;
                }
            }
        }
        let text = audio::wav(&job.audio).and_then(|wav| {
            if job.wake {
                let (words, sensitivity) = {
                    let inner = state.inner.locked();
                    let computer = &inner.settings.computer_use;
                    (computer.wake_words.clone(), computer.sensitivity)
                };
                return hear_wake(&words, sensitivity, |hint| {
                    app::wake_recognizer(&state, hint)?(wav.clone(), true)
                });
            }
            if request.is_none() {
                request = Some(app::request_recognizer(&state)?);
            }
            request.as_ref().ok_or("Recognition failed")?(wav, false)
        });
        if let Err(error) = &text {
            log::error("computer use", error);
            request = None;
        }
        let _ = notes.send(Note::Recognized(job.number, text));
    }
}

/// Takes Escape until the result is dropped. Registering waits for the main thread, so another
/// thread does it.
pub fn hold_escape(app: &AppHandle) -> Sender<()> {
    let (hold, wait) = channel();
    let app = app.clone();
    std::thread::spawn(move || {
        let computer = app.state::<Computer>();
        let _taken = Escape::take(&computer.escape, NativeRegistry::find(&app));
        let _ = wait.recv();
    });
    hold
}

/// The room of the running app.
struct Conch {
    app: AppHandle,
    notes: Sender<Note>,
    work: Sender<Work>,
    stop: Option<Sender<bool>>,
    open: bool,
    /// Whether a request is being spoken, for which Escape is taken.
    escape: Option<Sender<()>>,
    apps: Vec<String>,
    /// Whether this request already opened an app or tried to.
    opened: bool,
}
impl Conch {
    fn early(&self) -> bool {
        let state = self.app.state::<AppState>();
        state.inner.locked().settings.computer_use.early
    }
}
impl Room for Conch {
    fn situation(&self) -> Situation {
        let computer = self.app.state::<Computer>();
        let (working, asking) = {
            let board = computer.board.locked();
            (
                board.state == super::Progress::Working,
                board.question.is_some(),
            )
        };
        let state = self.app.state::<AppState>();
        let dictating = state.inner.locked().session.phase != Phase::Idle;
        Situation {
            busy: working || computer.talking.load(SeqCst),
            asking,
            dictating,
        }
    }
    fn microphone(&mut self, capture: u64, on: bool, open: bool) {
        if !on {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(true);
            }
            return;
        }
        let (stop, stopped) = channel();
        (self.stop, self.open) = (Some(stop), open);
        let (app, notes) = (self.app.clone(), self.notes.clone());
        if !open {
            let _ = self.work.send(Work::Begin);
        }
        std::thread::spawn(move || {
            let error = hear(&app, capture, &notes, stopped, open).err();
            if let Some(error) = &error {
                log::error("computer use", error);
            }
            let _ = notes.send(Note::Closed(capture, error));
        });
    }
    fn act(&mut self, act: Act) {
        let computer = self.app.state::<Computer>();
        match act {
            Act::Microphone(_) => {}
            Act::Recognize(job) => {
                let _ = self.work.send(Work::Job(job));
            }
            Act::Speaking(true) => {
                computer.control.speaking(true);
                computer.hush();
                self.opened = false;
                self.escape = Some(hold_escape(&self.app));
                let working = computer.board.locked().state == super::Progress::Working;
                if self.early() && !working {
                    let _ = computer.order(Order::Warm { app: None });
                }
                if self.open {
                    let _ = self.work.send(Work::Begin);
                }
            }
            Act::Speaking(false) => {
                computer.control.speaking(false);
                self.escape = None;
            }
            Act::Submit(request) => match computer.submit(&request) {
                Ok(board) => {
                    super::show(&self.app, &board);
                    widget::reveal(&self.app);
                }
                Err(error) => log::error("computer use", &error),
            },
            Act::Stop => super::stop(&self.app),
            Act::Refuse => {
                let question = computer.board.locked().question.as_ref().map(|q| q.number);
                if let Some(question) = question {
                    computer.control.answer(question, false);
                }
            }
            Act::Reveal => widget::reveal(&self.app),
            Act::Widget => super::toggle(&self.app),
        }
    }
    fn show(&mut self, sight: &Sight) {
        let computer = self.app.state::<Computer>();
        *computer.sight.locked() = sight.clone();
        let _ = self.app.emit("computer-voice", sight);
        if !self.opened
            && let Some(name) = named_app(&sight.words, &self.apps)
        {
            self.opened = true;
            let working = computer.board.locked().state == super::Progress::Working;
            if self.early() && !working {
                let app = Some(name.to_string());
                let _ = computer.order(Order::Warm { app });
            }
        }
    }
}
/// Sends the audio of the microphone until `stop`.
fn hear(
    app: &AppHandle,
    capture: u64,
    notes: &Sender<Note>,
    stop: Receiver<bool>,
    open: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    if platform::microphone_status() != "granted" {
        platform::request_microphone()?;
        if platform::microphone_status() != "granted" {
            return Err("Allow Conch to use the microphone in System Settings first".into());
        }
    }
    let device = state.inner.locked().settings.microphone.clone();
    let send = |samples: &[f32]| {
        let _ = notes.send(Note::Audio(capture, samples.to_vec()));
    };
    if open {
        return ears::listen(&device, &stop, send);
    }
    let mut sent = 0;
    let captured = audio::capture(
        &state.microphone,
        &device,
        stop,
        || (),
        Arc::new(AtomicU32::new(0)),
        |samples| {
            send(&samples[sent..]);
            sent = samples.len();
        },
    );
    match captured {
        Ok(Some(captured)) => {
            send(&captured.samples[sent.min(captured.samples.len())..]);
            Ok(())
        }
        Ok(None) => Ok(()),
        // A tap of the shortcut is too short for a recording, and that is no failure.
        Err(error) if error == audio::TOO_SHORT => Ok(()),
        Err(error) => Err(error),
    }
}

/// Starts the threads that listen. They end when the sender of the notes is gone.
pub fn start(app: &AppHandle, notes: Sender<Note>, inbox: Receiver<Note>) {
    let (work, jobs) = channel();
    let (handle, results) = (app.clone(), notes.clone());
    std::thread::spawn(move || recognize(&handle, &jobs, &results));
    let mut room = Conch {
        app: app.clone(),
        notes,
        work,
        stop: None,
        open: false,
        escape: None,
        apps: vec![],
        opened: false,
    };
    std::thread::spawn(move || {
        room.apps = installed_apps();
        serve(&inbox, &mut room);
    });
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;

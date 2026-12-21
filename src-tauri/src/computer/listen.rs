//! Listens to the user: connects the decisions of `voice` to the microphone, the recognizer, and
//! the agent.

use super::phrase::{self, Phrase, Sensitivity};
use super::voice::{Act, Job, Options, Sight, State, Text, Verdict, Voice};
use super::wake::{Detector, WakeModel};
use super::{Computer, Early, Order, agent::Said, ears, judge, trace, trace::Tally, widget};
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
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, AtomicU64, Ordering::SeqCst},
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
    /// The assistant was asked to mute a microphone that stays open.
    Mute,
    /// The user stopped everything or began to type.
    Cancel,
    /// The widget was closed.
    Hidden,
    /// Another microphone was chosen.
    Device,
    /// Another app has Escape, so it does not stop what is said.
    Escape,
    /// The settings now, or nothing while computer use is off.
    Configure(Option<Options>),
    /// Audio of the capture with this number, and the end of that capture.
    Audio(u64, Heard),
    Closed(u64, Option<String>),
    Recognized(u64, Result<Text, String>),
    Judged(u64, Option<Verdict>),
    /// Conch asks for an approval, which the microphone can have to open for.
    Asking,
    /// The assistant took these words as meant for someone else.
    Ignored(String),
}
#[derive(Clone, Copy, Default)]
pub struct Situation {
    /// Whether a request runs or Conch speaks.
    pub busy: bool,
    /// The number of the question that waits for the user.
    pub asking: Option<u64>,
    pub dictating: bool,
}
/// A piece of what the microphone heard, at the rate of the recognizer.
#[derive(Debug)]
pub struct Heard {
    pub samples: Vec<f32>,
    /// The time until which the microphone heard it.
    pub until: Instant,
    /// Whether it can lack words of the user, because Conch itself spoke or a part was lost.
    pub partial: bool,
    /// Whether it holds what other apps play, because macOS does not let Conch know what that is.
    pub echoes: bool,
}
/// What listening needs from the rest of Conch.
pub trait Room {
    fn situation(&self) -> Situation;
    /// How often the user called something off.
    fn withdrawals(&self) -> u64;
    /// Nobody spoke until `withdrawals` was the number of them. The next one calls off what is said
    /// from here on.
    fn silent(&mut self, withdrawals: u64);
    /// The number of the verdict that is still of use.
    fn judging(&mut self, number: Option<u64>);
    /// Starts or stops the microphone. `open` is for one that stays on, which hears while Conch
    /// speaks.
    fn microphone(&mut self, capture: u64, on: bool, open: bool);
    /// Does everything else that listening asks for.
    fn act(&mut self, act: Act);
    fn show(&mut self, sight: &Sight);
    /// Tells how loud the microphone is, from 0 to 1.
    fn level(&mut self, level: f32);
}

/// How often the user called something off, with the times when that changed.
#[derive(Default)]
struct Withdrawals(VecDeque<(Instant, u64)>);
impl Withdrawals {
    const KEPT: usize = 16;
    fn note(&mut self, count: u64, now: Instant) {
        if self.0.back().is_none_or(|(_, last)| *last != count) {
            if self.0.len() == Self::KEPT {
                self.0.pop_front();
            }
            self.0.push_back((now, count));
        }
    }
    /// The number at `time`, or the oldest one that is known.
    fn at(&self, time: Instant) -> u64 {
        let before = self.0.iter().rev().find(|(since, _)| *since <= time);
        before.or(self.0.front()).map_or(0, |(_, count)| *count)
    }
}

/// How much audio each level is of: 50 ms.
const LEVEL: usize = crate::audio::RATE as usize / 20;

/// Listens until no more notes can come.
pub fn serve(notes: &Receiver<Note>, room: &mut impl Room) {
    let mut voice = Voice::default();
    let mut shown = Sight::default();
    let (mut capture, mut open, mut dictated) = (0, false, false);
    let mut on = false;
    let mut echoes = false;
    let mut recent = vec![];
    // What the microphone heard after this is still on its way. None while it is off.
    let mut heard = None::<Instant>;
    // The same, but kept after it was turned off, because the words can still be recognized then.
    let mut latest = None::<Instant>;
    let mut withdrawals = Withdrawals::default();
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
        let time = Instant::now();
        withdrawals.note(room.withdrawals(), time);
        let silent = !voice.underway();
        if silent {
            room.silent(withdrawals.at(heard.unwrap_or(time)));
        }
        let now = room.situation();
        let late = heard.map_or(0.0, |heard| heard.elapsed().as_secs_f64());
        let late = (late * crate::audio::RATE as f64) as usize;
        let mut acts = voice.situation(now.busy, now.asking, late);
        // Dictation comes first: Conch listens to nothing else meanwhile.
        if now.dictating && !dictated {
            acts.extend(voice.cancel());
        }
        if dictated && !now.dictating {
            voice.skip();
        }
        dictated = now.dictating;
        acts.extend(match note {
            None => vec![],
            Some(Note::Key(_) | Note::Button) if !on => vec![],
            Some(Note::Key(true)) if now.dictating => vec![Act::Reveal],
            Some(Note::Key(down)) => voice.key(down, Instant::now()),
            Some(Note::Button) if now.dictating && !voice.live() => vec![],
            Some(Note::Button) => voice.button(),
            Some(Note::Mute) => voice.mute(),
            Some(Note::Cancel) => voice.cancel(),
            Some(Note::Hidden) => voice.hidden(),
            Some(Note::Ignored(words)) => {
                voice.ignored(&words);
                vec![]
            }
            Some(Note::Device) => voice.reopen(),
            Some(Note::Escape) => {
                voice.note("Another app uses Esc as a shortcut. Use Stop here instead.");
                vec![]
            }
            Some(Note::Configure(Some(options))) => {
                (on, open) = (true, options.keep_open || options.wake);
                voice.configure(options)
            }
            Some(Note::Configure(None)) => {
                on = false;
                voice.quit()
            }
            Some(Note::Audio(number, piece)) if number == capture && now.dictating => {
                (heard, echoes) = (Some(piece.until), piece.echoes);
                vec![]
            }
            Some(Note::Audio(number, piece)) if number == capture => {
                (heard, echoes) = (Some(piece.until), piece.echoes);
                let acts = voice.feed(&piece.samples, piece.partial);
                if shown.on {
                    recent.extend(piece.samples);
                    if recent.len() >= LEVEL {
                        room.level(voice.level(&recent));
                        recent.clear();
                    }
                }
                acts
            }
            Some(Note::Closed(number, error)) if number == capture => {
                heard = None;
                voice.closed(error)
            }
            Some(Note::Recognized(number, text)) => voice.recognized(number, text),
            Some(Note::Judged(number, verdict)) => voice.judged(number, verdict),
            Some(Note::Audio(..) | Note::Closed(..) | Note::Asking) => vec![],
        });
        if silent && voice.underway() {
            // It takes a while until speech is told from noise, so it began earlier. What the
            // shortcut begins has no speech yet and begins now.
            let began = match (heard, voice.since()) {
                (Some(heard), Some(ago)) => {
                    let ago = ago as f64 / crate::audio::RATE as f64;
                    heard.checked_sub(Duration::from_secs_f64(ago))
                }
                _ => None,
            };
            room.silent(withdrawals.at(began.unwrap_or(time)));
        }
        latest = heard.or(latest);
        for act in acts {
            if let Act::Submit { .. } = act {
                // The sound itself comes late too.
                let late = latest.map_or(Duration::ZERO, |latest| latest.elapsed());
                let waited = (voice.waited() + late).as_millis();
                let message = format!("The request went off {waited} ms after its last word");
                log::info("computer use", &message);
            }
            if let Act::Microphone(on) = act {
                (heard, echoes) = (on.then(Instant::now), false);
            }
            perform(act, room, &mut capture, open || voice.answering());
        }
        room.judging(voice.judging());
        let mut sight = voice.sight();
        sight.echoes = echoes && sight.on;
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

/// The words that two readings of unfinished speech agree on. The last word of a reading can be
/// cut off, so it counts only when the next reading has it too.
pub fn settled<'a>(before: &str, now: &'a str) -> &'a str {
    let bare = |word: &str| -> String {
        let letters = word.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let same = before.split_whitespace().zip(now.split_whitespace());
    let same = same.take_while(|(before, now)| bare(before) == bare(now));
    let Some((_, last)) = same.last() else {
        return "";
    };
    let end = last.as_ptr() as usize - now.as_ptr() as usize + last.len();
    &now[..end]
}
/// Whether `words` say enough more than `sent` to tell the assistant.
fn worth(words: &str, sent: &str) -> bool {
    let count = |text: &str| text.split_whitespace().count();
    count(words) >= 3 && count(words) >= count(sent) + 2
}

/// Whether the request that is spoken was read again between two sights of it. The widget changes
/// for other reasons too, and those must not count as a second reading of the same words.
fn read_again(before: &Sight, now: &Sight) -> bool {
    let read = |sight: &Sight| (sight.state, sight.words.clone(), sight.early.clone());
    now.state == State::Listening && read(before) != read(now)
}

/// What Conch begins for unfinished words.
#[derive(Debug, PartialEq)]
pub struct Start<'a> {
    /// What the assistant gets now, when it works while the user speaks.
    pub words: Option<String>,
    /// The app to open now.
    pub app: Option<&'a str>,
}
/// What to begin for `words`. `read` is the reading before them, `sent` what the assistant has
/// already, and `opened` whether this request opened an app.
pub fn beginning<'a>(
    early: Early,
    read: &str,
    words: &str,
    sent: &str,
    apps: &'a [String],
    opened: bool,
) -> Start<'a> {
    let mut start = Start {
        words: None,
        app: None,
    };
    if early == Early::Nothing || words.is_empty() {
        return start;
    }
    if early == Early::Act {
        let certain = settled(read, words);
        start.words = worth(certain, sent).then(|| certain.to_string());
    }
    // Conch opens it itself, which is faster than the assistant.
    if !opened {
        start.app = named_app(words, apps);
    }
    start
}

/// The installed application that unfinished `words` ask to open, such as "open Mail and write".
/// A sentence that says not to is left alone, and so is one that could still name another app.
pub fn named_app<'a>(words: &str, apps: &'a [String]) -> Option<&'a str> {
    let spoken = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words = words.filter(|word| !word.is_empty());
        let mut joined: Vec<String> = vec![];
        for word in words.map(crate::fold::fold) {
            // A recognizer writes "T3" also as "T-3".
            let letter =
                |word: &String| word.chars().count() == 1 && word.chars().all(char::is_alphabetic);
            match joined.last_mut() {
                Some(last) if letter(last) && word.chars().all(|c| c.is_ascii_digit()) => {
                    last.push_str(&word)
                }
                _ => joined.push(word),
            }
        }
        joined
    };
    let words = spoken(words);
    let negative = [
        "don", "not", "never", "without", "dont", "instead", "wait", "if", "when",
    ];
    if words.iter().any(|word| negative.contains(&&**word)) {
        return None;
    }
    // Words that can begin a sentence before what it asks, as in "okay, so let's go to".
    let opening = [
        "please", "can", "could", "would", "you", "now", "then", "and", "just", "ok", "okay", "so",
        "um", "uh", "alright", "let", "s", "lets", "i", "want", "to", "first", "hey",
    ];
    let mut rest = &words[..];
    while rest
        .first()
        .is_some_and(|word| opening.contains(&word.as_str()))
    {
        rest = &rest[1..];
    }
    let verbs: [&[&str]; 17] = [
        &["open", "up"],
        &["open"],
        &["launch"],
        &["start"],
        &["switch", "to"],
        &["switch", "back", "to"],
        &["switch", "over", "to"],
        &["go", "to"],
        &["go", "back", "to"],
        &["go", "over", "to"],
        &["going", "back", "to"],
        &["back", "to"],
        &["head", "to"],
        &["head", "over", "to"],
        &["head", "back", "to"],
        &["bring", "up"],
        &["take", "me", "to"],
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
    if best.is_some() {
        return best.map(|(app, _)| app);
    }
    // The first words of one name, after which the sentence goes on: "go to T3 and write".
    let joiners = ["and", "then", "to", "so", "please", "now"];
    // One word counts only with a digit in it, because a word of every day can begin a name too:
    // "go to my activity and" is no request for Activity Monitor. A name with a digit is no such
    // word, so any word can follow it: "go to T3, type hello".
    let said = |name: &[String]| rest.iter().zip(name).take_while(|(a, b)| a == b).count();
    // Another name that begins the same way can be the one meant: "go to T3 Studio".
    let alike = apps.iter().filter(|app| said(&spoken(app)) > 0).count();
    if alike > 1 {
        return None;
    }
    let mut begun = apps.iter().filter(|app| {
        let name = spoken(app);
        let said = said(&name);
        let digit = name[..said]
            .iter()
            .any(|word| word.chars().any(|c| c.is_ascii_digit()));
        said > 0
            && said < name.len()
            && (said > 1 || digit)
            && rest
                .get(said)
                .is_some_and(|next| digit || joiners.contains(&next.as_str()))
    });
    match (begun.next(), begun.next()) {
        (Some(app), None) => Some(app),
        _ => None,
    }
}
/// The names of the installed applications.
pub fn installed_apps() -> Vec<String> {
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

/// Where one of the wake words `models` ends in `audio`.
fn detect(
    detector: &mut Option<Detector>,
    data: &Path,
    audio: &[f32],
    models: &[WakeModel],
    sensitivity: Sensitivity,
) -> Option<usize> {
    if models.is_empty() {
        *detector = None;
        return None;
    }
    if detector.is_none() {
        match Detector::load(data) {
            Ok(loaded) => *detector = Some(loaded),
            Err(error) => log::error("computer use", &error),
        }
    }
    detector.as_mut()?.find(audio, models, sensitivity.score())
}

/// Work for the thread that recognizes speech.
enum Work {
    /// With the turn of the tally that it counts for.
    Job(Job, u64),
    /// A request begins, which detects its language again.
    Begin,
}
fn recognize(app: &AppHandle, work: &Receiver<Work>, notes: &Sender<Note>, tally: &Mutex<Tally>) {
    let state = app.state::<AppState>();
    let mut detector: Option<Detector> = None;
    let mut request: Option<Recognizer> = None;
    let mut next = None;
    loop {
        let Some(job) = next.take().or_else(|| work.recv().ok()) else {
            return;
        };
        let (mut job, mut turn) = match job {
            Work::Begin => {
                // A failure shows with the first words.
                request = app::request_recognizer(&state).ok();
                continue;
            }
            Work::Job(job, turn) => (job, turn),
        };
        // Only the latest one is still of use.
        while let Ok(later) = work.try_recv() {
            match later {
                Work::Job(later, its) => (job, turn) = (later, its),
                begin => {
                    next = Some(begin);
                    break;
                }
            }
        }
        let start = Instant::now();
        let text = audio::wav(&job.audio).and_then(|wav| {
            if job.wake {
                let chosen = state.inner.locked().settings.computer_use.clone();
                let (words, models) = chosen.wake_sources();
                let woken = detect(
                    &mut detector,
                    &state.data,
                    &job.audio,
                    models,
                    chosen.sensitivity,
                );
                if woken.is_some() || !job.words {
                    let words = String::new();
                    return Ok(Text { words, woken });
                }
                let heard = hear_wake(words, chosen.sensitivity, |hint| {
                    app::wake_recognizer(&state, hint)?(wav.clone(), true)
                });
                return heard.map(Text::from);
            }
            if request.is_none() {
                request = Some(app::request_recognizer(&state)?);
            }
            let recognize = request.as_ref().ok_or("Recognition failed")?;
            recognize(wav, false).map(Text::from)
        });
        if let Err(error) = &text {
            log::error("computer use", error);
            request = None;
        }
        if !job.wake {
            tally.locked().read(turn, start.elapsed().as_millis());
        } else if text.as_ref().is_ok_and(|text| {
            let chosen = state.inner.locked().settings.computer_use.clone();
            let phrases = chosen.options().phrases;
            text.woken.is_some()
                || phrase::woken(&text.words, &phrases, chosen.sensitivity).is_some()
        }) {
            log::info("listening", "Heard a wake word");
        }
        let _ = notes.send(Note::Recognized(job.number, text));
    }
}

/// Takes Escape until the result is dropped, and says in the widget when another app has it.
/// Registering waits for the main thread, so another thread does it.
pub fn hold_escape(app: &AppHandle) -> Sender<()> {
    let (hold, wait) = channel();
    let app = app.clone();
    std::thread::spawn(move || {
        let computer = app.state::<Computer>();
        let taken = Escape::take(&computer.escape, NativeRegistry::find(&app));
        if taken.is_none() {
            log::warn("computer use", "Another app uses Esc as a shortcut");
            computer.note(Note::Escape);
        }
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
    /// Whether a request is being spoken, for which Escape is taken.
    escape: Option<Sender<()>>,
    apps: Vec<String>,
    /// Whether this request already opened an app or tried to.
    opened: bool,
    /// The withdrawals right before the user began to speak, so a later one calls the request off.
    withdrawals: u64,
    /// Whether a recognizer waits for the first words, and whether any words of this request were
    /// recognized. Each request gets one that follows the settings and detects the language again.
    ready: bool,
    heard: bool,
    /// The number of the verdict that is still of use, or 0.
    judging: Arc<AtomicU64>,
    /// What it takes to understand what is said now, for the log.
    tally: Arc<Mutex<Tally>>,
    /// The last reading of the unfinished request, and what the assistant has of it.
    read: String,
    sent: String,
}
impl Conch {
    fn early(&self) -> Early {
        let state = self.app.state::<AppState>();
        state.inner.locked().settings.computer_use.early()
    }
    fn working(&self) -> bool {
        let computer = self.app.state::<Computer>();
        computer.board.locked().state == super::Progress::Working
    }
    fn warm(&self, app: Option<String>, front: bool) {
        let order = Order::Warm {
            app,
            front,
            withdrawals: self.withdrawals,
        };
        let _ = self.app.state::<Computer>().order(order);
    }
    /// Sends words that the user has spoken. They count only while nothing has called them off.
    fn submit(&self, words: &str, said: Said) {
        let computer = self.app.state::<Computer>();
        match computer.place(words, said, Some(self.withdrawals)) {
            Ok(board) => {
                super::show(&self.app, &board);
                widget::reveal(&self.app);
            }
            Err(error) if said != Said::Unfinished => log::info("computer use", &error),
            Err(_) => {}
        }
    }
    /// Does what is possible before the request is finished. `words` are those so far that are
    /// surely meant for Conch.
    fn begin(&mut self, words: &str) {
        let start = beginning(
            self.early(),
            &self.read,
            words,
            &self.sent,
            &self.apps,
            self.opened,
        );
        self.read = words.into();
        // The app opens first, so the assistant sees it.
        if let Some(name) = start.app {
            self.opened = true;
            if !self.working() {
                log::info("computer use", "Began early: an app that the words name");
                // When the assistant already works, the app comes to the front as it would.
                self.warm(Some(name.into()), self.early() == Early::Act);
            }
        }
        if let Some(words) = start.words
            && !self.working()
        {
            let count = words.split_whitespace().count();
            let message = format!("Began early: the first {count} words went to the assistant");
            log::info("computer use", &message);
            self.submit(&words, Said::Unfinished);
            self.sent = words;
        }
    }
}
impl Room for Conch {
    fn withdrawals(&self) -> u64 {
        self.app.state::<Computer>().control.withdrawals()
    }
    fn silent(&mut self, withdrawals: u64) {
        self.withdrawals = withdrawals;
        self.heard = false;
    }
    fn judging(&mut self, number: Option<u64>) {
        self.judging.store(number.unwrap_or_default(), SeqCst);
    }
    fn situation(&self) -> Situation {
        let computer = self.app.state::<Computer>();
        let (working, asking) = {
            let board = computer.board.locked();
            (
                board.state == super::Progress::Working,
                board.question.as_ref().map(|question| question.number),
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
        self.stop = Some(stop);
        let (app, notes) = (self.app.clone(), self.notes.clone());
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
                if job.first {
                    if !std::mem::take(&mut self.ready) {
                        let _ = self.work.send(Work::Begin);
                    }
                    self.heard = true;
                }
                let turn = self.tally.locked().begin(job.first);
                let _ = self.work.send(Work::Job(job, turn));
            }
            Act::Speaking(true) => {
                computer.control.speaking(true);
                computer.hush();
                self.opened = false;
                (self.read, self.sent) = (String::new(), String::new());
                self.escape = Some(hold_escape(&self.app));
                if self.early() != Early::Nothing && !self.working() {
                    self.warm(None, false);
                }
                if !self.heard && !std::mem::replace(&mut self.ready, true) {
                    let _ = self.work.send(Work::Begin);
                }
            }
            Act::Speaking(false) => {
                if let Some(board) = computer.drop_unfinished() {
                    super::show(&self.app, &board);
                }
                computer.control.speaking(false);
                self.escape = None;
                // One that nobody used can be old by the next request.
                (self.ready, self.heard) = (false, false);
            }
            Act::Judge(number, words) => {
                let before = computer.last.locked().clone();
                let (notes, control) = (self.notes.clone(), computer.control.clone());
                let (judging, withdrawals) = (self.judging.clone(), self.withdrawals);
                let tally = self.tally.clone();
                let turn = tally.locked().turn();
                judging.store(number, SeqCst);
                std::thread::spawn(move || {
                    // Finding the key can take seconds. Words that were called off stay here.
                    let wanted =
                        || judging.load(SeqCst) == number && control.withdrawals() == withdrawals;
                    let start = Instant::now();
                    let verdict = judge::ask(&words, &before, &wanted);
                    let told = verdict.map(|it| (it.meant, it.finished));
                    if wanted() {
                        let took = start.elapsed().as_millis();
                        tally.locked().judged(turn, took, told);
                    }
                    let _ = notes.send(Note::Judged(number, verdict));
                });
            }
            Act::Submit { words, overheard } => {
                let count = words.split_whitespace().count();
                let how = if overheard {
                    ", without a wake word"
                } else {
                    ""
                };
                let took = self.tally.locked().take();
                let message = format!("Heard {count} words{how}");
                log::record(log::Level::Info, "computer use", &message, Some(&took));
                let said = if overheard {
                    Said::Overheard
                } else {
                    Said::Whole
                };
                self.submit(&words, said);
            }
            Act::Stop => super::stop(&self.app),
            Act::Missed => log::info("computer use", "Heard no clear answer to a question"),
            Act::Answer(question, yes) => {
                // A yes that the user called off is none.
                log::info("computer use", "Heard an answer to a question");
                if !yes || computer.control.withdrawals() == self.withdrawals {
                    computer.control.answer(question, yes);
                }
            }
            Act::Reveal => widget::reveal(&self.app),
            Act::Hide => super::hide(&self.app),
        }
    }
    fn show(&mut self, sight: &Sight) {
        let computer = self.app.state::<Computer>();
        let before = std::mem::replace(&mut *computer.sight.locked(), sight.clone());
        let _ = self.app.emit("computer-voice", sight);
        if before.state != sight.state {
            let message = format!("{:?}, after {:?}", sight.state, before.state);
            // What was heard and not sent took time too.
            let took = (before.hearing() && !sight.hearing()).then(|| self.tally.locked().take());
            let took = took.filter(|took| took != trace::NOTHING);
            log::record(log::Level::Info, "listening", &message, took.as_deref());
        }
        let (works, unread) = {
            let board = computer.board.locked();
            (board.needs(), board.unread())
        };
        super::stir(&self.app, works, sight.hearing(), unread);
        if read_again(&before, sight) {
            self.begin(&sight.early);
        }
    }
    fn level(&mut self, level: f32) {
        let _ = self.app.emit_to(widget::LABEL, "computer-level", level);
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
    let send = |piece: Heard| {
        let _ = notes.send(Note::Audio(capture, piece));
    };
    let plain = |samples: &[f32]| {
        send(Heard {
            samples: samples.to_vec(),
            until: Instant::now(),
            partial: false,
            echoes: false,
        });
    };
    if open {
        let computer = app.state::<Computer>();
        // Speech that begins and ends between two looks counts too.
        let looked = Cell::new(Instant::now());
        let speaking = || computer.talked(looked.replace(Instant::now()));
        return ears::listen(&device, &stop, speaking, send);
    }
    let mut sent = 0;
    let captured = audio::capture(
        &state.microphone,
        &device,
        stop,
        || (),
        Arc::new(AtomicU32::new(0)),
        |samples| {
            plain(&samples[sent..]);
            sent = samples.len();
        },
    );
    match captured {
        Ok(Some(captured)) => {
            plain(&captured.samples[sent.min(captured.samples.len())..]);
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
    let tally = Arc::new(Mutex::new(Tally::default()));
    let counted = tally.clone();
    std::thread::spawn(move || recognize(&handle, &jobs, &results, &counted));
    let mut room = Conch {
        app: app.clone(),
        notes,
        work,
        stop: None,
        escape: None,
        apps: vec![],
        opened: false,
        withdrawals: 0,
        ready: false,
        heard: false,
        judging: Arc::default(),
        tally,
        read: String::new(),
        sent: String::new(),
    };
    std::thread::spawn(move || {
        room.apps = installed_apps();
        serve(&inbox, &mut room);
    });
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;

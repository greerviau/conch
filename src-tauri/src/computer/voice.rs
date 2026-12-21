//! Listening: decides from keys, audio, and recognized text when the user speaks to Conch, and
//! what they asked for. It has no clock, microphone, or recognizer of its own.

use super::phrase::{self, Phrase, Sensitivity, Word};
use crate::chunk::{Chunker, FRAME, RATE, frame_energy, settle_threshold};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant};

/// A shorter press starts a request that ends with silence. A longer one ends it on release.
pub const TAP: Duration = Duration::from_millis(250);
const fn samples(milliseconds: usize) -> usize {
    RATE * milliseconds / 1000
}
/// Silence that ends a request, and one that the judge calls unfinished.
const END: usize = samples(900);
const LONG_END: usize = samples(2500);
/// Silence that ends a stretch of speech while Conch waits for a wake word, and a word that
/// is for Conch itself.
const BREAK: usize = samples(350);
/// Silence that ends an answer that can have two parts, as in "yes, send it".
const ANSWER: usize = samples(700);
/// Silence after which the words so far are recognized at once.
const PAUSE: usize = samples(300);
/// The least new speech between two recognitions of an unfinished request.
const REFRESH: usize = samples(600);
/// How much of a stretch of speech is checked for a wake word, in turn.
const CHECKS: [usize; 3] = [samples(1300), samples(2400), samples(3600)];
/// The audio kept from before a stretch of speech was noticed.
const LEAD: usize = 12 * FRAME;
/// The audio that still belongs to a request after the user ended it by hand.
const TAIL: usize = samples(160);
/// How much audio Conch keeps while nobody speaks to it.
const AIR: usize = samples(8000);
/// How far a recognizer can fall behind before Conch gives up on what it was asked.
const BEHIND: usize = samples(30_000);
/// The longest request.
const LONGEST: usize = samples(180_000);
/// How long Conch waits for a request after the shortcut or the wake word.
const PATIENCE: usize = samples(8000);
/// A wake word model answers at about the end of the wake word. What follows this is the request.
const WOKEN: usize = samples(100);
/// The longest rest of a sentence that is dropped after its beginning was called off. A sound that
/// goes on, such as music, would otherwise keep Conch from listening.
const REST: usize = samples(5000);
/// Frames of speech that count as speech and not as a click.
const SPEECH: usize = 5;

/// From which probability on words are meant for Conch, and a request is finished. Below
/// `UNFINISHED` it is not.
const MEANT: f32 = 0.6;
/// From which probability on the assistant need not decide again whether words are meant for it.
const CERTAIN: f32 = 0.8;
const FINISHED: f32 = 0.5;
const UNFINISHED: f32 = 0.1;
const UNHEARD: &str = "Conch heard no words. Try again.";
/// Why a spoken yes did not count.
const CLICK: &str = "Conch takes a yes only as a click. Click Allow once.";
/// How long the widget shows words that the assistant took as meant for someone else, and the
/// most characters of them.
const FADE: usize = samples(7000);
const SHOWN: usize = 80;
/// The least time between a question and the start of its answer. Nobody reads one sooner.
const READ: u64 = samples(200) as u64;
/// How many changes of the open question Conch remembers.
const CHANGES: usize = 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// What counts as a yes to a question.
    pub approval: Approval,
    /// Whether the microphone stays on for more requests until the widget closes.
    pub keep_open: bool,
    /// Whether a wake word starts a request.
    pub wake: bool,
    pub phrases: Vec<Phrase>,
    /// What wake word models listen for. The request leaves these words out too.
    pub named: Vec<Phrase>,
    pub sensitivity: Sensitivity,
    /// The wake word that the widget names.
    pub name: String,
    /// Whether someone judges what is meant for Conch and when a request is finished.
    pub judge: bool,
}
/// What the user has to do to allow an action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    /// Only a click counts, because anyone in the room can say yes, and a recording can too.
    #[default]
    Click,
    /// A click, or a yes with what to do, such as "yes, send it".
    Phrase,
    /// A click, or a yes.
    Yes,
}
/// How likely it is that words are meant for Conch, and that they are a whole request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Verdict {
    pub meant: f32,
    pub finished: f32,
}
/// What to do next.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Microphone(bool),
    Recognize(Job),
    /// Asks for a verdict on the words so far.
    Judge(u64, String),
    /// Whether the user is speaking a request, so a running one waits.
    Speaking(bool),
    Submit {
        words: String,
        /// Whether a microphone that stays open heard it without a wake word, so it can be meant for someone else.
        overheard: bool,
    },
    /// Ends the request that runs.
    Stop,
    /// Says yes or no to the question with this number.
    Answer(u64, bool),
    /// What was said sounds like an answer and is no clear one.
    Missed,
    /// Shows the widget.
    Reveal,
    Hide,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub number: u64,
    /// Whether it looks only for a wake word.
    pub wake: bool,
    /// Whether the words count too. A wake word model needs none.
    pub words: bool,
    /// Whether it is the first one of a request or of what can become one.
    pub first: bool,
    pub audio: Vec<f32>,
}
/// What a recognizer heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub words: String,
    /// Where a wake word model found its wake word to end, in samples.
    pub woken: Option<usize>,
}
impl From<String> for Text {
    fn from(words: String) -> Self {
        Self { words, woken: None }
    }
}
/// What the widget shows of the listening.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sight {
    pub state: State,
    /// Whether the microphone stays open, also while it is muted.
    pub open: bool,
    /// Whether the microphone is on for what the user says, and not only for a wake word or the
    /// end of a mute.
    pub on: bool,
    /// The request so far.
    pub words: String,
    /// The part of `words` that is surely meant for Conch, so it can act before the rest.
    #[serde(skip)]
    pub early: String,
    /// Why what was said had no effect.
    pub notice: String,
    /// The wake word to say, when one works.
    pub wake: String,
    /// What to say to allow the action that Conch asks about, when that works.
    pub yes: String,
    /// Whether the microphone also hears what other apps play, because macOS does not let Conch
    /// know what that is.
    pub echoes: bool,
}
impl Sight {
    /// Whether a request is being spoken.
    pub fn hearing(&self) -> bool {
        matches!(self.state, State::Listening | State::Finishing)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Off,
    /// The microphone is on and Conch waits for a wake word.
    Waiting,
    /// The microphone stays open, and nobody speaks.
    Live,
    Listening,
    /// The user has finished, and the last words are being recognized.
    Finishing,
    /// Nothing that is said reaches the assistant until the user ends this.
    Muted,
}

/// Why the user is heard.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    /// The shortcut or the button.
    Hand,
    Wake,
    /// A microphone that stays open, which needs neither.
    Live,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Open,
    /// The user ended it, and its last audio is still to come.
    Draining,
    Closed,
}

/// Audio with the level of each of its frames.
#[derive(Default)]
struct Heard {
    /// The time of the first sample: how much audio there was before it.
    since: u64,
    audio: Vec<f32>,
    levels: Vec<f32>,
}
impl Heard {
    fn push(&mut self, samples: &[f32]) {
        self.audio.extend_from_slice(samples);
        let known = self.levels.len() * FRAME;
        self.levels.extend(frame_energy(&self.audio[known..]));
    }
    /// Drops the first `frames`.
    fn forget(&mut self, frames: usize) {
        self.levels.drain(..frames);
        self.audio.drain(..frames * FRAME);
        self.since += (frames * FRAME) as u64;
    }
    /// The audio from `at` on, and its time.
    fn tail(&self, at: usize) -> (u64, &[f32]) {
        (self.since + at as u64, &self.audio[at..])
    }
    /// When the first speech between `from` and `to` began. Louder talk later does not hide it.
    fn began(&self, from: usize, to: usize) -> u64 {
        let levels = &self.levels[..(to / FRAME).min(self.levels.len())];
        let from = (from / FRAME).min(levels.len());
        let begins = |threshold: f32| {
            let mut loud = (from..levels.len()).filter(|i| levels[*i] >= threshold);
            loud.find(|start| {
                let next = levels[*start..].iter().take(2 * SPEECH);
                next.filter(|level| **level >= threshold).count() >= SPEECH
            })
        };
        let first = settle_threshold(&levels[from..levels.len().min(from + WINDOW)]);
        let least = first.into_iter().chain(threshold(levels));
        let least = least.min_by(f32::total_cmp);
        let frame = least.and_then(begins).unwrap_or(from);
        self.since + (frame * FRAME) as u64
    }
    /// The frames of speech between `from` and `to`, in samples, and the samples of silence
    /// before `to`. A silence that cannot be told from speech yet counts as none.
    fn speech(&self, from: usize, to: usize) -> (usize, usize) {
        let levels = &self.levels[..(to / FRAME).min(self.levels.len())];
        let Some(threshold) = threshold(levels) else {
            return (0, 0);
        };
        let after = &levels[(from / FRAME).min(levels.len())..];
        let loud = after.iter().filter(|level| **level >= threshold).count();
        let last = levels.iter().rposition(|level| *level >= threshold);
        let silence = levels.len() - last.map_or(0, |last| last + 1);
        (loud, silence * FRAME)
    }
    /// Where the first silence after `from` has lasted for `long`, with speech before it.
    fn gap(&self, from: usize, long: usize) -> Option<usize> {
        let threshold = threshold(&self.levels)?;
        let (mut loud, mut silent) = (0, 0);
        for (index, level) in self.levels.iter().enumerate().skip(from / FRAME) {
            if *level >= threshold {
                (loud, silent) = (loud + 1, 0);
            } else {
                silent += 1;
            }
            if loud >= SPEECH && silent * FRAME >= long {
                return Some((index + 1) * FRAME);
            }
        }
        None
    }
}
/// What is speech for sure, before the noise of the room is known.
const LOUD: f32 = 0.03;
/// The frames that tell the noise of the room.
const WINDOW: usize = 500;
/// The level that separates speech from silence. Old audio says nothing about the noise now.
fn threshold(levels: &[f32]) -> Option<f32> {
    settle_threshold(&levels[levels.len().saturating_sub(WINDOW)..])
}

/// The end of a sentence whose beginning was called off. Its words alone could mean the opposite.
struct Rest {
    /// The level that separates speech from silence.
    least: f32,
    /// How long it was silent, and how much is dropped at most, in samples.
    silent: usize,
    left: usize,
    /// The frames of speech since then. A few are only a noise.
    loud: usize,
}
impl Rest {
    /// For the rest of what `heard` has.
    fn of(heard: &Heard) -> Self {
        let levels = &heard.levels;
        let least = threshold(levels).unwrap_or(LOUD);
        let last = levels.iter().rposition(|level| *level >= least);
        Self {
            least,
            silent: last.map_or(PAUSE, |last| (levels.len() - last - 1) * FRAME),
            left: REST,
            loud: 0,
        }
    }
    /// How many of the `samples` belong to it. The first `dropped` do not count in any case. It is
    /// over when that is less than all of them.
    fn length(&mut self, samples: &[f32], dropped: usize) -> usize {
        let mut length = 0;
        for frame in samples.chunks(FRAME) {
            // A few loud frames can be the beginning of a sentence.
            let silent = self.silent >= PAUSE && self.loud == 0;
            if length >= dropped && (silent || self.left == 0) {
                return length;
            }
            let level = (frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32).sqrt();
            if level < self.least {
                self.silent += frame.len();
                self.loud = 0;
            } else {
                self.loud += 1;
                if self.silent < PAUSE || self.loud >= SPEECH {
                    self.silent = 0;
                }
            }
            length += frame.len();
            if length > dropped {
                self.left = self.left.saturating_sub(frame.len());
            }
        }
        length
    }
}

/// A recognition of a request that runs.
struct Pending {
    number: u64,
    range: Range<usize>,
    /// Whether the audio can still grow, so its text will be replaced.
    partial: bool,
}
/// A request while it is spoken.
struct Talk {
    by: By,
    stage: Stage,
    heard: Heard,
    /// Where the request ends, once that is known. What is said after it belongs to something
    /// else, however long the recognizer takes.
    gap: Option<usize>,
    /// The audio before this holds no request, only the wake word or a noise.
    idle: usize,
    /// Whether the audio begins after the wake word, so no words of it are in the text.
    cut: bool,
    chunker: Chunker,
    /// Finished parts that wait for recognition.
    parts: VecDeque<Range<usize>>,
    /// Where the part that is still spoken starts.
    open: usize,
    done: Vec<String>,
    /// The text of the open part, and where the audio it covers ends.
    latest: Option<(String, usize)>,
    pending: Option<Pending>,
    /// Whether any recognition was started.
    asked: bool,
    /// The words that are judged now, and the latest ones that were. No verdict means that none
    /// could be had.
    judging: Option<(u64, String)>,
    judged: Option<(String, Option<Verdict>)>,
    /// The silence that ends the request.
    patience: usize,
    /// The words so far, and where the audio ended when they were first recognized. A sound
    /// that goes on for as long as the silence that ends a request, and adds no words, is no
    /// speech, such as music or typing that keeps the room from going quiet.
    steady: Option<(String, usize)>,
    /// Whether the running request was told to wait.
    told: bool,
    /// Whether the widget closes at the end when nothing was said.
    closes: bool,
}
impl Talk {
    fn new(by: By, (since, audio): (u64, &[f32])) -> Self {
        let mut heard = Heard {
            since,
            ..Heard::default()
        };
        heard.push(audio);
        Self {
            by,
            stage: Stage::Open,
            heard,
            gap: None,
            idle: 0,
            cut: false,
            chunker: Chunker::default(),
            parts: VecDeque::new(),
            open: 0,
            done: vec![],
            latest: None,
            pending: None,
            asked: false,
            judging: None,
            judged: None,
            patience: END,
            steady: None,
            told: false,
            closes: false,
        }
    }
    /// Whether sound went on for as long as the silence that ends the request since its words
    /// last grew, so a recognition can tell whether it added any. A short sound, such as a key
    /// press, does not count as speech, and would otherwise bring a recognition only rarely.
    fn steady_due(&self) -> bool {
        let Some((words, since)) = &self.steady else {
            return false;
        };
        let checked = self
            .latest
            .as_ref()
            .is_some_and(|(_, to)| *to >= since + self.patience);
        !words.is_empty() && !checked && self.end() >= since + self.patience && self.fresh().0 > 0
    }
    /// Where the request ends because its words stopped growing, while sound went on.
    fn steady_end(&self) -> Option<usize> {
        let (words, since) = self.steady.as_ref()?;
        let (_, last) = self.latest.as_ref()?;
        let ended = !words.is_empty() && *last > self.idle && *last >= since + self.patience;
        // Speech that came while the recognizer worked can still add words.
        let spoken = self.heard.speech(*last, self.heard.audio.len()).0 * FRAME >= REFRESH;
        (ended && !spoken).then_some(*last)
    }
    /// Where the request ends as far as that is known.
    fn end(&self) -> usize {
        let length = self.heard.audio.len();
        self.gap.map_or(length, |gap| gap.min(length))
    }
    /// When the user began to speak.
    fn began(&self) -> u64 {
        self.heard.began(self.idle, self.end())
    }
    /// The frames of speech that were not recognized yet, and the silence after them.
    fn fresh(&self) -> (usize, usize) {
        let covered = self.latest.as_ref().map_or(self.open, |(_, to)| *to);
        self.heard.speech(covered, self.end())
    }
    /// Whether the text covers everything that was said.
    fn whole(&self) -> bool {
        self.pending.is_none() && self.parts.is_empty() && self.fresh().0 < SPEECH
    }
    /// The verdict on `words`, once there is one.
    fn verdict(&self, words: &str) -> Option<Option<Verdict>> {
        let judged = self.judged.as_ref().filter(|(judged, _)| judged == words);
        judged.map(|(_, verdict)| *verdict)
    }
    /// Whether anything was said that can be a request.
    fn begun(&self) -> bool {
        self.heard.speech(self.idle, self.end()).0 >= SPEECH
    }
    /// The part of `words` that is surely meant for Conch: all of them after the shortcut or a
    /// wake word, and otherwise what the judge was sure about last.
    fn sure<'a>(&self, words: &'a str, woken: bool) -> &'a str {
        if self.by != By::Live || woken {
            return words;
        }
        match &self.judged {
            Some((judged, Some(verdict))) if verdict.meant >= CERTAIN => {
                let part = words.get(..judged.len());
                part.filter(|part| part == judged).unwrap_or_default()
            }
            _ => "",
        }
    }
    fn words(&self) -> String {
        let latest = self.latest.iter().map(|(text, _)| text);
        let parts: Vec<&str> = self.done.iter().chain(latest).map(|t| t.trim()).collect();
        parts.join(" ").trim().to_string()
    }
}

/// What was said while Conch waits for a wake word. A recognition stops the look at the audio,
/// which goes on at the same place afterwards.
#[derive(Default)]
struct Air {
    heard: Heard,
    /// How many frames were looked at.
    seen: usize,
    /// The frame at which the current stretch of speech starts, with its lead.
    start: Option<usize>,
    /// How many of `CHECKS` were made.
    checks: usize,
    /// The number of the running recognition, whether it covers the whole stretch, and when that
    /// began.
    pending: Option<(u64, bool, u64)>,
}
impl Air {
    fn new(since: u64) -> Self {
        let mut air = Self::default();
        air.heard.since = since;
        air
    }
    /// Drops the first `frames`.
    fn forget(&mut self, frames: usize) {
        self.heard.forget(frames);
        self.seen -= frames;
        self.start = self.start.map(|start| start.saturating_sub(frames));
    }
    /// Waits for the next stretch of speech.
    fn next(&mut self) {
        self.forget(self.seen.saturating_sub(LEAD / FRAME));
        (self.start, self.checks) = (None, 0);
    }
}

#[derive(Default)]
enum Mind {
    #[default]
    Off,
    Waiting(Air),
    Talking(Box<Talk>),
}
#[derive(Default)]
pub struct Voice {
    options: Options,
    mind: Mind,
    numbers: u64,
    /// Whether the microphone is on.
    microphone: bool,
    /// Whether the microphone stays open after the request, until the widget closes.
    live: bool,
    muted: bool,
    /// When the shortcut went down, until it comes up.
    pressed: Option<Instant>,
    notice: String,
    /// Whether the notice is about the open question.
    answered: bool,
    /// The audio after which the notice goes away, when it does.
    fade: Option<usize>,
    /// Whether a request runs or Conch speaks.
    busy: bool,
    /// The number of the question that waits for an answer.
    asking: Option<u64>,
    /// How much audio there was so far, which is the time that questions and words are placed in.
    clock: u64,
    /// How much sound the microphone heard that has not come yet.
    late: usize,
    /// What was heard before this time is dropped.
    deaf: u64,
    /// What is dropped after that until the user is silent.
    rest: Option<Rest>,
    /// Until when the sound could lack words: Conch spoke, or a part of it was lost or dropped.
    partial: u64,
    /// The latest questions, each with the time at which it replaced the one before.
    questions: VecDeque<(u64, Option<u64>)>,
    /// The question at which the user turned the microphone off or closed the widget. Nothing that
    /// is said allows it until they come back.
    shut: Option<u64>,
    /// How long after the last word the latest request was sent.
    waited: Duration,
}

impl Voice {
    /// How long after the last word the latest request was sent.
    pub fn waited(&self) -> Duration {
        self.waited
    }
    /// Uses `options` from now on. Returns what that changes about the microphone.
    pub fn configure(&mut self, options: Options) -> Vec<Act> {
        let before = std::mem::replace(&mut self.options, options);
        if !self.options.judge
            && let Mind::Talking(talk) = &mut self.mind
        {
            (talk.judging, talk.judged) = (None, None);
        }
        let modes = |options: &Options| (options.keep_open, options.wake, options.approval);
        if modes(&before) == modes(&self.options) {
            return vec![];
        }
        self.live &= self.options.keep_open;
        self.muted &= self.live;
        self.restart()
    }
    /// Stops listening until `configure`, for when computer use is off.
    pub fn quit(&mut self) -> Vec<Act> {
        let mut acts = self.leave();
        self.switch(false, &mut acts);
        *self = Self {
            numbers: self.numbers,
            ..Self::default()
        };
        acts
    }
    /// Whether a spoken yes can allow the action that Conch asks about. The microphone is on then.
    pub fn answering(&self) -> bool {
        self.options.approval != Approval::Click
            && !self.muted
            && self.asking.is_some()
            && self.asking != self.shut
    }
    /// Whether the microphone stays on between requests for a word that Conch waits for.
    fn waits(&self) -> bool {
        self.options.wake || self.muted || self.answering()
    }
    /// The question that speech which began at this time can answer: the one that was open then.
    /// Recognizing can take until long after the next question.
    fn question(&self, began: u64) -> Option<u64> {
        let mut earlier = self.questions.iter().rev();
        earlier.find(|(since, _)| since + READ <= began)?.1
    }
    /// The word for Conch itself that the `words` of `talk` are. A yes or no is one only as an
    /// answer.
    fn own(&self, talk: &Talk, words: &str) -> Option<Word> {
        let word = phrase::word(words)?;
        let answer = matches!(word, Word::Yes | Word::Sure | Word::No);
        (!answer || self.question(talk.began()).is_some()).then_some(word)
    }
    /// What a spoken yes that `began` at this time does to `question`.
    fn agree(&mut self, word: Word, question: u64, began: u64) -> Option<Act> {
        let enough = match self.options.approval {
            Approval::Click => false,
            Approval::Phrase => word == Word::Sure,
            Approval::Yes => true,
        };
        // Only silence that Conch heard shows where an answer begins. Without it, "approve it" can be
        // the end of "don't approve it". Taking Conch's own voice out garbles words, too.
        let lost = self.partial + PAUSE as u64 > began;
        if enough && !lost && self.shut != Some(question) {
            return Some(Act::Answer(question, true));
        }
        self.notice = match self.options.approval {
            Approval::Click => CLICK.into(),
            _ if enough && lost => {
                let yes = self.yes();
                format!(
                    "Conch may have missed the start of that. Say \"{yes}\" again or click Allow once."
                )
            }
            _ => format!("Say \"{}\" or click Allow once.", self.yes()),
        };
        (self.answered, self.fade) = (true, None);
        None
    }
    /// What to say to allow an action.
    fn yes(&self) -> &'static str {
        match self.options.approval {
            Approval::Phrase => "yes, approve it",
            _ => "yes",
        }
    }
    /// Whether `words` are an answer that the recognizer got wrong, or one that began before the
    /// question. The widget then shows them, and the question stays.
    fn missed(&mut self, words: &str) -> bool {
        let clear = matches!(phrase::word(words), Some(Word::Yes | Word::Sure));
        if !self.answering() || !clear && !phrase::unclear(words) {
            return false;
        }
        let yes = self.yes();
        let words = words.trim_end_matches(['.', '!', '?']);
        self.notice = if clear {
            format!("Heard \"{words}\" as the question appeared. Say it again or click Allow once.")
        } else {
            format!("Heard \"{words}\". Say \"{yes}\" or click Allow once.")
        };
        (self.answered, self.fade) = (true, None);
        true
    }
    /// Turns off a microphone that stays open, and one that waits for an answer.
    fn shut(&mut self) {
        (self.live, self.muted, self.shut) = (false, false, self.asking);
    }
    /// Tells whether a request runs or Conch speaks, and which question is open. Returns what that
    /// changes about the microphone. `late` is how much sound the microphone heard that has not
    /// come yet. It was there before the question.
    pub fn situation(&mut self, busy: bool, asking: Option<u64>, late: usize) -> Vec<Act> {
        self.late = late;
        if asking != self.asking {
            if self.questions.len() == CHANGES {
                self.questions.pop_front();
            }
            self.questions.push_back((self.clock + late as u64, asking));
            if std::mem::take(&mut self.answered) {
                self.notice.clear();
            }
            // A noise before the question is no part of the answer.
            if asking.is_some()
                && let Mind::Talking(talk) = &mut self.mind
                && talk.by == By::Live
                && !talk.told
                && talk.pending.is_none()
                && talk.parts.is_empty()
                && talk.words().is_empty()
            {
                let length = talk.heard.audio.len();
                if talk.heard.speech(0, length).1 >= PAUSE {
                    **talk = Talk::new(By::Live, talk.heard.tail(length - PAUSE));
                }
            }
        }
        (self.busy, self.asking) = (busy, asking);
        let mut acts = vec![];
        let changes = match self.mind {
            Mind::Off => self.answering(),
            Mind::Waiting(_) => !self.waits(),
            Mind::Talking(_) => false,
        };
        if changes {
            self.rest(&mut acts);
        }
        acts
    }
    /// Whether the microphone stays open, also while it is muted.
    pub fn live(&self) -> bool {
        self.live
    }
    /// Whether someone speaks now, or what they said is still being recognized.
    pub fn underway(&self) -> bool {
        match &self.mind {
            Mind::Off => false,
            Mind::Waiting(air) => air.start.is_some(),
            Mind::Talking(talk) => talk.told || talk.begun(),
        }
    }
    /// How long ago the speech began that is underway, in samples of the audio that came.
    pub fn since(&self) -> Option<u64> {
        let began = match &self.mind {
            Mind::Waiting(air) => air.heard.began(air.start? * FRAME, air.heard.audio.len()),
            Mind::Talking(talk) if talk.begun() => talk.began(),
            _ => return None,
        };
        Some(self.clock.saturating_sub(began))
    }
    /// The number of the verdict that is still of use.
    pub fn judging(&self) -> Option<u64> {
        match &self.mind {
            Mind::Talking(talk) => talk.judging.as_ref().map(|(number, _)| *number),
            _ => None,
        }
    }
    /// The assistant took `words` as meant for someone else.
    pub fn ignored(&mut self, words: &str) {
        let mut shown: String = words.trim().chars().take(SHOWN).collect();
        if shown.len() < words.trim().len() {
            shown.push_str("...");
        }
        self.note(&format!("Not taken as meant for Conch: \"{shown}\""));
        self.fade = Some(FADE);
    }
    /// Shows `text` in the widget.
    pub fn note(&mut self, text: &str) {
        self.notice = text.into();
        (self.answered, self.fade) = (false, None);
    }
    pub fn sight(&self) -> Sight {
        let state = match &self.mind {
            Mind::Off => State::Off,
            Mind::Waiting(_) if self.muted => State::Muted,
            Mind::Waiting(_) => State::Waiting,
            Mind::Talking(talk) if !talk.told => State::Live,
            Mind::Talking(talk) if talk.stage == Stage::Open => State::Listening,
            Mind::Talking(_) => State::Finishing,
        };
        let (words, early) = match &self.mind {
            Mind::Talking(talk) if talk.told => {
                let (words, woken) = self.request(talk);
                let early = talk.sure(&words, woken).to_string();
                (words, early)
            }
            _ => Default::default(),
        };
        let wake = if self.options.wake {
            self.options.name.clone()
        } else {
            String::new()
        };
        Sight {
            state,
            open: self.live,
            on: self.microphone && (matches!(self.mind, Mind::Talking(_)) || self.answering()),
            words,
            early,
            notice: self.notice.clone(),
            wake,
            yes: if self.answering() && self.microphone {
                self.yes().into()
            } else {
                String::new()
            },
            // Only what listens knows.
            echoes: false,
        }
    }
    /// The words of `talk` without the wake word that began it, and whether one did.
    fn request(&self, talk: &Talk) -> (String, bool) {
        let words = talk.words();
        if talk.by == By::Hand {
            return (words, false);
        }
        if talk.by == By::Wake && !talk.begun() {
            return (String::new(), true);
        }
        if talk.cut {
            return (words, true);
        }
        // The larger model can spell the wake word differently from the one that found it. In
        // an open microphone nothing has found it yet.
        let sensitivity = match talk.by {
            By::Wake => Sensitivity::High,
            _ => self.options.sensitivity,
        };
        let found = [&self.options.phrases, &self.options.named]
            .into_iter()
            .find_map(|phrases| phrase::woken(&words, phrases, sensitivity));
        match found {
            Some(rest) => (rest.into(), true),
            None => (words, talk.by == By::Wake),
        }
    }
    fn switch(&mut self, on: bool, acts: &mut Vec<Act>) {
        if std::mem::replace(&mut self.microphone, on) != on {
            acts.push(Act::Microphone(on));
            // It takes longer than this to start.
            self.clock += if on { READ } else { 0 };
            self.partial = self.clock;
        }
    }
    /// Ends a request that is being spoken without sending it.
    fn leave(&mut self) -> Vec<Act> {
        self.pressed = None;
        let told = matches!(&self.mind, Mind::Talking(talk) if talk.told);
        self.mind = Mind::Off;
        if told {
            vec![Act::Speaking(false)]
        } else {
            vec![]
        }
    }
    /// Goes back to what Conch does between requests.
    fn rest(&mut self, acts: &mut Vec<Act>) {
        let talks = self.live && !self.muted;
        self.switch(talks || self.waits(), acts);
        self.mind = if talks {
            Mind::Talking(Box::new(Talk::new(By::Live, (self.clock, &[]))))
        } else if self.waits() {
            Mind::Waiting(Air::new(self.clock))
        } else {
            Mind::Off
        };
    }
    /// Drops what is being said, also what is still on its way.
    fn restart(&mut self) -> Vec<Act> {
        self.skip();
        self.over()
    }
    /// Drops what came so far of what is being said.
    fn over(&mut self) -> Vec<Act> {
        let mut acts = self.leave();
        self.rest(&mut acts);
        acts
    }
    fn talk(&mut self, by: By, audio: (u64, &[f32])) {
        (self.muted, self.shut) = (false, None);
        self.live = self.options.keep_open;
        self.notice.clear();
        self.mind = Mind::Talking(Box::new(Talk::new(by, audio)));
    }
    /// Starts a request by hand.
    fn begin(&mut self) -> Vec<Act> {
        let mut acts = vec![];
        self.skip();
        self.rest = None;
        self.switch(true, &mut acts);
        self.talk(By::Hand, (self.clock, &[]));
        self.tell(&mut acts);
        acts
    }
    /// The running request waits from here on, and the widget shows the words.
    fn tell(&mut self, acts: &mut Vec<Act>) {
        if let Mind::Talking(talk) = &mut self.mind
            && !std::mem::replace(&mut talk.told, true)
        {
            acts.extend([Act::Reveal, Act::Speaking(true)]);
        }
    }
    /// The shortcut went down or up.
    pub fn key(&mut self, down: bool, now: Instant) -> Vec<Act> {
        if down {
            let begun = match &self.mind {
                // Words that Conch did not take for its own are not sent by hand either.
                Mind::Talking(talk) if !talk.told && talk.begun() => {
                    let acts = self.begin();
                    self.pressed = Some(now);
                    return acts;
                }
                Mind::Talking(talk) => talk.begun(),
                _ => {
                    let acts = self.begin();
                    self.pressed = Some(now);
                    return acts;
                }
            };
            let mut coming = self.late > TAIL;
            if let Mind::Talking(talk) = &self.mind {
                // Even a little sound can be the beginning of a word.
                let levels = talk.heard.levels.get(talk.idle / FRAME..).unwrap_or(&[]);
                let least = threshold(&talk.heard.levels).unwrap_or(LOUD);
                coming |= levels.iter().any(|level| *level >= least);
            }
            if let Mind::Talking(talk) = &mut self.mind
                && talk.stage == Stage::Open
                && !begun
                && coming
            {
                talk.closes = true;
            }
            if begun || coming {
                return self.finish();
            }
            let mut acts = self.hidden();
            acts.push(Act::Hide);
            return acts;
        }
        match self.pressed.take() {
            Some(at) if now - at < TAP => vec![Act::Reveal],
            Some(_) => self.finish(),
            None => vec![],
        }
    }
    /// The microphone button: it mutes a microphone that stays open and ends that, or starts and ends a request.
    pub fn button(&mut self) -> Vec<Act> {
        if self.live {
            self.muted = !self.muted;
            self.notice.clear();
            return self.restart();
        }
        if matches!(self.mind, Mind::Talking(_)) {
            self.finish()
        } else {
            self.begin()
        }
    }
    /// Mutes a microphone that stays open.
    pub fn mute(&mut self) -> Vec<Act> {
        if self.live && !self.muted {
            self.button()
        } else {
            vec![]
        }
    }
    /// Conch listens from now on, and drops what the microphone heard before and is still on its way.
    pub fn skip(&mut self) {
        self.deaf = self.clock + self.late as u64;
    }
    /// Whether nothing happens until the next key, button, or change of the options.
    pub fn idle(&self) -> bool {
        matches!(self.mind, Mind::Off)
    }
    /// Drops what is being said. A microphone that stays open goes on.
    pub fn cancel(&mut self) -> Vec<Act> {
        let heard = match &self.mind {
            Mind::Off => return vec![],
            Mind::Waiting(air) => &air.heard,
            Mind::Talking(talk) => &talk.heard,
        };
        self.rest = Some(Rest::of(heard));
        self.restart()
    }
    /// The widget was closed. What was said until then is dropped, and only a wake word is still
    /// listened for.
    pub fn hidden(&mut self) -> Vec<Act> {
        self.shut();
        self.cancel()
    }
    /// Another microphone was chosen. One that stays on starts again with it.
    pub fn reopen(&mut self) -> Vec<Act> {
        if !self.microphone || !(self.live || self.waits()) {
            return vec![];
        }
        let mut acts = self.leave();
        self.switch(false, &mut acts);
        self.rest(&mut acts);
        acts
    }
    /// The user is done speaking, and the last audio is on its way.
    fn finish(&mut self) -> Vec<Act> {
        let stays = self.live || self.waits();
        let mut acts = vec![];
        if let Mind::Talking(talk) = &mut self.mind
            && talk.stage == Stage::Open
            && talk.gap.is_none()
        {
            talk.stage = Stage::Draining;
            if stays {
                talk.gap = Some(talk.heard.audio.len() + self.late + TAIL);
            } else {
                self.switch(false, &mut acts);
            }
        }
        acts
    }
    /// The microphone has stopped, on request or because of `error`.
    pub fn closed(&mut self, error: Option<String>) -> Vec<Act> {
        if let Some(error) = error {
            let mut acts = self.leave();
            self.shut();
            self.microphone = false;
            self.notice = error;
            acts.push(Act::Reveal);
            return acts;
        }
        if let Mind::Talking(talk) = &mut self.mind {
            talk.stage = Stage::Closed;
        }
        self.hear()
    }
    /// Takes the next audio. `partial` tells whether it can lack words of the user.
    pub fn feed(&mut self, samples: &[f32], partial: bool) -> Vec<Act> {
        if let Some(left) = &mut self.fade {
            *left = left.saturating_sub(samples.len());
            if *left == 0 {
                self.fade = None;
                self.notice.clear();
            }
        }
        let dropped = self.deaf.saturating_sub(self.clock) as usize;
        let mut dropped = dropped.min(samples.len());
        if let Some(rest) = &mut self.rest {
            dropped = rest.length(samples, dropped);
            if dropped < samples.len() {
                self.rest = None;
            }
        }
        let (dropped, samples) = samples.split_at(dropped);
        self.clock += dropped.len() as u64;
        if !dropped.is_empty() {
            self.partial = self.clock;
            let heard = match &mut self.mind {
                Mind::Off => None,
                Mind::Waiting(air) => Some(&mut air.heard),
                Mind::Talking(talk) => Some(&mut talk.heard),
            };
            // It is always a new one, which begins after the dropped part.
            if let Some(heard) = heard.filter(|heard| heard.audio.is_empty()) {
                heard.since = self.clock;
            }
        }
        self.clock += samples.len() as u64;
        if partial {
            self.partial = self.clock;
        }
        self.take(samples)
    }
    fn take(&mut self, samples: &[f32]) -> Vec<Act> {
        match &mut self.mind {
            Mind::Waiting(air) => {
                air.heard.push(samples);
                self.overhear()
            }
            // What follows a request that ended is for the next one.
            Mind::Talking(talk) if talk.stage != Stage::Closed || talk.gap.is_some() => {
                talk.heard.push(samples);
                if talk.heard.audio.len() > LONGEST {
                    let by = talk.by;
                    let acts = self.over();
                    if by != By::Live {
                        self.notice =
                            "That was too long. Say it in less than three minutes.".into();
                    }
                    return acts;
                }
                self.hear()
            }
            _ => vec![],
        }
    }
    /// How loud the latest `samples` are, from 0 to 1, as the recording indicator shows it. What
    /// is no louder than the room counts as silence.
    pub fn level(&self, samples: &[f32]) -> f32 {
        let heard = match &self.mind {
            Mind::Off => return 0.0,
            Mind::Waiting(air) => &air.heard,
            Mind::Talking(talk) => &talk.heard,
        };
        let least = threshold(&heard.levels).unwrap_or(LOUD);
        // One loud frame is a click.
        let loud = frame_energy(samples).into_iter().filter(|it| *it >= least);
        if loud.count() < 2 {
            return 0.0;
        }
        let peak = samples.iter().fold(0.0f32, |peak, it| peak.max(it.abs()));
        (peak * 6.0).min(1.0)
    }
    /// Looks for a wake word in the speech of an open microphone.
    fn overhear(&mut self) -> Vec<Act> {
        let Mind::Waiting(air) = &mut self.mind else {
            return vec![];
        };
        if air.pending.is_some() {
            if air.heard.audio.len() > BEHIND {
                *air = Air::new(self.clock);
            }
            return vec![];
        }
        while air.seen < air.heard.levels.len() {
            air.seen += 1;
            let seen = air.seen * FRAME;
            let Some(start) = air.start else {
                let recent = air.seen.saturating_sub(10);
                if air.heard.speech(recent * FRAME, seen).0 >= SPEECH {
                    air.start = Some(recent.saturating_sub(LEAD / FRAME));
                } else if seen > AIR {
                    air.forget(air.seen - AIR / 2 / FRAME);
                }
                continue;
            };
            let end = match self.options.approval {
                Approval::Phrase if self.asking.is_some() => ANSWER,
                _ => BREAK,
            };
            let ended = air.heard.speech(0, seen).1 >= end;
            let Some(check) = CHECKS.get(air.checks) else {
                // This stretch is no request. It can go on for hours.
                if ended {
                    air.next();
                } else if seen > AIR {
                    air.forget(air.seen - AIR / 2 / FRAME);
                }
                continue;
            };
            let start = start * FRAME;
            if !ended && seen - start < *check {
                continue;
            }
            air.checks += 1;
            self.numbers += 1;
            air.pending = Some((self.numbers, ended, air.heard.began(start, seen)));
            return vec![Act::Recognize(Job {
                number: self.numbers,
                wake: true,
                words: self.busy
                    || self.muted
                    || self.asking.is_some()
                    || !self.options.phrases.is_empty(),
                first: false,
                audio: air.heard.audio[start..seen].to_vec(),
            })];
        }
        vec![]
    }
    /// Follows a request while it is spoken and after it.
    fn hear(&mut self) -> Vec<Act> {
        let mut acts = vec![];
        let held = self.pressed.is_some();
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        let length = talk.heard.audio.len();
        if talk.stage == Stage::Draining && talk.gap.is_some_and(|gap| length >= gap) {
            talk.stage = Stage::Closed;
        }
        if talk.stage == Stage::Open && !held {
            if !talk.begun() && talk.pending.is_none() {
                return self.idling();
            }
            acts = self.listen_for_the_end();
        }
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        if talk.gap.is_none()
            && talk.stage != Stage::Closed
            && let Some(part) = talk.chunker.poll(&talk.heard.audio)
        {
            talk.open = part.end;
            talk.latest = None;
            talk.parts.push_back(part);
        }
        let Mind::Talking(talk) = &self.mind else {
            return acts;
        };
        let (words, woken) = self.request(talk);
        // A noise in the room neither interrupts the request that runs nor an answer.
        if !talk.told && !words.is_empty() && self.meant(talk, &words, woken) == Some(true) {
            self.tell(&mut acts);
        }
        acts.extend(self.judge(words));
        acts.extend(self.proceed());
        acts
    }
    /// Whether `words` are meant for Conch, or nothing while the judge has not answered.
    fn meant(&self, talk: &Talk, words: &str, woken: bool) -> Option<bool> {
        let word = self.own(talk, words);
        if talk.by != By::Live || woken || !self.options.judge || word.is_some() {
            return Some(true);
        }
        let verdict = talk.verdict(words)?;
        Some(verdict.is_none_or(|verdict| verdict.meant >= MEANT))
    }
    /// Asks the judge about new words.
    fn judge(&mut self, words: String) -> Option<Act> {
        let judge = self.options.judge && self.pressed.is_none() && !words.is_empty();
        let Mind::Talking(talk) = &mut self.mind else {
            return None;
        };
        let new = talk.judging.is_none() && talk.verdict(&words).is_none();
        if !judge || !new || talk.stage != Stage::Open {
            return None;
        }
        self.numbers += 1;
        talk.judging = Some((self.numbers, words.clone()));
        Some(Act::Judge(self.numbers, words))
    }
    /// The judge has answered, or could not.
    pub fn judged(&mut self, number: u64, verdict: Option<Verdict>) -> Vec<Act> {
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        let Some((_, words)) = talk.judging.take_if(|(judging, _)| *judging == number) else {
            return vec![];
        };
        let unfinished = verdict.is_some_and(|verdict| verdict.finished < UNFINISHED);
        talk.patience = if unfinished { LONG_END } else { END };
        if unfinished && talk.stage == Stage::Open {
            talk.gap = None;
        }
        talk.judged = Some((words, verdict));
        self.hear()
    }
    /// Nobody has said anything yet.
    fn idling(&mut self) -> Vec<Act> {
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        let length = talk.heard.audio.len();
        if talk.by == By::Live {
            if length > AIR {
                **talk = Talk::new(By::Live, talk.heard.tail(length - AIR / 2));
            }
            return vec![];
        }
        if length.saturating_sub(talk.idle) < PATIENCE {
            return vec![];
        }
        let by = talk.by;
        let acts = self.over();
        if by == By::Hand && !self.live {
            self.notice = UNHEARD.into();
        }
        acts
    }
    /// Closes the request when the user has finished it.
    fn listen_for_the_end(&mut self) -> Vec<Act> {
        let mut acts = vec![];
        loop {
            let Mind::Talking(talk) = &self.mind else {
                return acts;
            };
            let gap = talk.gap;
            let gap = gap.or_else(|| talk.heard.gap(talk.idle, talk.patience));
            let gap = gap.or_else(|| talk.steady_end());
            let (request, woken) = self.request(talk);
            let meant = self.meant(talk, &request, woken);
            // Conch's own words need no judge.
            let word = self.own(talk, &request);
            let open = self.options.judge && !request.is_empty() && word.is_none();
            let verdict = talk.verdict(&request);
            let Mind::Talking(talk) = &mut self.mind else {
                return acts;
            };
            talk.gap = gap;
            if !talk.whole() || open && verdict.is_none() {
                return acts;
            }
            match gap {
                // After the wake word alone the request is still to come.
                Some(gap) if request.is_empty() || meant == Some(false) => {
                    (talk.gap, talk.idle, talk.steady) = (None, gap, None);
                    if talk.by == By::Live {
                        if talk.told {
                            acts.push(Act::Speaking(false));
                        }
                        **talk = Talk::new(By::Live, talk.heard.tail(gap));
                    }
                }
                Some(_) => {
                    talk.stage = Stage::Closed;
                    return acts;
                }
                None => {
                    let length = talk.heard.audio.len();
                    let finished = verdict.flatten().is_some_and(|v| v.finished >= FINISHED);
                    let at_once = matches!(
                        word,
                        Some(
                            Word::Stop
                                | Word::Mute
                                | Word::Off
                                | Word::Close
                                | Word::Sure
                                | Word::No
                        )
                    ) || finished && meant == Some(true);
                    if at_once && talk.heard.speech(0, length).1 >= BREAK {
                        talk.gap = Some(length);
                        talk.stage = Stage::Closed;
                    }
                    return acts;
                }
            }
        }
    }
    /// Starts the next recognition of the request, or sends it when its text is whole.
    fn proceed(&mut self) -> Vec<Act> {
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        if talk.pending.is_some() {
            return vec![];
        }
        let (fresh, silence) = talk.fresh();
        let (range, partial) = if let Some(part) = talk.parts.pop_front() {
            (part, false)
        } else if fresh >= SPEECH
            && (talk.stage == Stage::Closed || fresh * FRAME >= REFRESH || silence >= PAUSE)
            || talk.stage == Stage::Open && talk.steady_due()
        {
            (talk.open..talk.end(), true)
        } else if talk.stage == Stage::Closed {
            return self.complete();
        } else {
            return vec![];
        };
        self.numbers += 1;
        let first = !std::mem::replace(&mut talk.asked, true);
        let audio = talk.heard.audio[range.clone()].to_vec();
        talk.pending = Some(Pending {
            number: self.numbers,
            range,
            partial,
        });
        vec![Act::Recognize(Job {
            number: self.numbers,
            wake: false,
            words: true,
            first,
            audio,
        })]
    }
    pub fn recognized(&mut self, number: u64, text: Result<Text, String>) -> Vec<Act> {
        match &mut self.mind {
            Mind::Waiting(air) => {
                let Some((_, ended, began)) = air.pending.take_if(|pending| pending.0 == number)
                else {
                    return vec![];
                };
                self.overheard(&text.unwrap_or_default(), ended, began)
            }
            Mind::Talking(talk) => {
                let Some(pending) = talk.pending.take_if(|pending| pending.number == number) else {
                    return vec![];
                };
                let text = match text {
                    Ok(text) => text.words,
                    Err(error) => {
                        let acts = self.over();
                        self.notice = error;
                        return acts;
                    }
                };
                if !pending.partial {
                    talk.done.push(text);
                } else if pending.range.start == talk.open {
                    talk.latest = Some((text, pending.range.end));
                }
                let words = talk.words().to_lowercase();
                let words: String = words.chars().filter(|c| c.is_alphanumeric()).collect();
                if talk
                    .steady
                    .as_ref()
                    .is_none_or(|(known, _)| *known != words)
                {
                    talk.steady = Some((words, pending.range.end));
                }
                self.hear()
            }
            Mind::Off => vec![],
        }
    }
    /// Acts on what was said from `began` on while Conch waits for a wake word.
    fn overheard(&mut self, text: &Text, ended: bool, began: u64) -> Vec<Act> {
        let asking = self.question(began);
        let Mind::Waiting(air) = &self.mind else {
            return vec![];
        };
        let start = air.start.unwrap_or_default() * FRAME;
        let phrases = &self.options.phrases;
        let woken = phrase::woken(&text.words, phrases, self.options.sensitivity).is_some();
        if text.woken.is_some() || woken {
            // A model tells where its wake word ends. What was said before that was for someone
            // else, so nothing of it is kept.
            let end = text.woken.map(|end| end.min(air.heard.audio.len() - start));
            let (since, audio) = air.heard.tail(start + end.unwrap_or_default());
            let audio = audio.to_vec();
            self.talk(By::Wake, (since, &audio));
            if let Mind::Talking(talk) = &mut self.mind
                && end.is_some()
            {
                (talk.idle, talk.cut) = (WOKEN, true);
            }
            let mut acts = vec![];
            self.tell(&mut acts);
            acts.extend(self.hear());
            return acts;
        }
        if !ended {
            return self.overhear();
        }
        if let Mind::Waiting(air) = &mut self.mind {
            air.next();
        }
        let stops = self.busy && phrase::stops(&text.words);
        let mut acts = match (phrase::word(&text.words), asking) {
            (Some(Word::Stop), _) if self.busy => vec![Act::Stop],
            (Some(Word::No), Some(question)) => vec![Act::Answer(question, false)],
            (Some(word @ (Word::Yes | Word::Sure)), Some(question)) if self.answering() => {
                self.agree(word, question, began).into_iter().collect()
            }
            (None | Some(Word::Yes | Word::Sure), _) if self.missed(text.words.trim()) => {
                vec![Act::Missed]
            }
            (Some(word @ (Word::Mute | Word::Off | Word::Close)), _)
                if self.answering() || self.live && word != Word::Mute =>
            {
                let mut acts = self.hidden();
                acts.extend(stops.then_some(Act::Stop));
                acts.extend((word == Word::Close).then_some(Act::Hide));
                return acts;
            }
            (Some(Word::Unmute), _) if self.muted => {
                self.muted = false;
                self.notice.clear();
                return self.restart();
            }
            _ => vec![],
        };
        acts.extend(self.overhear());
        acts
    }
    /// Acts on a request that is whole.
    fn complete(&mut self) -> Vec<Act> {
        let Mind::Talking(talk) = &self.mind else {
            return vec![];
        };
        let (by, began, closes) = (talk.by, talk.began(), talk.closes);
        let asking = self.question(began);
        let (words, woken) = self.request(talk);
        let verdict = talk.verdict(&words).flatten();
        let others = self.meant(talk, &words, woken) == Some(false);
        let certain = woken || verdict.is_some_and(|verdict| verdict.meant >= CERTAIN);
        let own = self.own(talk, &words);
        let (since, later) = talk.heard.tail(talk.end());
        let later = later.to_vec();
        let silent = talk.heard.speech(0, talk.end()).1 + later.len();
        self.waited = Duration::from_millis((silent * 1000 / RATE) as u64);
        // What the user asks for replaces the request that runs before that one may go on.
        let mut acts = vec![];
        if phrase::stops(&words) {
            acts.push(Act::Stop);
        }
        match (own, asking) {
            (Some(Word::Mute), _) if self.live => self.muted = true,
            (Some(Word::Mute), _) => self.shut(),
            (Some(Word::Stop), _) => {}
            (Some(Word::Off), _) => self.shut(),
            (Some(Word::Close), _) => {
                self.shut();
                acts.push(Act::Hide);
            }
            (Some(Word::Enough | Word::Unmute), _) => {}
            (Some(Word::No), Some(question)) => acts.push(Act::Answer(question, false)),
            (Some(word @ (Word::Yes | Word::Sure)), Some(question)) => {
                acts.extend(self.agree(word, question, began));
            }
            (None, _) if self.missed(&words) => acts.push(Act::Missed),
            _ if words.is_empty() => {
                if closes {
                    self.shut();
                    acts.push(Act::Hide);
                } else if by == By::Hand {
                    self.notice = UNHEARD.into();
                }
            }
            _ if others => {}
            _ => {
                self.tell(&mut acts);
                let overheard = by == By::Live && !certain;
                acts.push(Act::Submit { words, overheard });
            }
        }
        acts.extend(self.over());
        if !later.is_empty() {
            match &mut self.mind {
                Mind::Waiting(air) => air.heard.since = since,
                Mind::Talking(talk) => talk.heard.since = since,
                Mind::Off => {}
            }
            acts.extend(self.take(&later));
        }
        acts
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;

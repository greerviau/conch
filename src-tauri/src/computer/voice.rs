//! Listening: decides from keys, audio, and recognized text when the user speaks to Conch, and
//! what they asked for. It has no clock, microphone, or recognizer of its own.

use super::phrase::{self, Phrase, Sensitivity, Word};
use crate::chunk::{Chunker, FRAME, RATE, frame_energy, settle_threshold};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant};

/// How the user speaks to computer use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listening {
    /// While the shortcut is held.
    #[default]
    PushToTalk,
    /// From one press of the shortcut to the next.
    Toggle,
    /// After a wake word.
    OpenMic,
}

/// A press shorter than this opens the widget for typing.
pub const TAP: Duration = Duration::from_millis(250);
const fn samples(milliseconds: usize) -> usize {
    RATE * milliseconds / 1000
}
/// Silence that ends a request in open mic.
const END: usize = samples(900);
/// Silence that ends a stretch of speech while Conch waits for a wake word.
const BREAK: usize = samples(350);
/// Silence after which the words so far are recognized at once.
const PAUSE: usize = samples(300);
/// The least new speech between two recognitions of an unfinished request.
const REFRESH: usize = samples(600);
/// How much of a stretch of speech is checked for a wake word, in turn.
const CHECKS: [usize; 3] = [samples(1300), samples(2400), samples(3600)];
/// The audio kept from before a stretch of speech was noticed.
const LEAD: usize = samples(250);
/// How much audio Conch keeps while it waits for a wake word.
const AIR: usize = samples(8000);
/// How long Conch waits for a request after the wake word alone, and after an answer.
const PATIENCE: usize = samples(5000);
const FOLLOW_UP: usize = samples(10_000);
/// Frames of speech that count as speech and not as a click.
const SPEECH: usize = 5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub mode: Listening,
    pub phrases: Vec<Phrase>,
    pub sensitivity: Sensitivity,
    /// Whether a request after an answer needs no wake word.
    pub follow_up: bool,
    /// The wake word that the widget names.
    pub wake: String,
}
/// What to do next.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Microphone(bool),
    Recognize(Job),
    /// Whether the user is speaking a request, so a running one waits.
    Speaking(bool),
    Submit(String),
    /// Ends the request that runs.
    Stop,
    /// Says no to the question on the widget.
    Refuse,
    /// Shows the widget.
    Reveal,
    /// Opens the widget for typing, or hides it.
    Widget,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub number: u64,
    /// Whether it looks only for a wake word, which a small model does.
    pub wake: bool,
    pub audio: Vec<f32>,
}
/// What the widget shows of the listening.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sight {
    pub mode: Listening,
    pub state: State,
    /// The request so far.
    pub words: String,
    /// Why what was said had no effect.
    pub notice: String,
    /// A wake word to say.
    pub wake: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Off,
    /// The microphone is on and Conch waits for a wake word.
    Waiting,
    /// An answer was given, and a request can follow without a wake word.
    FollowUp,
    Listening,
    /// The user has finished, and the last words are being recognized.
    Finishing,
    Muted,
}

/// Why the user is heard.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    /// The shortcut or the button. They also end it.
    Hand,
    Wake,
    /// An answer, after which no wake word is needed for a while.
    Answer,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Open,
    /// The microphone was told to stop, and its last audio is still to come.
    Draining,
    Closed,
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
    audio: Vec<f32>,
    chunker: Chunker,
    /// Finished parts that wait for recognition.
    parts: VecDeque<Range<usize>>,
    /// Where the part that is still spoken starts.
    open: usize,
    done: Vec<String>,
    /// The text of the open part, and where the audio it covers ends.
    latest: Option<(String, usize)>,
    pending: Option<Pending>,
    /// Whether the running request was told to wait.
    told: bool,
}
impl Talk {
    fn new(by: By, audio: Vec<f32>) -> Self {
        Self {
            by,
            stage: Stage::Open,
            audio,
            chunker: Chunker::default(),
            parts: VecDeque::new(),
            open: 0,
            done: vec![],
            latest: None,
            pending: None,
            told: false,
        }
    }
    /// Frames of speech after `from`, and the silence at the end, in samples. A silence that
    /// cannot be told from speech yet counts as none.
    fn speech(&self, from: usize) -> (usize, usize) {
        speech(&self.audio, from)
    }
    fn words(&self) -> String {
        let latest = self.latest.iter().map(|(text, _)| text);
        let parts: Vec<&str> = self.done.iter().chain(latest).map(|t| t.trim()).collect();
        parts.join(" ").trim().to_string()
    }
}
/// The frames of speech in `audio` after `from`, and the samples of silence at its end.
fn speech(audio: &[f32], from: usize) -> (usize, usize) {
    let energy = frame_energy(audio);
    // Old audio says nothing about the noise now.
    let recent = &energy[energy.len().saturating_sub(500)..];
    let Some(threshold) = settle_threshold(recent) else {
        return (0, 0);
    };
    let after = &energy[(from / FRAME).min(energy.len())..];
    let loud = after.iter().filter(|level| **level >= threshold).count();
    let last = energy.iter().rposition(|level| *level >= threshold);
    let silence = energy.len() - last.map_or(0, |last| last + 1);
    (loud, silence * FRAME)
}

/// What was said while Conch waits for a wake word.
#[derive(Default)]
struct Air {
    audio: Vec<f32>,
    /// Where the current stretch of speech starts, with its lead.
    start: Option<usize>,
    /// How many of `CHECKS` were made.
    checks: usize,
    /// Whether the stretch has ended or is no request.
    over: bool,
    /// The number of the running recognition, and whether it covers the whole stretch.
    pending: Option<(u64, bool)>,
}

#[derive(Default)]
enum Mind {
    #[default]
    Off,
    Muted,
    Waiting(Air),
    Talking(Box<Talk>),
}
#[derive(Default)]
pub struct Voice {
    options: Options,
    mind: Mind,
    numbers: u64,
    /// When the shortcut went down, until the press counts as held.
    pressed: Option<Instant>,
    notice: String,
    /// Whether a request runs or Conch speaks.
    busy: bool,
    /// Whether a question waits for an answer.
    asking: bool,
}

impl Voice {
    /// Uses `options` from now on. Returns what that changes about the microphone.
    pub fn configure(&mut self, options: Options) -> Vec<Act> {
        if self.options == options {
            return vec![];
        }
        let mode = std::mem::replace(&mut self.options, options).mode;
        if mode == self.options.mode && !matches!(self.mind, Mind::Off) {
            return vec![];
        }
        let mut acts = self.off();
        self.rest(&mut acts);
        acts
    }
    /// Stops listening until `configure`, for when computer use is off.
    pub fn quit(&mut self) -> Vec<Act> {
        let acts = self.off();
        *self = Self {
            numbers: self.numbers,
            ..Self::default()
        };
        acts
    }
    fn off(&mut self) -> Vec<Act> {
        let mut acts = self.leave();
        if self.hearing() {
            acts.push(Act::Microphone(false));
        }
        self.mind = Mind::Off;
        acts
    }
    /// Whether the microphone is on.
    fn hearing(&self) -> bool {
        match &self.mind {
            Mind::Off | Mind::Muted => false,
            Mind::Waiting(_) => true,
            Mind::Talking(talk) => talk.by != By::Hand || talk.stage == Stage::Open,
        }
    }
    /// Tells whether a request runs or Conch speaks, and whether a question is open.
    pub fn situation(&mut self, busy: bool, asking: bool) {
        (self.busy, self.asking) = (busy, asking);
    }
    pub fn sight(&self) -> Sight {
        let state = match &self.mind {
            Mind::Off => State::Off,
            Mind::Muted => State::Muted,
            Mind::Waiting(_) => State::Waiting,
            Mind::Talking(_) if self.pressed.is_some() => State::Off,
            Mind::Talking(talk) if talk.by == By::Answer && talk.words().is_empty() => {
                State::FollowUp
            }
            Mind::Talking(talk) if talk.stage == Stage::Open => State::Listening,
            Mind::Talking(_) => State::Finishing,
        };
        let words = match &self.mind {
            Mind::Talking(talk) => self.request(talk),
            _ => String::new(),
        };
        Sight {
            mode: self.options.mode,
            state,
            words,
            notice: self.notice.clone(),
            wake: self.options.wake.clone(),
        }
    }
    /// The words of `talk` without the wake word that began it.
    fn request(&self, talk: &Talk) -> String {
        let words = talk.words();
        if talk.by == By::Hand {
            return words;
        }
        // The larger model can spell the wake word differently from the one that found it.
        phrase::woken(&words, &self.options.phrases, Sensitivity::High)
            .map(str::to_string)
            .unwrap_or(words)
    }
    /// Ends a request that is being spoken without sending it.
    fn leave(&mut self) -> Vec<Act> {
        self.pressed = None;
        let mut acts = vec![];
        if let Mind::Talking(talk) = &self.mind
            && talk.told
        {
            acts.push(Act::Speaking(false));
        }
        acts
    }
    /// Goes back to what the mode does between requests.
    fn rest(&mut self, acts: &mut Vec<Act>) {
        let open = self.options.mode == Listening::OpenMic;
        if self.hearing() != open {
            acts.push(Act::Microphone(open));
        }
        self.mind = if open {
            Mind::Waiting(Air::default())
        } else {
            Mind::Off
        };
    }
    fn talk(&mut self, by: By, audio: Vec<f32>) {
        self.notice.clear();
        self.mind = Mind::Talking(Box::new(Talk::new(by, audio)));
    }
    fn begin(&mut self) -> Vec<Act> {
        self.talk(By::Hand, vec![]);
        vec![Act::Microphone(true)]
    }
    /// The running request waits from here on, and the widget shows the words.
    fn tell(&mut self, acts: &mut Vec<Act>) {
        if let Mind::Talking(talk) = &mut self.mind
            && !std::mem::replace(&mut talk.told, true)
        {
            acts.extend([Act::Reveal, Act::Speaking(true)]);
        }
    }
    pub fn key(&mut self, down: bool, now: Instant) -> Vec<Act> {
        let talking = matches!(self.mind, Mind::Talking(_));
        match (self.options.mode, down) {
            (Listening::OpenMic, true) => vec![Act::Widget],
            (Listening::PushToTalk, true) if !talking => {
                self.pressed = Some(now);
                self.begin()
            }
            (Listening::PushToTalk, false) if talking => {
                let held = self.tick(now);
                if self.pressed.take().is_some() {
                    let mut acts = self.cancel();
                    acts.push(Act::Widget);
                    acts
                } else {
                    [held, self.finish()].concat()
                }
            }
            (Listening::Toggle, true) => self.button(),
            _ => vec![],
        }
    }
    /// The microphone button: it starts and ends a request, or mutes an open microphone.
    pub fn button(&mut self) -> Vec<Act> {
        if self.options.mode == Listening::OpenMic {
            return if matches!(self.mind, Mind::Muted) {
                self.notice.clear();
                let mut acts = vec![];
                self.rest(&mut acts);
                acts
            } else {
                self.mute()
            };
        }
        if matches!(self.mind, Mind::Talking(_)) {
            return self.finish();
        }
        let mut acts = self.begin();
        self.tell(&mut acts);
        acts
    }
    fn mute(&mut self) -> Vec<Act> {
        let mut acts = self.leave();
        if self.options.mode == Listening::OpenMic {
            self.mind = Mind::Muted;
            acts.push(Act::Microphone(false));
        } else {
            self.rest(&mut acts);
        }
        acts
    }
    /// Counts a press that lasts as held.
    pub fn tick(&mut self, now: Instant) -> Vec<Act> {
        let mut acts = vec![];
        if self.pressed.is_some_and(|at| now - at >= TAP) {
            self.pressed = None;
            self.tell(&mut acts);
        }
        acts
    }
    /// Whether nothing happens until the next key, button, or change of the options.
    pub fn idle(&self) -> bool {
        self.pressed.is_none() && matches!(self.mind, Mind::Off | Mind::Muted)
    }
    /// Drops what is being said.
    pub fn cancel(&mut self) -> Vec<Act> {
        if let Mind::Waiting(air) = &mut self.mind {
            *air = Air::default();
        }
        if !matches!(self.mind, Mind::Talking(_)) {
            return vec![];
        }
        let mut acts = self.leave();
        self.rest(&mut acts);
        acts
    }
    /// The user is done speaking, and the last audio is on its way.
    fn finish(&mut self) -> Vec<Act> {
        if let Mind::Talking(talk) = &mut self.mind
            && talk.stage == Stage::Open
        {
            talk.stage = Stage::Draining;
            return vec![Act::Microphone(false)];
        }
        vec![]
    }
    /// The microphone has stopped, on request or because of `error`.
    pub fn closed(&mut self, error: Option<String>) -> Vec<Act> {
        if let Some(error) = error {
            let mut acts = self.leave();
            self.mind = if self.options.mode == Listening::OpenMic {
                Mind::Muted
            } else {
                Mind::Off
            };
            self.notice = error;
            acts.push(Act::Reveal);
            return acts;
        }
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        talk.stage = Stage::Closed;
        self.proceed()
    }
    /// An answer was given, so a request can follow without the wake word.
    pub fn answered(&mut self) {
        let follows = self.options.follow_up && self.options.mode == Listening::OpenMic;
        if follows && matches!(self.mind, Mind::Waiting(_)) {
            self.talk(By::Answer, vec![]);
        }
    }
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Act> {
        match &mut self.mind {
            Mind::Waiting(air) => {
                air.audio.extend_from_slice(samples);
                self.overhear()
            }
            Mind::Talking(talk) if talk.stage != Stage::Closed => {
                talk.audio.extend_from_slice(samples);
                if let Some(part) = talk.chunker.poll(&talk.audio) {
                    talk.open = part.end;
                    talk.latest = None;
                    talk.parts.push_back(part);
                }
                self.hear()
            }
            _ => vec![],
        }
    }
    /// Looks at the speech in an open microphone for a wake word.
    fn overhear(&mut self) -> Vec<Act> {
        let Mind::Waiting(air) = &mut self.mind else {
            return vec![];
        };
        let recent = air.audio.len().saturating_sub(10 * FRAME);
        let (_, silence) = speech(&air.audio, 0);
        let Some(start) = air.start else {
            if speech(&air.audio, recent).0 >= SPEECH {
                air.start = Some(recent.saturating_sub(LEAD));
                (air.checks, air.over) = (0, false);
            } else if air.audio.len() > AIR {
                air.audio.drain(..air.audio.len() - AIR / 2);
            }
            return vec![];
        };
        let ended = silence >= BREAK;
        if ended && air.over && air.pending.is_none() {
            air.audio.drain(..air.audio.len() - LEAD);
            air.start = None;
            return vec![];
        }
        if air.over || air.pending.is_some() {
            // Speech that is no request can go on for hours.
            if air.over && air.audio.len() > AIR {
                let old = air.audio.len() - AIR / 2;
                air.audio.drain(..old);
                air.start = Some(start.saturating_sub(old));
            }
            return vec![];
        }
        let length = air.audio.len() - start;
        let due = CHECKS.get(air.checks).is_some_and(|check| length >= *check);
        if !ended && !due {
            return vec![];
        }
        air.checks += 1;
        air.over = ended || air.checks == CHECKS.len();
        self.numbers += 1;
        air.pending = Some((self.numbers, ended));
        vec![Act::Recognize(Job {
            number: self.numbers,
            wake: true,
            audio: air.audio[start..].to_vec(),
        })]
    }
    /// Follows a request while it is spoken.
    fn hear(&mut self) -> Vec<Act> {
        let mut acts = vec![];
        let Mind::Talking(talk) = &self.mind else {
            return acts;
        };
        if talk.by != By::Hand && talk.stage == Stage::Open {
            let (spoken, silence) = talk.speech(0);
            if spoken < SPEECH {
                if talk.audio.len() >= FOLLOW_UP {
                    self.rest(&mut acts);
                }
                return acts;
            }
            // After the wake word alone the request is still to come.
            let patience = if self.request(talk).is_empty() {
                PATIENCE
            } else {
                END
            };
            if silence >= patience
                && let Mind::Talking(talk) = &mut self.mind
            {
                talk.stage = Stage::Closed;
            }
            self.tell(&mut acts);
        }
        acts.extend(self.proceed());
        acts
    }
    /// Starts the next recognition of the request, or sends it when its text is whole.
    fn proceed(&mut self) -> Vec<Act> {
        let Mind::Talking(talk) = &mut self.mind else {
            return vec![];
        };
        if talk.pending.is_some() {
            return vec![];
        }
        let end = talk.audio.len();
        let covered = talk.latest.as_ref().map_or(talk.open, |(_, to)| *to);
        let (fresh, silence) = talk.speech(covered);
        let (range, partial) = if let Some(part) = talk.parts.pop_front() {
            (part, false)
        } else if fresh >= SPEECH
            && (talk.stage == Stage::Closed || fresh * FRAME >= REFRESH || silence >= PAUSE)
        {
            (talk.open..end, true)
        } else if talk.stage == Stage::Closed {
            return self.complete();
        } else {
            return vec![];
        };
        self.numbers += 1;
        let audio = talk.audio[range.clone()].to_vec();
        talk.pending = Some(Pending {
            number: self.numbers,
            range,
            partial,
        });
        vec![Act::Recognize(Job {
            number: self.numbers,
            wake: false,
            audio,
        })]
    }
    pub fn recognized(&mut self, number: u64, text: Result<String, String>) -> Vec<Act> {
        match &mut self.mind {
            Mind::Waiting(air) => {
                let Some((_, ended)) = air.pending.take_if(|(pending, _)| *pending == number)
                else {
                    return vec![];
                };
                let text = text.unwrap_or_default();
                self.overheard(&text, ended)
            }
            Mind::Talking(talk) => {
                let Some(pending) = talk.pending.take_if(|pending| pending.number == number) else {
                    return vec![];
                };
                let text = match text {
                    Ok(text) => text,
                    Err(error) => {
                        let mut acts = self.leave();
                        self.rest(&mut acts);
                        self.notice = error;
                        return acts;
                    }
                };
                if !pending.partial {
                    talk.done.push(text);
                } else if pending.range.start == talk.open {
                    talk.latest = Some((text, pending.range.end));
                }
                self.proceed()
            }
            _ => vec![],
        }
    }
    fn overheard(&mut self, text: &str, ended: bool) -> Vec<Act> {
        let Mind::Waiting(air) = &mut self.mind else {
            return vec![];
        };
        let start = air.start.unwrap_or_default();
        let woken = phrase::woken(text, &self.options.phrases, self.options.sensitivity);
        if woken.is_some() {
            let audio = air.audio.split_off(start);
            self.talk(By::Wake, audio);
            let mut acts = vec![];
            self.tell(&mut acts);
            acts.extend(self.hear());
            return acts;
        }
        if self.busy && ended {
            match phrase::word(text) {
                Some(Word::Stop) => return vec![Act::Stop],
                Some(Word::Mute) => return self.mute(),
                _ => {}
            }
        }
        vec![]
    }
    /// Acts on a request that is whole.
    fn complete(&mut self) -> Vec<Act> {
        let Mind::Talking(talk) = &self.mind else {
            return vec![];
        };
        let (by, request) = (talk.by, self.request(talk));
        let mut acts = vec![];
        let word = phrase::word(&request);
        if word == Some(Word::Mute) {
            return self.mute();
        }
        acts.extend(self.leave());
        self.rest(&mut acts);
        match word {
            Some(Word::Stop) => acts.push(Act::Stop),
            Some(Word::Enough) => {}
            Some(Word::No) if self.asking => acts.push(Act::Refuse),
            // Anyone in the room can say yes, and a recording can too.
            Some(Word::Yes) if self.asking => {
                self.notice = "Conch takes a yes only as a click. Click Allow once.".into();
            }
            _ if request.is_empty() => {
                if by == By::Hand {
                    self.notice = "Conch heard no words. Try again.".into();
                }
            }
            _ => acts.push(Act::Submit(request)),
        }
        acts
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;

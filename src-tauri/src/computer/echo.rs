//! Takes what the Mac plays out of the microphone, so Conch hears the user over a video. macOS can
//! do this too, but then it turns down the sound of every other app while the microphone is open.

use crate::audio::{RATE, Resampler};
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{EchoCanceller, EchoCanceller3Config, HighPassFilter},
};
use std::collections::VecDeque;

/// How much earlier the sound of the Mac is taken than its time says. The canceller finds how far
/// the microphone is behind, up to half a second, but never a sound that it gets too late.
const LEAD: f64 = 0.04;
/// How long the microphone waits for what the Mac plays. macOS sends nothing while nothing plays.
const PATIENCE: f64 = 0.3;
/// A jump in the time of a sound that is more than the clocks of two devices drift apart.
const JUMP: f64 = 0.02;
/// How much of the sound of the Mac is kept.
const KEPT: f64 = 1.0;
/// The longest part that a microphone can lose and that becomes silence. The time goes on in it, so
/// Conch knows when everything else was said.
const LOST: f64 = 20.0;
/// How long the voice of Conch still sounds after its end, on the way to the speakers and in the
/// room.
const TAIL: f64 = 0.3;
/// How much of the sound of the Mac the canceller needs to know the room, in pieces.
const LEARNED: usize = 150;
/// The length of the pieces that the canceller takes, in seconds.
const PIECE: f64 = 0.01;

/// When the last sample that came was over. The times that macOS gives jump a little, so they only
/// pull at what the number of samples says.
#[derive(Default)]
struct Clock(Option<f64>);
impl Clock {
    /// How much is missing before sound that begins `at`. Less than nothing is too much.
    fn missing(&self, at: f64) -> Option<f64> {
        let missing = at - self.0?;
        (missing.abs() >= JUMP).then_some(missing)
    }
    /// Counts `seconds` of sound that began `at`. Returns whether it follows what came before.
    fn count(&mut self, at: f64, seconds: f64) -> bool {
        let follows = self.missing(at).is_none();
        let end = self.0.filter(|_| follows);
        self.0 = Some(end.map_or(at, |end| end + (at - end) * 0.05) + seconds);
        end.is_some()
    }
    fn end(&self) -> f64 {
        self.0.unwrap_or_default()
    }
}

/// What the Mac plays, left and right, with its times.
struct Track {
    rate: f64,
    samples: VecDeque<[f32; 2]>,
    clock: Clock,
}
impl Track {
    fn new(rate: f64) -> Self {
        Self {
            rate,
            samples: VecDeque::new(),
            clock: Clock::default(),
        }
    }
    fn push(&mut self, samples: &[[f32; 2]], at: f64) {
        if !self.clock.count(at, samples.len() as f64 / self.rate) {
            self.samples.clear();
        }
        self.samples.extend(samples);
        let most = (KEPT * self.rate) as usize;
        self.samples
            .drain(..self.samples.len().saturating_sub(most));
    }
    /// Whether all that plays until `time` came.
    fn knows(&self, time: f64) -> bool {
        self.clock.end() >= time - 1e-9
    }
    /// Whether all that plays for `seconds` from `time` on is still there.
    fn holds(&self, time: f64, seconds: f64) -> bool {
        let begins = self.clock.end() - self.samples.len() as f64 / self.rate;
        self.knows(time + seconds) && time >= begins
    }
    /// `count` samples from `time` on at `rate`, left and right. What is not known is silent.
    fn at(&self, time: f64, count: usize, rate: f64) -> [Vec<f32>; 2] {
        let first = self.samples.len() as f64 - (self.clock.end() - time) * self.rate;
        let sample = |place: f64, side: usize| {
            let known = place >= 0.0 && place < self.samples.len() as f64;
            if known {
                self.samples[place as usize][side]
            } else {
                0.0
            }
        };
        [0, 1].map(|side| {
            (0..count)
                .map(|i| {
                    // Between two samples, so that clocks that drift apart never skip one.
                    let place = first + i as f64 * self.rate / rate;
                    let (whole, part) = (place.floor(), (place - place.floor()) as f32);
                    sample(whole, side) * (1.0 - part) + sample(whole + 1.0, side) * part
                })
                .collect()
        })
    }
}

/// When Conch itself spoke.
#[derive(Default)]
struct Own {
    speaks: bool,
    looked: f64,
    spans: VecDeque<(f64, f64)>,
}
impl Own {
    /// Conch speaks `now`, or not. What happened since the last look is not known, so it counts as
    /// speaking when one of the two looks says so.
    fn look(&mut self, speaks: bool, now: f64) {
        if speaks && !self.speaks {
            self.spans.push_back((self.looked, now));
        }
        if (speaks || self.speaks)
            && let Some((_, until)) = self.spans.back_mut()
        {
            *until = now;
        }
        (self.speaks, self.looked) = (speaks, now);
    }
    /// Forgets what ended before `time`, the time of the oldest sound that still waits.
    fn forget(&mut self, time: f64) {
        self.spans.retain(|(_, until)| until + TAIL > time);
    }
    /// When Conch began to say what the microphone can hear at `time`.
    fn since(&self, time: f64) -> Option<f64> {
        let heard = |(from, until): &&(f64, f64)| (*from..until + TAIL).contains(&time);
        self.spans.iter().find(heard).map(|(from, _)| *from)
    }
}

/// Whether the canceller takes a sound of this rate. Each piece needs a whole number of samples.
fn even(rate: f64) -> bool {
    rate % (1.0 / PIECE) == 0.0
}

/// The microphone without what the Mac plays.
pub struct Cleaner {
    /// The rate of the microphone, and the one of `heard`.
    given: f64,
    rate: f64,
    /// For a rate that the canceller does not take.
    evened: Option<Resampler>,
    plain: Resampler,
    heard: VecDeque<f32>,
    clock: Clock,
    own: Own,
    /// Until when the microphone before this one heard everything.
    from: Option<f64>,
    /// Where the sound goes on after a part that the microphone lost.
    lost: VecDeque<f64>,
    /// Whether something is missing in what `take` gave last.
    partial: bool,
    /// When the Mac last played a sound that came, and how many pieces of it the canceller had.
    sounded: f64,
    learned: usize,
    /// They keep what they learned about the room while nothing plays. The first is for the voice of
    /// the user. The second hides every rest of the sound of the Mac, for while Conch speaks.
    cancellers: Option<[AudioProcessing; 2]>,
    played: Option<Track>,
}
impl Cleaner {
    /// For a microphone that sends `given` samples each second. `until` is the time until which the
    /// one before it heard.
    pub fn new(given: f64, until: Option<f64>) -> Self {
        let rate = if even(given) { given } else { RATE as f64 };
        Self {
            given,
            rate,
            evened: (!even(given)).then(|| Resampler::new(given)),
            plain: Resampler::new(rate),
            heard: VecDeque::new(),
            clock: Clock(until),
            own: Own::default(),
            from: None,
            lost: VecDeque::new(),
            partial: false,
            sounded: f64::NEG_INFINITY,
            learned: 0,
            cancellers: None,
            played: None,
        }
    }
    /// For another microphone that takes over, once `rest` gave all that this one heard.
    pub fn follow(self, given: f64) -> Self {
        let until = self.until();
        Self {
            own: self.own,
            lost: self.lost,
            from: until,
            ..Self::new(given, until)
        }
    }
    /// From now on `play` gets what the Mac plays, at `rate`.
    pub fn start(&mut self, rate: f64) {
        self.played = Some(Track::new(rate));
        self.sounded = f64::NEG_INFINITY;
        self.cancellers
            .get_or_insert_with(|| [canceller(), strict_canceller()]);
    }
    /// From now on the microphone passes as it is.
    pub fn stop(&mut self) {
        self.played = None;
    }
    /// What the Mac played from `at` on, in seconds.
    pub fn play(&mut self, samples: &[[f32; 2]], at: f64) {
        if let Some(played) = &mut self.played {
            played.push(samples, at);
        }
    }
    /// What the microphone heard from `at` on, by the same clock.
    pub fn hear(&mut self, samples: &[f32], at: f64) {
        let (mut samples, mut at) = (samples, at);
        if let Some(from) = self.from {
            let known = ((from - at) * self.given).round().max(0.0) as usize;
            if known >= samples.len() {
                return;
            }
            samples = &samples[known..];
            at += known as f64 / self.given;
            self.from = None;
        }
        let missing = self.clock.missing(at);
        if missing.is_some() {
            self.lost.push_back(at);
        }
        match missing {
            Some(lost) if (0.0..LOST).contains(&lost) => {
                let silence = (lost * self.rate).round() as usize;
                self.heard.extend(std::iter::repeat_n(0.0, silence));
            }
            // The time of what waits is of no use now.
            Some(_) => self.heard.clear(),
            None => {}
        }
        self.clock.count(at, samples.len() as f64 / self.given);
        match &mut self.evened {
            Some(evened) => samples
                .iter()
                .for_each(|frame| evened.push(*frame, |sample| self.heard.push_back(sample))),
            None => self.heard.extend(samples),
        }
    }
    /// Tells whether Conch itself speaks `now`. What the microphone hears of that is silenced,
    /// unless the sound of the Mac surely came and the canceller knows the room. Conch would take
    /// its own voice for the user's.
    pub fn speaks(&mut self, speaks: bool, now: f64) {
        self.own.look(speaks, now);
    }
    /// The time until which `take` gave all that the microphone heard.
    pub fn until(&self) -> Option<f64> {
        Some(self.clock.0? - self.heard.len() as f64 / self.rate)
    }
    /// Gives all that waits, for when the microphone is turned off.
    pub fn rest(&mut self) -> Vec<f32> {
        self.next(0.0)
    }
    /// Whether what `take` gave last can lack words of the user: Conch itself spoke during it, or
    /// the microphone lost a part.
    pub fn partial(&self) -> bool {
        self.partial
    }
    /// The sound that is ready, at the rate of the recognizer.
    pub fn take(&mut self) -> Vec<f32> {
        self.next(PATIENCE)
    }
    fn next(&mut self, patience: f64) -> Vec<f32> {
        self.partial = false;
        let ready = self.give(patience);
        if let Some(until) = self.until().filter(|_| !ready.is_empty()) {
            let before = self.lost.len();
            self.lost.retain(|at| *at > until);
            self.partial |= self.lost.len() < before;
        }
        ready
    }
    /// The sound that waited for `patience`, or that what the Mac plays is known for.
    fn give(&mut self, patience: f64) -> Vec<f32> {
        let mut ready = vec![];
        let mut begun = self.until().unwrap_or_default();
        self.own.forget(begun);
        let (Some(played), Some(cancellers)) = (&self.played, &mut self.cancellers) else {
            for (i, frame) in self.heard.drain(..).enumerate() {
                let own = self.own.since(begun + i as f64 / self.rate).is_some();
                self.partial |= own;
                let frame = if own { 0.0 } else { frame };
                self.plain.push(frame, |sample| ready.push(sample));
            }
            return ready;
        };
        let length = |rate: f64| (rate * PIECE).round() as usize;
        let config = |rate: f64, sides| StreamConfig::new(rate as u32, sides);
        let (microphone, wanted) = (config(self.rate, 1), config(RATE as f64, 1));
        let playing = if even(played.rate) {
            played.rate
        } else {
            48_000.0
        };
        let sides = config(playing, 2);
        while self.heard.len() >= length(self.rate) {
            if !played.knows(begun + LEAD + PIECE) && self.clock.end() - begun < patience {
                break;
            }
            let known = played.holds(begun + LEAD, PIECE);
            let [left, right] = played.at(begun + LEAD, length(playing), playing);
            if known && left.iter().chain(&right).any(|sample| *sample != 0.0) {
                self.sounded = begun;
                self.learned += 1;
            }
            let sure = |since| known && self.sounded >= since && self.learned >= LEARNED;
            let own = self.own.since(begun);
            self.partial |= own.is_some();
            begun += PIECE;
            let heard: Vec<f32> = self.heard.drain(..length(self.rate)).collect();
            let silence = || vec![0.0; length(RATE as f64)];
            let [clean, strict] = cancellers.each_mut().map(|canceller| {
                let (mut one, mut other) = (left.clone(), right.clone());
                let mut cleaned = silence();
                canceller
                    .process_render_f32_with_config(
                        &[&left, &right],
                        &sides,
                        &sides,
                        &mut [&mut one, &mut other],
                    )
                    .and_then(|()| {
                        canceller.process_capture_f32_with_config(
                            &[&heard],
                            &microphone,
                            &wanted,
                            &mut [&mut cleaned],
                        )
                    })
                    .map(|()| cleaned)
            });
            match (own, clean, strict) {
                (None, Ok(clean), _) => ready.extend(clean),
                (Some(since), _, Ok(strict)) if sure(since) => ready.extend(strict),
                (Some(_), ..) => ready.extend(silence()),
                // A rate that the canceller does not take.
                (None, Err(_), _) => heard
                    .iter()
                    .for_each(|frame| self.plain.push(*frame, |sample| ready.push(sample))),
            }
        }
        ready
    }
}
/// For a recognizer. A call hides what is left of the echo, which also cuts into the voice while
/// both sound, and the recognizer then hears other words. This one subtracts the echo that it can
/// compute, for a longer time than a call needs, and leaves the rest.
fn canceller() -> AudioProcessing {
    /// How long the room answers, in pieces of 4 ms.
    const ROOM: usize = 70;
    /// How much louder than the voice the echo may be before it is hidden.
    const HIDDEN: f32 = 100.0;
    let mut tuning = EchoCanceller3Config::default();
    tuning.filter.refined.length_blocks = ROOM;
    tuning.filter.coarse.length_blocks = ROOM;
    let suppressor = &mut tuning.suppressor;
    for tuning in [
        &mut suppressor.normal_tuning,
        &mut suppressor.nearend_tuning,
    ] {
        for mask in [&mut tuning.mask_lf, &mut tuning.mask_hf] {
            mask.enr_transparent = HIDDEN;
            mask.enr_suppress = HIDDEN;
        }
    }
    built(tuning)
}
/// With the tuning for a call.
fn strict_canceller() -> AudioProcessing {
    built(EchoCanceller3Config::default())
}
fn built(tuning: EchoCanceller3Config) -> AudioProcessing {
    AudioProcessing::builder()
        .config(Config {
            echo_canceller: Some(EchoCanceller::default()),
            high_pass_filter: Some(HighPassFilter::default()),
            ..Default::default()
        })
        .echo_canceller3_config(tuning)
        .build()
}

#[cfg(test)]
#[path = "echo_tests.rs"]
mod tests;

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
const KEPT: f64 = 2.0;
/// The length of the pieces that the canceller takes, in seconds.
const PIECE: f64 = 0.01;

/// When the last sample that came was over. The times that macOS gives jump a little, so they only
/// pull at what the number of samples says.
#[derive(Default)]
struct Clock(Option<f64>);
impl Clock {
    /// Counts `seconds` of sound that began `at`. Returns whether it follows what came before.
    fn count(&mut self, at: f64, seconds: f64) -> bool {
        let follows = self.0.filter(|end| (at - end).abs() < JUMP);
        self.0 = Some(follows.map_or(at, |end| end + (at - end) * 0.05) + seconds);
        follows.is_some()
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
    /// `count` samples from `time` on, left and right. What is not known is silent.
    fn at(&self, time: f64, count: usize) -> [Vec<f32>; 2] {
        let first = self.samples.len() as f64 - (self.clock.end() - time) * self.rate;
        // Between two samples, so that clocks that drift apart never skip one.
        let (whole, part) = (first.floor(), first.fract().rem_euclid(1.0) as f32);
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
                .map(|i| whole + i as f64)
                .map(|at| sample(at, side) * (1.0 - part) + sample(at + 1.0, side) * part)
                .collect()
        })
    }
}

/// The microphone without what the Mac plays.
pub struct Cleaner {
    rate: f64,
    plain: Resampler,
    heard: VecDeque<f32>,
    clock: Clock,
    /// It keeps what it learned about the room while nothing plays.
    canceller: Option<AudioProcessing>,
    played: Option<Track>,
}
impl Cleaner {
    /// For a microphone that sends `rate` samples each second.
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            plain: Resampler::new(rate),
            heard: VecDeque::new(),
            clock: Clock::default(),
            canceller: None,
            played: None,
        }
    }
    /// From now on `play` gets what the Mac plays, at `rate`.
    pub fn start(&mut self, rate: f64) {
        self.played = Some(Track::new(rate));
        self.canceller.get_or_insert_with(canceller);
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
        self.clock.count(at, samples.len() as f64 / self.rate);
        self.heard.extend(samples);
    }
    /// The sound that is ready, at the rate of the recognizer.
    pub fn take(&mut self) -> Vec<f32> {
        let mut ready = vec![];
        let (Some(played), Some(canceller)) = (&self.played, &mut self.canceller) else {
            for frame in self.heard.drain(..) {
                self.plain.push(frame, |sample| ready.push(sample));
            }
            return ready;
        };
        let length = |rate: f64| (rate * PIECE).round() as usize;
        let config = |rate: f64, sides| StreamConfig::new(rate as u32, sides);
        let (microphone, wanted) = (config(self.rate, 1), config(RATE as f64, 1));
        let sides = config(played.rate, 2);
        while self.heard.len() >= length(self.rate) {
            let begun = self.clock.end() - self.heard.len() as f64 / self.rate;
            let until = begun + LEAD + PIECE;
            if !played.knows(until) && self.clock.end() - begun < PATIENCE {
                break;
            }
            let [left, right] = played.at(begun + LEAD, length(played.rate));
            let (mut one, mut other) = (left.clone(), right.clone());
            let heard: Vec<f32> = self.heard.drain(..length(self.rate)).collect();
            let mut cleaned = vec![0.0; length(RATE as f64)];
            let done = canceller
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
                });
            match done {
                Ok(()) => ready.extend(cleaned),
                // A rate that the canceller does not take.
                Err(_) => heard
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

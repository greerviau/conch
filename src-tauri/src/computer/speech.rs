//! Spoken answers: a neural voice that runs on this Mac in a process of its own, or the voice of
//! macOS.

#[cfg(target_os = "macos")]
mod synthesis;

use crate::inference::{Remote, fetch};
use crate::{lock::Locked, log};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering::SeqCst},
};
use std::time::{Duration, Instant};

/// The argument that makes Conch's program the process that computes speech.
pub const WORKER: &str = "--speech-worker";
/// The samples in a second of computed speech.
const RATE: u32 = 44_100;
/// How long the process stays running after an answer. It holds about 500 MB.
const REST: Duration = Duration::from_secs(120);
/// The longest wait for one part of an answer. The models can have to load first.
const PATIENCE: Duration = Duration::from_secs(30);
/// The longest part of an answer that is computed at once, in characters. The first part decides
/// how long the user waits for the voice.
const PART: usize = 160;
/// The longest answer that is spoken, in characters. The rest is on the widget.
const LONGEST: usize = 1200;
/// The voice that comes with macOS.
pub const SYSTEM: &str = "system";

/// How much work goes into the neural voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Fast,
    #[default]
    Balanced,
    Best,
}
impl Quality {
    /// How often the model refines the sound.
    fn steps(self) -> usize {
        match self {
            Self::Fast => 5,
            Self::Balanced => 8,
            Self::Best => 16,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Voice {
    pub id: &'static str,
    pub label: &'static str,
}
const fn voice(id: &'static str, label: &'static str) -> Voice {
    Voice { id, label }
}
/// The voices that computer use offers, the default first.
pub const VOICES: [Voice; 11] = [
    voice("F1", "Woman 1"),
    voice("F2", "Woman 2"),
    voice("F3", "Woman 3"),
    voice("F4", "Woman 4"),
    voice("F5", "Woman 5"),
    voice("M1", "Man 1"),
    voice("M2", "Man 2"),
    voice("M3", "Man 3"),
    voice("M4", "Man 4"),
    voice("M5", "Man 5"),
    voice(SYSTEM, "macOS voice"),
];

/// Supertonic 3 at a fixed revision.
macro_rules! base {
    () => {
        "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/"
    };
}
const fn file(name: &'static str, url: &'static str, sha256: &'static str, size: u64) -> Remote {
    Remote {
        name,
        url,
        sha256,
        size,
    }
}
const FILES: [Remote; 15] = [
    file(
        "duration_predictor.onnx",
        concat!(base!(), "onnx/duration_predictor.onnx"),
        "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db",
        3_700_147,
    ),
    file(
        "text_encoder.onnx",
        concat!(base!(), "onnx/text_encoder.onnx"),
        "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff",
        36_416_150,
    ),
    file(
        "vector_estimator.onnx",
        concat!(base!(), "onnx/vector_estimator.onnx"),
        "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c",
        256_534_781,
    ),
    file(
        "vocoder.onnx",
        concat!(base!(), "onnx/vocoder.onnx"),
        "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba",
        101_424_195,
    ),
    file(
        "unicode_indexer.json",
        concat!(base!(), "onnx/unicode_indexer.json"),
        "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f",
        277_676,
    ),
    file(
        "F1.json",
        concat!(base!(), "voice_styles/F1.json"),
        "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2",
        292_046,
    ),
    file(
        "F2.json",
        concat!(base!(), "voice_styles/F2.json"),
        "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6",
        292_423,
    ),
    file(
        "F3.json",
        concat!(base!(), "voice_styles/F3.json"),
        "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab",
        290_794,
    ),
    file(
        "F4.json",
        concat!(base!(), "voice_styles/F4.json"),
        "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b",
        291_808,
    ),
    file(
        "F5.json",
        concat!(base!(), "voice_styles/F5.json"),
        "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d",
        291_479,
    ),
    file(
        "M1.json",
        concat!(base!(), "voice_styles/M1.json"),
        "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b",
        291_748,
    ),
    file(
        "M2.json",
        concat!(base!(), "voice_styles/M2.json"),
        "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50",
        292_055,
    ),
    file(
        "M3.json",
        concat!(base!(), "voice_styles/M3.json"),
        "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b",
        290_198,
    ),
    file(
        "M4.json",
        concat!(base!(), "voice_styles/M4.json"),
        "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303",
        291_522,
    ),
    file(
        "M5.json",
        concat!(base!(), "voice_styles/M5.json"),
        "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2",
        291_469,
    ),
];
fn folder(data: &Path) -> PathBuf {
    data.join("speech")
}
/// Whether the neural voice is complete.
pub fn installed(data: &Path) -> bool {
    let folder = folder(data);
    let complete = |file: &Remote| {
        let found = std::fs::metadata(folder.join(file.name));
        found.is_ok_and(|found| found.len() == file.size)
    };
    FILES.iter().all(complete)
}
/// The size of the download in bytes.
pub fn size() -> u64 {
    FILES.iter().map(|file| file.size).sum()
}
/// Downloads what is missing of the neural voice.
pub fn install(data: &Path, progress: impl Fn(u64, u64)) -> Result<(), String> {
    let folder = folder(data);
    let mut before = 0;
    for file in &FILES {
        let have = std::fs::metadata(folder.join(file.name));
        if !have.is_ok_and(|have| have.len() == file.size) {
            fetch(&folder, file, "Voice", |done, _| {
                progress(before + done, size())
            })?;
        }
        before += file.size;
        progress(before, size());
    }
    Ok(())
}

/// The voice of an answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub voice: String,
    pub quality: Quality,
    /// The language of the profile, such as `en`, or `auto`.
    pub language: String,
}

/// The words of an answer as they are spoken: without marks of formatting, and with the name of
/// the site in place of a link.
fn plain(text: &str) -> String {
    let word = |word: &str| -> String {
        let bare = word.trim_start_matches(['(', '<', '[']);
        if bare.starts_with("http://") || bare.starts_with("https://") {
            let host = tauri::Url::parse(bare.trim_end_matches([')', '>', ']', '.', ',']))
                .ok()
                .and_then(|url| url.host_str().map(str::to_string));
            let host = host.unwrap_or_default();
            return host.trim_start_matches("www.").to_string();
        }
        word.chars()
            .filter_map(|c| match c {
                '*' | '`' | '#' | '\\' | '<' | '>' => None,
                '_' | '|' | '[' | ']' | '~' => Some(' '),
                '\u{2013}' | '\u{2014}' | '\u{2011}' => Some('-'),
                '\u{201c}' | '\u{201d}' => Some('"'),
                '\u{2018}' | '\u{2019}' => Some('\''),
                // Emoji and arrows have no sound.
                '\u{2190}'..='\u{21ff}' | '\u{2600}'..='\u{27bf}' | '\u{1f000}'..='\u{1faff}' => {
                    None
                }
                '\u{fe0f}' | '\u{200d}' => None,
                other => Some(other),
            })
            .collect()
    };
    let lines = text.lines().map(|line| {
        let words: Vec<_> = line.split_whitespace().map(word).collect();
        let words = words.join(" ");
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    });
    let mut plain = String::new();
    for line in lines.filter(|line| line.chars().any(char::is_alphanumeric)) {
        if !plain.is_empty() {
            // The end of a line is a pause.
            plain.push_str(if ended(&plain) { " " } else { ". " });
        }
        plain.push_str(line.trim_start_matches("- "));
    }
    if plain.chars().count() > LONGEST {
        let end = plain
            .char_indices()
            .nth(LONGEST)
            .map_or(plain.len(), |(at, _)| at);
        let end = plain[..end].rfind(". ").map_or(end, |at| at + 1);
        plain.truncate(end);
    }
    plain
}
fn ended(text: &str) -> bool {
    text.ends_with([
        '.', '!', '?', ':', ';', ',', '\u{3002}', '\u{ff01}', '\u{ff1f}', '\u{2026}',
    ])
}
/// Cuts `text` at the ends of sentences, and a long sentence at a comma or a space.
fn parts(text: &str) -> Vec<String> {
    let mut parts: Vec<String> = vec![];
    let mut rest = text.trim();
    while !rest.is_empty() {
        let limit = rest
            .char_indices()
            .nth(PART)
            .map_or(rest.len(), |(at, _)| at);
        let window = &rest[..limit];
        let after = |marks: &[char]| {
            let cut = |(at, mark): (usize, &str)| {
                let end = at + mark.len();
                let wide = !mark.is_ascii();
                // "2.5" and "e.g." go on after the mark.
                let next = rest[end..].chars().next();
                (wide || next.is_none_or(char::is_whitespace)).then_some(end)
            };
            window.match_indices(marks).filter_map(cut).next()
        };
        let sentence = after(&['.', '!', '?', '\u{3002}', '\u{ff01}', '\u{ff1f}']);
        let end = sentence.unwrap_or_else(|| {
            if limit == rest.len() {
                return limit;
            }
            let comma = window.rfind([',', ';', ':', '\u{3001}', '\u{ff0c}']);
            let comma = comma.map(|at| at + window[at..].chars().next().map_or(1, char::len_utf8));
            let space = window.rfind(char::is_whitespace);
            comma.or(space).filter(|end| *end > 0).unwrap_or(limit)
        });
        let part = rest[..end].trim();
        // A very short sentence sounds better with the one before it.
        match parts.last_mut() {
            Some(last) if part.chars().count() < 12 && last.chars().count() < PART => {
                last.push(' ');
                last.push_str(part);
            }
            _ => parts.push(part.to_string()),
        }
        rest = rest[end..].trim_start();
    }
    parts
}

/// Turns text into sound.
pub trait Synthesis: Send {
    /// Returns early, with an error, once the sound is no longer `wanted`.
    fn sound(
        &mut self,
        text: &str,
        style: &Style,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Vec<i16>, String>;
    /// Gets ready for text that is about to come.
    fn warm(&mut self) {}
    fn rest(&mut self) {}
}
/// Plays sound.
pub trait Output: Send {
    fn play(&mut self, samples: &[i16]);
    /// Speaks `text` with the voice of macOS.
    fn say(&mut self, text: &str, language: &str);
    fn playing(&mut self) -> bool;
    fn stop(&mut self);
}

#[derive(Serialize, Deserialize)]
struct Task {
    text: String,
    voice: String,
    language: String,
    steps: usize,
}
/// The process that computes the neural voice.
pub struct Neural {
    data: PathBuf,
    process: Option<Process>,
}
struct Process {
    child: Child,
    /// The texts, which a thread writes, because a process that hangs reads none.
    texts: Sender<String>,
    /// The sounds, which a thread reads, so that no wait for one is without an end.
    sounds: Receiver<std::io::Result<Vec<i16>>>,
    /// The sounds that were asked for and that nobody waits for any more.
    owed: usize,
    /// Since when the process owes the next sound.
    since: Option<Instant>,
}
impl Process {
    fn start(command: &mut Command) -> Option<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (mut input, mut output) = (child.stdin.take()?, child.stdout.take()?);
        let (texts, written) = channel::<String>();
        std::thread::spawn(move || {
            for text in written {
                if writeln!(input, "{text}")
                    .and_then(|_| input.flush())
                    .is_err()
                {
                    return;
                }
            }
        });
        let (send, sounds) = channel();
        std::thread::spawn(move || {
            loop {
                let sound = receive(&mut output);
                let ended = sound.is_err();
                if send.send(sound).is_err() || ended {
                    return;
                }
            }
        });
        Some(Self {
            child,
            texts,
            sounds,
            owed: 0,
            since: None,
        })
    }
    /// Takes note of a sound that has come.
    fn paid(&mut self) {
        self.owed -= 1;
        self.since = (self.owed > 0).then(Instant::now);
    }
    /// Returns nothing when the sound is no longer `wanted`.
    fn ask(
        &mut self,
        task: &str,
        wanted: &dyn Fn() -> bool,
        patience: Duration,
    ) -> Result<Option<Vec<i16>>, String> {
        let failed = |_| "The voice failed".to_string();
        while let Ok(sound) = self.sounds.try_recv() {
            sound.map_err(failed)?;
            self.paid();
        }
        let late = |since: Option<Instant>| since.is_some_and(|at| at.elapsed() >= patience);
        // Answers that were called off do not give a process that hangs more time.
        if late(self.since) {
            return Err("The voice does not answer".into());
        }
        self.texts
            .send(task.into())
            .map_err(|_| "The voice failed")?;
        self.owed += 1;
        self.since.get_or_insert_with(Instant::now);
        while wanted() {
            match self.sounds.recv_timeout(Duration::from_millis(20)) {
                Ok(sound) => {
                    self.paid();
                    let sound = sound.map_err(failed)?;
                    if self.owed > 0 {
                        continue;
                    }
                    if sound.is_empty() {
                        return Err("The voice failed".into());
                    }
                    return Ok(Some(sound));
                }
                Err(RecvTimeoutError::Timeout) if !late(self.since) => {}
                Err(_) => return Err("The voice does not answer".into()),
            }
        }
        Ok(None)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Neural {
    pub fn new(data: PathBuf) -> Self {
        let process = None;
        Self { data, process }
    }
    fn ensure(&mut self) -> Result<&mut Process, String> {
        if self.process.is_none() {
            let program = std::env::current_exe().ok();
            self.process = program.and_then(|program| {
                let mut command = Command::new(program);
                Process::start(command.arg(WORKER).arg(folder(&self.data)))
            });
        }
        self.process
            .as_mut()
            .ok_or_else(|| "The voice cannot start".into())
    }
}
impl Synthesis for Neural {
    fn sound(
        &mut self,
        text: &str,
        style: &Style,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Vec<i16>, String> {
        if !installed(&self.data) {
            return Err("The voice is not downloaded".into());
        }
        let task = Task {
            text: text.into(),
            voice: style.voice.clone(),
            language: style.language.clone(),
            steps: style.quality.steps(),
        };
        let task = serde_json::to_string(&task).unwrap_or_default();
        let sound = self.ensure()?.ask(&task, wanted, PATIENCE);
        if sound.is_err() {
            self.rest();
        }
        sound?.ok_or_else(|| "Nobody waits for this".into())
    }
    fn warm(&mut self) {
        if installed(&self.data) {
            let _ = self.ensure();
        }
    }
    fn rest(&mut self) {
        self.process = None;
    }
}
/// Reads one sound: the number of its samples, then the samples.
fn receive(from: &mut impl Read) -> std::io::Result<Vec<i16>> {
    let mut count = [0; 4];
    from.read_exact(&mut count)?;
    let count = u32::from_le_bytes(count) as usize;
    // A part that could not be computed has no samples.
    if count == 0 {
        return Ok(vec![]);
    }
    if count > RATE as usize * 120 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; count * 2];
    from.read_exact(&mut bytes)?;
    let samples = bytes.chunks_exact(2);
    Ok(samples.map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}
/// Runs as the process that computes speech, until its input ends.
pub fn worker(folder: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::io::BufRead;
        // The models load before the first text, so a process that was started early saves time.
        let mut engine = synthesis::Engine::load(folder).ok();
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let task = serde_json::from_str::<Task>(&line).ok();
            let sound = task.zip(engine.as_mut()).and_then(|(task, engine)| {
                engine
                    .sound(&task.text, &task.voice, &task.language, task.steps)
                    .ok()
            });
            // Nothing stands for a failure.
            let sound = sound.unwrap_or_default();
            let mut bytes = (sound.len() as u32).to_le_bytes().to_vec();
            bytes.extend(sound.iter().flat_map(|sample| sample.to_le_bytes()));
            if out.write_all(&bytes).and_then(|_| out.flush()).is_err() {
                return;
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = folder;
}

enum Order {
    Say(String, Style, u64),
    Warm,
}
/// Speaks answers, one at a time, in a thread of its own.
pub struct Speaker {
    orders: Mutex<Sender<Order>>,
    /// Every stop and every new answer makes a new number, which ends the one before.
    number: Arc<AtomicU64>,
}
impl Speaker {
    /// `speaking` is called with true when an answer begins and with false when it ends.
    pub fn start(
        mut synthesis: impl Synthesis + 'static,
        mut output: impl Output + 'static,
        speaking: impl Fn(bool) + Send + 'static,
    ) -> Self {
        let (send, orders) = channel();
        let number = Arc::new(AtomicU64::new(0));
        let latest = number.clone();
        std::thread::spawn(move || serve(&orders, &mut synthesis, &mut output, &latest, &speaking));
        Self {
            orders: Mutex::new(send),
            number,
        }
    }
    pub fn say(&self, text: &str, style: Style) {
        let text = plain(text);
        let number = self.number.fetch_add(1, SeqCst) + 1;
        if !text.is_empty() {
            let _ = self.orders.locked().send(Order::Say(text, style, number));
        }
    }
    pub fn stop(&self) {
        self.number.fetch_add(1, SeqCst);
    }
    /// Gets the neural voice ready for an answer that is about to come.
    pub fn warm(&self) {
        let _ = self.orders.locked().send(Order::Warm);
    }
}
fn serve(
    orders: &Receiver<Order>,
    synthesis: &mut dyn Synthesis,
    output: &mut dyn Output,
    latest: &AtomicU64,
    speaking: &dyn Fn(bool),
) {
    let mut used = false;
    loop {
        let wait = if used { REST } else { Duration::MAX };
        match orders.recv_timeout(wait) {
            Ok(Order::Say(text, style, number)) => {
                let current = || latest.load(SeqCst) == number;
                if !current() {
                    continue;
                }
                used = true;
                speaking(true);
                speak(&text, &style, synthesis, output, &current);
                speaking(false);
            }
            Ok(Order::Warm) => {
                used = true;
                synthesis.warm();
            }
            Err(RecvTimeoutError::Timeout) => {
                used = false;
                synthesis.rest();
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
/// Speaks `text` and returns when it is over or no longer `current`. The next part is computed
/// while one plays.
fn speak(
    text: &str,
    style: &Style,
    synthesis: &mut dyn Synthesis,
    output: &mut dyn Output,
    current: &(dyn Fn() -> bool + Sync),
) {
    let moment = Duration::from_millis(15);
    let play = |output: &mut dyn Output| {
        while current() && output.playing() {
            std::thread::sleep(moment);
        }
        if !current() {
            output.stop();
        }
    };
    let parts = parts(text);
    let mut rest = 0;
    if style.voice != SYSTEM {
        let (send, sounds) = sync_channel(1);
        std::thread::scope(|scope| {
            let parts = &parts;
            scope.spawn(move || {
                for part in parts {
                    let sound = synthesis.sound(part, style, current);
                    let failed = sound.is_err();
                    if !current() || send.send(sound).is_err() || failed {
                        return;
                    }
                }
            });
            while rest < parts.len() && current() {
                match sounds.recv_timeout(moment) {
                    Ok(Ok(sound)) => {
                        output.play(&sound);
                        play(output);
                        rest += 1;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(Err(error)) => {
                        if current() {
                            log::error("computer use", &error);
                        }
                        break;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // The other thread would wait for room in the channel.
            drop(sounds);
        });
    }
    if rest < parts.len() && current() {
        output.say(&parts[rest..].join(" "), &style.language);
        play(output);
    }
}

/// The speakers of this Mac.
#[derive(Default)]
pub struct Speakers;
#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        pub fn conch_sound_play(bytes: *const c_void, length: usize);
        pub fn conch_sound_say(text: *const c_char, language: *const c_char);
        pub fn conch_sound_playing() -> bool;
        pub fn conch_sound_stop();
    }
}
#[cfg(target_os = "macos")]
impl Output for Speakers {
    fn play(&mut self, samples: &[i16]) {
        let mut wav = vec![];
        let written = (|| {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::new(std::io::Cursor::new(&mut wav), spec)?;
            for sample in samples {
                writer.write_sample(*sample)?;
            }
            writer.finalize()
        })();
        if written.is_ok() {
            unsafe { native::conch_sound_play(wav.as_ptr().cast(), wav.len()) }
        }
    }
    fn say(&mut self, text: &str, language: &str) {
        let c = |text: &str| std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
        let (text, language) = (c(text), c(language));
        unsafe { native::conch_sound_say(text.as_ptr(), language.as_ptr()) }
    }
    fn playing(&mut self) -> bool {
        unsafe { native::conch_sound_playing() }
    }
    fn stop(&mut self) {
        unsafe { native::conch_sound_stop() }
    }
}
#[cfg(not(target_os = "macos"))]
impl Output for Speakers {
    fn play(&mut self, _: &[i16]) {}
    fn say(&mut self, _: &str, _: &str) {}
    fn playing(&mut self) -> bool {
        false
    }
    fn stop(&mut self) {}
}

#[cfg(test)]
#[path = "speech/tests.rs"]
mod tests;

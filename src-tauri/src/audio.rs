use crate::{lock::Locked, log};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
pub const MAX_SECONDS: usize = 180;
pub const RATE: u32 = 16_000;
/// Why a recording of less than a fifth of a second is refused.
pub const TOO_SHORT: &str = "Recording is too short; record again";
pub struct Captured {
    pub samples: Vec<f32>,
}
impl Captured {
    /// Only a failed chunk or Retry needs a WAV of the full recording.
    pub fn wav(&self) -> Result<Vec<u8>, String> {
        wav(&self.samples)
    }
}
fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|description| description.name().to_owned())
        .unwrap_or_default()
}
/// Names of the input devices the system offers, without duplicates.
pub fn input_names() -> Vec<String> {
    let mut names: Vec<String> = cpal::default_host()
        .input_devices()
        .map(|devices| devices.map(|device| device_name(&device)).collect())
        .unwrap_or_default();
    names.retain(|name| !name.is_empty());
    let mut seen = std::collections::HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
}
/// Index of the device `wanted` names. An empty or unplugged name yields
/// `None`, which means the system input.
fn pick_input(available: &[String], wanted: &str) -> Option<usize> {
    if wanted.is_empty() {
        return None;
    }
    available.iter().position(|name| name == wanted)
}
/// The device for `wanted`, and whether it is the device `wanted` asks for.
/// An empty or unplugged name yields the system input; only the unplugged
/// name yields `false`.
fn input_device(wanted: &str) -> Result<(cpal::Device, bool), String> {
    let host = cpal::default_host();
    if !wanted.is_empty() {
        let devices: Vec<cpal::Device> = host
            .input_devices()
            .map(|devices| devices.collect())
            .unwrap_or_default();
        let names: Vec<String> = devices.iter().map(device_name).collect();
        if let Some(index) = pick_input(&names, wanted) {
            let device = devices.into_iter().nth(index).expect("index from names");
            return Ok((device, true));
        }
    }
    host.default_input_device()
        .map(|device| (device, wanted.is_empty()))
        .ok_or_else(|| "No microphone is available".to_string())
}
fn system_input() -> Option<cpal::DeviceId> {
    cpal::default_host()
        .default_input_device()
        .and_then(|device| device.id().ok())
}
/// Whether the input stays open and paused between recordings. On macOS,
/// opening it took 250 ms to over a second, most of it spent finding a chosen
/// device among the inputs, and words spoken in that time were lost. A paused
/// stream starts again in under 100 ms, and the system shows the microphone
/// as off while it is paused. Other systems are untested with a paused
/// stream, so they open the input for each recording.
const KEEP: bool = cfg!(target_os = "macos");
/// The microphone input, kept open and paused between recordings where `KEEP` allows.
#[derive(Default)]
pub struct Microphone(Mutex<Slot>);
#[derive(Default)]
struct Slot {
    kept: Option<Open>,
    recording: bool,
}
/// An open input stream. Its callback feeds `sink` while a recording has one
/// installed and drops the audio otherwise.
struct Open {
    stream: cpal::Stream,
    sink: Arc<Mutex<Option<Sink>>>,
    failed: Arc<AtomicBool>,
    rate: f64,
    channels: usize,
    /// The Microphone setting the stream was opened for.
    wanted: String,
    /// The device, when the stream may be kept: it is the one `wanted` asks for.
    device: Option<cpal::DeviceId>,
}
impl Open {
    fn serves(&self, wanted: &str) -> bool {
        self.device.as_ref().is_some_and(|device| {
            let kept = KeptFor {
                wanted: self.wanted.clone(),
                device: device.clone(),
                failed: self.failed.load(Ordering::Relaxed),
            };
            reusable(&kept, wanted, system_input)
        })
    }
    /// Sends the audio to `buffer` from now on.
    fn listen(
        &self,
        buffer: &Arc<Mutex<Vec<f32>>>,
        level: &Arc<AtomicU32>,
        heard: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        *self.sink.locked() = Some(Sink {
            buffer: buffer.clone(),
            resampler: Resampler::new(self.rate),
            channels: self.channels,
            level: level.clone(),
            heard: heard.clone(),
        });
        self.stream
            .play()
            .map_err(|_| "Cannot start microphone; check system permission".into())
    }
}
impl Microphone {
    /// Opens the input for `wanted` and pauses it, so the next recording starts
    /// without opening it. Does nothing during a recording or when the kept
    /// stream already serves `wanted`.
    pub fn prepare(&self, wanted: &str) {
        if !KEEP {
            return;
        }
        let mut slot = self.0.locked();
        if slot.recording || slot.kept.as_ref().is_some_and(|open| open.serves(wanted)) {
            return;
        }
        slot.kept = None;
        match open(wanted) {
            Ok(open) if open.device.is_some() && open.stream.pause().is_ok() => {
                slot.kept = Some(open);
            }
            Ok(_) => (),
            Err(error) => log::warn("audio", &format!("Cannot prepare the microphone: {error}")),
        }
    }
    /// Starts sending the input for `wanted` to `buffer`, from the kept stream
    /// when it still serves `wanted`.
    fn start(
        &self,
        wanted: &str,
        buffer: &Arc<Mutex<Vec<f32>>>,
        level: &Arc<AtomicU32>,
        heard: &Arc<AtomicBool>,
    ) -> Result<Lease<'_>, String> {
        let started = Instant::now();
        let kept = {
            let mut slot = self.0.locked();
            slot.recording = true;
            slot.kept.take()
        };
        let mut lease = Lease {
            microphone: self,
            open: None,
            kept: false,
            wanted: wanted.into(),
            buffer: buffer.clone(),
            level: level.clone(),
            heard: heard.clone(),
        };
        let reused = kept
            .filter(|open| open.serves(wanted))
            .filter(|open| open.listen(buffer, level, heard).is_ok());
        match reused {
            Some(open) => {
                lease.open = Some(open);
                lease.kept = true;
            }
            None => lease.open_new()?,
        }
        log::info(
            "audio",
            &format!(
                "Microphone started in {} ms ({})",
                started.elapsed().as_millis(),
                if lease.kept { "kept open" } else { "opened" }
            ),
        );
        Ok(lease)
    }
}
/// A recording's use of the input. Dropping it keeps the stream, paused, for
/// the next recording where `KEEP` allows, and closes it otherwise.
struct Lease<'a> {
    microphone: &'a Microphone,
    open: Option<Open>,
    /// Whether `open` was kept from an earlier recording.
    kept: bool,
    wanted: String,
    buffer: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    heard: Arc<AtomicBool>,
}
impl Lease<'_> {
    /// Opens the input for the recording and sends its audio to the recording.
    fn open_new(&mut self) -> Result<(), String> {
        let open = open(&self.wanted)?;
        open.listen(&self.buffer, &self.level, &self.heard)?;
        self.open = Some(open);
        self.kept = false;
        Ok(())
    }
}
impl Input for Lease<'_> {
    fn failed(&self) -> bool {
        self.open
            .as_ref()
            .is_none_or(|open| open.failed.load(Ordering::Relaxed))
    }
    fn kept(&self) -> bool {
        self.kept
    }
    fn detach_if_silent(&mut self) -> bool {
        self.open
            .as_ref()
            .is_none_or(|open| detach_if_silent(&open.sink, &self.heard))
    }
    fn reopen(&mut self) -> Result<(), String> {
        // Closed, never kept: it sent no audio.
        if let Some(stale) = self.open.take() {
            let _ = stale.stream.pause();
        }
        let started = Instant::now();
        self.open_new()?;
        log::info(
            "audio",
            &format!(
                "Microphone opened again in {} ms",
                started.elapsed().as_millis()
            ),
        );
        Ok(())
    }
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut slot = self.microphone.0.locked();
        slot.recording = false;
        let Some(open) = self.open.take() else {
            return;
        };
        open.sink.locked().take();
        let paused = KEEP && open.stream.pause().is_ok();
        if slot.kept.is_none()
            && kept_after(
                paused,
                open.failed.load(Ordering::Relaxed),
                open.device.is_some(),
                self.heard.load(Ordering::Relaxed),
            )
        {
            slot.kept = Some(open);
        }
    }
}
/// Whether a stream a recording used is kept for the next one. `paused` is
/// false where `KEEP` does not allow it. One that did not pause would leave the microphone on between recordings, and one that
/// sent only silence may have stopped working, so the next recording opens
/// the input again.
fn kept_after(paused: bool, failed: bool, known_device: bool, heard: bool) -> bool {
    paused && !failed && known_device && heard
}
/// Opens the input for `wanted`. The stream may already be running.
fn open(wanted: &str) -> Result<Open, String> {
    let (device, exact) = input_device(wanted)?;
    let config = device
        .default_input_config()
        .map_err(|_| "Microphone permission or format is unavailable")?;
    let sink = Arc::new(Mutex::new(None));
    let failed = Arc::new(AtomicBool::new(false));
    let on_error = {
        let failed = failed.clone();
        move |_| failed.store(true, Ordering::Relaxed)
    };
    let stream_config = config.config();
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, &stream_config, sink.clone(), on_error),
        cpal::SampleFormat::I16 => build::<i16>(&device, &stream_config, sink.clone(), on_error),
        cpal::SampleFormat::U16 => build::<u16>(&device, &stream_config, sink.clone(), on_error),
        _ => Err("Microphone sample format is unsupported".into()),
    }?;
    Ok(Open {
        stream,
        sink,
        failed,
        rate: config.sample_rate() as f64,
        channels: config.channels() as usize,
        wanted: wanted.into(),
        device: if exact { device.id().ok() } else { None },
    })
}
/// Records until `stop` fires. `ready` runs when the first audio that is not
/// silence arrives: a Bluetooth headset sends silence for up to a second after
/// its microphone starts. `observe` sees the whole recording so far about
/// every 100 ms while the audio callback waits, so it must return quickly.
pub fn capture(
    microphone: &Microphone,
    wanted: &str,
    stop: mpsc::Receiver<bool>,
    ready: impl FnOnce(),
    level: Arc<AtomicU32>,
    mut observe: impl FnMut(&[f32]),
) -> Result<Option<Captured>, String> {
    let buffer = Arc::new(Mutex::new(Vec::<f32>::with_capacity(
        RATE as usize * MAX_SECONDS,
    )));
    let heard = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let mut lease = microphone.start(wanted, &buffer, &level, &heard)?;
    let keep = record(
        &stop,
        &mut lease,
        &heard,
        &buffer,
        PATIENCE,
        || {
            let waited = started.elapsed().as_millis();
            ready();
            log::info("audio", &format!("First audio after {waited} ms"));
        },
        &mut observe,
    )?;
    drop(lease);
    // A tap of the computer use shortcut ends before any audio can come.
    if !heard.load(Ordering::Relaxed) && started.elapsed() > Duration::from_millis(500) {
        log::warn("audio", "The microphone sent only silence");
    }
    if !keep {
        return Ok(None);
    }
    let mut buffer = buffer.locked();
    if buffer.len() < RATE as usize / 5 {
        return Err(TOO_SHORT.into());
    }
    Ok(Some(Captured {
        samples: std::mem::take(&mut *buffer),
    }))
}
/// The stream a recording reads, as `record` sees it.
trait Input {
    /// Whether the stream reported an error.
    fn failed(&self) -> bool;
    /// Whether the stream was kept from an earlier recording.
    fn kept(&self) -> bool;
    /// Stops sending the stream's audio to the recording unless its first
    /// audio has arrived, and returns whether it stopped. Audio cannot arrive
    /// between the check and the stop.
    fn detach_if_silent(&mut self) -> bool;
    /// Replaces a detached stream with a newly opened one.
    fn reopen(&mut self) -> Result<(), String>;
}
/// How long a recording waits for its first audio. A kept stream that sends
/// only silence for `kept` is opened again: after the Mac sleeps or a headset
/// reconnects, a kept stream can start without error and never send audio.
/// A newly opened stream that sends only silence for `opened` fails the
/// recording instead of leaving it starting.
#[derive(Clone, Copy)]
struct Patience {
    kept: Duration,
    opened: Duration,
}
/// A Bluetooth headset sends silence for up to 1.2 s after each start.
const PATIENCE: Patience = Patience {
    kept: Duration::from_secs(2),
    opened: Duration::from_secs(6),
};
const NO_AUDIO: &str = "The microphone sent no audio; check it and record again";
/// Waits for `stop`, showing `observe` the recording about every 100 ms, and
/// runs `ready` within a few milliseconds of `heard`. Returns whether to keep
/// the recording.
fn record(
    stop: &mpsc::Receiver<bool>,
    input: &mut impl Input,
    heard: &AtomicBool,
    buffer: &Mutex<Vec<f32>>,
    patience: Patience,
    ready: impl FnOnce(),
    mut observe: impl FnMut(&[f32]),
) -> Result<bool, String> {
    let mut ready = Some(ready);
    let start = Instant::now();
    // When the current stream started to wait for its first audio.
    let mut waiting = start;
    let mut observed: Option<Instant> = None;
    let keep = loop {
        if input.failed() {
            return Err("Microphone capture failed".into());
        }
        if start.elapsed().as_secs() >= MAX_SECONDS as u64 {
            break true;
        }
        if heard.load(Ordering::Relaxed)
            && let Some(ready) = ready.take()
        {
            ready();
        }
        if observed.is_none_or(|at| at.elapsed() >= Duration::from_millis(100)) {
            observe(&buffer.locked());
            observed = Some(Instant::now());
        }
        // Until the first audio, polls often so the indicator changes as it arrives.
        let wait = if ready.is_some() { 5 } else { 100 };
        match stop.recv_timeout(Duration::from_millis(wait)) {
            Ok(keep) => break keep,
            Err(mpsc::RecvTimeoutError::Disconnected) => break false,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        // Checked after the stop, so a released shortcut never opens the microphone again.
        let silent = waiting.elapsed();
        let limit = if input.kept() {
            patience.kept
        } else {
            patience.opened
        };
        if ready.is_some() && silent >= limit && input.detach_if_silent() {
            if input.kept() {
                log::warn(
                    "audio",
                    &format!(
                        "The kept microphone sent no audio in {} ms",
                        silent.as_millis()
                    ),
                );
            }
            // A stop sent since the wait ended still wins over opening it again or
            // failing; nothing runs between this check and either.
            match stop.try_recv() {
                Ok(keep) => break keep,
                Err(mpsc::TryRecvError::Disconnected) => break false,
                Err(mpsc::TryRecvError::Empty) => (),
            }
            if !input.kept() {
                return Err(NO_AUDIO.into());
            }
            input.reopen()?;
            waiting = Instant::now();
        }
    };
    // Audio can arrive between the last check and the stop.
    if heard.load(Ordering::Relaxed)
        && let Some(ready) = ready.take()
    {
        ready();
    }
    Ok(keep)
}
fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sink: Arc<Mutex<Option<Sink>>>,
    on_error: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |samples: &[T], _| deliver(&sink, samples),
            on_error,
            None,
        )
        .map_err(|_| "Cannot open microphone".into())
}
/// Where a recording's audio goes.
struct Sink {
    buffer: Arc<Mutex<Vec<f32>>>,
    resampler: Resampler,
    channels: usize,
    level: Arc<AtomicU32>,
    /// Set by the first audio that is not silence.
    heard: Arc<AtomicBool>,
}
/// Mixes `samples` to mono, resamples them into the recording's buffer, and
/// sets the level. Without a recording the audio is dropped.
fn deliver<T>(sink: &Mutex<Option<Sink>>, samples: &[T])
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    let mut sink = sink.locked();
    let Some(Sink {
        buffer,
        resampler,
        channels,
        level,
        heard,
    }) = sink.as_mut()
    else {
        return;
    };
    let mut out = buffer.locked();
    let mut peak = 0.0f32;
    for frame in samples.chunks_exact(*channels) {
        let mono = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / *channels as f32;
        resampler.push(mono, |sample| {
            if out.len() < RATE as usize * MAX_SECONDS {
                peak = peak.max(sample.abs());
                out.push(sample);
            }
        });
    }
    level.store((peak * 6.0).min(1.0).to_bits(), Ordering::Relaxed);
    if peak > 0.0 {
        heard.store(true, Ordering::Relaxed);
    }
}
/// Stops sending a stream's audio to the recording unless its first audio has
/// arrived, and returns whether it stopped. `deliver` sets `heard` while it
/// holds the sink, so no audio arrives between the check and the stop.
fn detach_if_silent(sink: &Mutex<Option<Sink>>, heard: &AtomicBool) -> bool {
    let mut sink = sink.locked();
    if heard.load(Ordering::Relaxed) {
        return false;
    }
    sink.take();
    true
}
/// Converts the microphone's mono frames at its own rate to samples at `RATE`.
pub struct Resampler {
    rate: f64,
    phase: f64,
    sum: f32,
    count: usize,
}
impl Resampler {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            phase: 0.0,
            sum: 0.0,
            count: 0,
        }
    }
    /// Takes one frame and passes each sample that is now due to `emit`: the mean
    /// of the frames since the last one. A microphone slower than `RATE` owes more
    /// than one sample for a frame, and the frame is repeated for each.
    pub fn push(&mut self, frame: f32, mut emit: impl FnMut(f32)) {
        self.sum += frame;
        self.count += 1;
        self.phase += RATE as f64;
        if self.phase >= self.rate {
            let sample = self.sum / self.count as f32;
            while self.phase >= self.rate {
                self.phase -= self.rate;
                emit(sample);
            }
            self.sum = 0.0;
            self.count = 0;
        }
    }
}
/// A kept stream, as `reusable` sees it.
struct KeptFor {
    wanted: String,
    device: cpal::DeviceId,
    failed: bool,
}
/// Whether a kept stream can record for the Microphone setting `wanted`. A
/// chosen device keeps its identity while connected; a disconnection fails
/// the stream. The system input can change at any time, so `system` is asked.
fn reusable(kept: &KeptFor, wanted: &str, system: impl FnOnce() -> Option<cpal::DeviceId>) -> bool {
    !kept.failed
        && kept.wanted == wanted
        && (!wanted.is_empty() || system().as_ref() == Some(&kept.device))
}
/// Whether the last 100 ms of one of our mono recordings is louder than
/// even the noisiest pause the chunker accepts. This never discards audio.
pub(crate) fn ends_loudly(wav: &[u8]) -> bool {
    const WINDOW: u32 = RATE / 10;
    let Ok(mut reader) = hound::WavReader::new(std::io::Cursor::new(wav)) else {
        return false;
    };
    if reader.duration() < WINDOW || reader.seek(reader.duration() - WINDOW).is_err() {
        return false;
    }
    let power: f32 = reader
        .samples::<i16>()
        .map_while(Result::ok)
        .map(|v| (v as f32 / i16::MAX as f32).powi(2))
        .sum();
    power > WINDOW as f32 * 0.03_f32.powi(2)
}
pub fn wav(samples: &[f32]) -> Result<Vec<u8>, String> {
    let mut cursor = std::io::Cursor::new(vec![]);
    {
        let mut writer = hound::WavWriter::new(
            &mut cursor,
            hound::WavSpec {
                channels: 1,
                sample_rate: RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(|_| "Cannot encode recording")?;
        // Batch the writes, including for the full recording kept for Retry.
        for block in samples.chunks(8192) {
            let mut pcm = writer.get_i16_writer(block.len() as u32);
            for sample in block {
                pcm.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
            }
            pcm.flush().map_err(|_| "Cannot encode recording")?;
        }
        writer.finalize().map_err(|_| "Cannot finish recording")?;
    }
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| (*n).into()).collect()
    }
    /// One second of a ramp from a microphone at `rate`, resampled.
    fn resampled(rate: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(rate as f64);
        let mut out = vec![];
        for frame in 0..rate {
            resampler.push(frame as f32 / rate as f32, |sample| out.push(sample));
        }
        out
    }
    #[test]
    fn one_second_from_any_microphone_rate_becomes_one_second_at_the_recognizer_rate() {
        for rate in [8_000, 11_025, 16_000, 22_050, 44_100, 48_000, 96_000] {
            let out = resampled(rate);
            assert!(
                out.len().abs_diff(RATE as usize) <= 1,
                "{rate} Hz gave {} samples",
                out.len()
            );
            // The ramp still rises from start to end, so no audio was dropped or reordered.
            assert!(out.windows(2).all(|pair| pair[0] <= pair[1]));
            assert!(out[0] < 0.01 && out[out.len() - 1] > 0.99);
        }
    }
    #[test]
    fn a_faster_microphone_is_averaged_down_exactly_as_before() {
        let mut resampler = Resampler::new(48_000.0);
        let mut out = vec![];
        for frame in [0.0, 0.3, 0.6, 1.0, 1.0, 1.0] {
            resampler.push(frame, |sample| out.push(sample));
        }
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.3).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6);
    }
    #[test]
    fn an_empty_choice_follows_the_system_input() {
        assert_eq!(pick_input(&names(&["Built-in", "USB"]), ""), None);
    }
    #[test]
    fn a_named_microphone_is_found_by_its_exact_name() {
        let available = names(&["Built-in", "USB", "USB 2"]);
        assert_eq!(pick_input(&available, "USB"), Some(1));
        assert_eq!(pick_input(&available, "USB 2"), Some(2));
    }
    #[test]
    fn an_unplugged_microphone_falls_back_to_the_system_input() {
        assert_eq!(pick_input(&names(&["Built-in"]), "USB"), None);
    }
    fn device(name: &str) -> cpal::DeviceId {
        cpal::DeviceId(cpal::default_host().id(), name.into())
    }
    fn kept(wanted: &str, name: &str) -> KeptFor {
        KeptFor {
            wanted: wanted.into(),
            device: device(name),
            failed: false,
        }
    }
    #[test]
    fn a_kept_chosen_microphone_serves_the_next_recording_without_finding_it_again() {
        let kept = kept("USB", "usb-uid");
        assert!(reusable(&kept, "USB", || panic!(
            "the system input is not asked"
        )));
        assert!(!reusable(&kept, "Built-in", || Some(device("usb-uid"))));
        assert!(!reusable(&kept, "", || Some(device("usb-uid"))));
    }
    #[test]
    fn a_kept_system_input_is_opened_again_after_the_system_switches_input() {
        let kept = kept("", "built-in-uid");
        assert!(reusable(&kept, "", || Some(device("built-in-uid"))));
        assert!(!reusable(&kept, "", || Some(device("usb-uid"))));
        assert!(!reusable(&kept, "", || None));
    }
    #[test]
    fn a_stream_kept_after_a_recording_must_be_paused_healthy_and_for_a_known_device() {
        assert!(kept_after(true, false, true, true));
        assert!(
            !kept_after(false, false, true, true),
            "a stream that did not pause would keep recording"
        );
        assert!(!kept_after(true, true, true, true));
        assert!(!kept_after(true, false, false, true));
    }
    #[test]
    fn a_stream_that_sent_only_silence_is_not_kept() {
        assert!(!kept_after(true, false, true, false));
    }
    #[test]
    fn a_stream_that_reported_an_error_is_never_reused() {
        let kept = KeptFor {
            failed: true,
            ..kept("USB", "usb-uid")
        };
        assert!(!reusable(&kept, "USB", || None));
    }
    #[test]
    fn a_recording_receives_mono_frames_and_audio_between_recordings_is_discarded() {
        let slot = Mutex::new(None);
        deliver(&slot, &[0.5f32, 0.5]);
        let buffer = Arc::new(Mutex::new(vec![]));
        let level = Arc::new(std::sync::atomic::AtomicU32::new(0));
        *slot.locked() = Some(Sink {
            buffer: buffer.clone(),
            resampler: Resampler::new(RATE as f64),
            channels: 2,
            level: level.clone(),
            heard: Arc::new(AtomicBool::new(false)),
        });
        deliver(&slot, &[0.2f32, 0.4, -0.1, -0.3]);
        let got = buffer.locked().clone();
        assert_eq!(got.len(), 2);
        assert!((got[0] - 0.3).abs() < 1e-6 && (got[1] + 0.2).abs() < 1e-6);
        let peak = f32::from_bits(level.load(std::sync::atomic::Ordering::Relaxed));
        assert!((peak - 1.0).abs() < 1e-6, "level {peak}");
    }
    #[test]
    fn silence_before_the_first_audio_is_not_heard() {
        let heard = Arc::new(AtomicBool::new(false));
        let slot = Mutex::new(Some(Sink {
            buffer: Arc::new(Mutex::new(vec![])),
            resampler: Resampler::new(RATE as f64),
            channels: 1,
            level: Arc::new(AtomicU32::new(0)),
            heard: heard.clone(),
        }));
        deliver(&slot, &[0.0f32; 160]);
        assert!(!heard.load(Ordering::Relaxed), "silence was taken as audio");
        deliver(&slot, &[0.001f32; 160]);
        assert!(heard.load(Ordering::Relaxed));
        deliver(&slot, &[0.0f32; 160]);
        assert!(
            heard.load(Ordering::Relaxed),
            "later silence undid the first audio"
        );
    }
    /// An input that never fails. Opening it again makes it a new stream, and
    /// with `hears_when_reopened` its first audio arrives at once.
    /// With `hears_when_detached`, the stream's first audio arrives just as the
    /// recording decides to stop listening to it.
    struct Fake {
        kept: bool,
        reopened: Arc<AtomicU32>,
        hears_when_reopened: Option<Arc<AtomicBool>>,
        hears_when_detached: Option<Arc<AtomicBool>>,
        /// Sends this stop as the recording decides to stop listening.
        stops_when_detached: Option<(mpsc::Sender<bool>, bool)>,
        /// Dropped as the recording decides to stop listening.
        disconnects_when_detached: Option<mpsc::Sender<bool>>,
    }
    impl Fake {
        fn new(kept: bool) -> Self {
            Self {
                kept,
                reopened: Arc::new(AtomicU32::new(0)),
                hears_when_reopened: None,
                hears_when_detached: None,
                stops_when_detached: None,
                disconnects_when_detached: None,
            }
        }
    }
    impl Input for Fake {
        fn failed(&self) -> bool {
            false
        }
        fn kept(&self) -> bool {
            self.kept
        }
        fn detach_if_silent(&mut self) -> bool {
            if let Some((stop, keep)) = self.stops_when_detached.take() {
                stop.send(keep).unwrap();
            }
            self.disconnects_when_detached.take();
            match self.hears_when_detached.take() {
                Some(heard) => {
                    heard.store(true, Ordering::Relaxed);
                    false
                }
                None => true,
            }
        }
        fn reopen(&mut self) -> Result<(), String> {
            self.kept = false;
            self.reopened.fetch_add(1, Ordering::SeqCst);
            if let Some(heard) = &self.hears_when_reopened {
                heard.store(true, Ordering::Relaxed);
            }
            Ok(())
        }
    }
    /// Patience long enough that no test that leaves it alone reaches it.
    const LONG: Patience = Patience {
        kept: Duration::from_secs(60),
        opened: Duration::from_secs(60),
    };
    const SHORT: Patience = Patience {
        kept: Duration::from_millis(100),
        opened: Duration::from_millis(300),
    };
    /// A `record` running on its own thread.
    struct Recording {
        stop: mpsc::Sender<bool>,
        /// Stands for the first audio arriving.
        heard: Arc<AtomicBool>,
        /// When `ready` ran.
        ready: Arc<Mutex<Option<Instant>>>,
        thread: std::thread::JoinHandle<Result<bool, String>>,
    }
    fn recording() -> Recording {
        let (stop, receive) = mpsc::channel();
        let heard = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(Mutex::new(None));
        let thread = {
            let (heard, ready) = (heard.clone(), ready.clone());
            std::thread::spawn(move || {
                record(
                    &receive,
                    &mut Fake::new(true),
                    &heard,
                    &Mutex::new(vec![]),
                    LONG,
                    || *ready.locked() = Some(Instant::now()),
                    |_| (),
                )
            })
        };
        Recording {
            stop,
            heard,
            ready,
            thread,
        }
    }
    #[test]
    fn a_recording_is_ready_only_once_the_first_audio_arrives() {
        let Recording {
            stop,
            heard,
            ready,
            thread,
        } = recording();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(*ready.locked(), None, "ready before any audio arrived");
        let arrived = Instant::now();
        heard.store(true, Ordering::Relaxed);
        while ready.locked().is_none() && arrived.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let at = ready.locked().expect("the first audio never made it ready");
        // The record thread polls every 5 ms; the margin absorbs a slow scheduler.
        assert!(
            at - arrived < Duration::from_millis(50),
            "ready {} ms after the first audio",
            (at - arrived).as_millis()
        );
        stop.send(true).unwrap();
        assert_eq!(thread.join().unwrap(), Ok(true));
    }
    #[test]
    fn audio_that_arrives_as_the_recording_stops_still_makes_it_ready() {
        let (stop, receive) = mpsc::channel();
        stop.send(true).unwrap();
        let heard = AtomicBool::new(false);
        let ready = std::cell::Cell::new(false);
        // The audio arrives after the check for it and before the stop is read.
        let kept = record(
            &receive,
            &mut Fake::new(true),
            &heard,
            &Mutex::new(vec![]),
            LONG,
            || ready.set(true),
            |_| heard.store(true, Ordering::Relaxed),
        );
        assert_eq!(kept, Ok(true));
        assert!(
            ready.get(),
            "the recording kept audio but never became ready"
        );
    }
    #[test]
    fn waiting_for_the_first_audio_still_observes_the_recording_only_every_100_ms() {
        let (stop, receive) = mpsc::channel();
        let observed = std::cell::Cell::new(0u128);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            stop.send(true).unwrap();
        });
        let started = Instant::now();
        let kept = record(
            &receive,
            &mut Fake::new(true),
            &AtomicBool::new(false),
            &Mutex::new(vec![]),
            LONG,
            || (),
            |_| observed.set(observed.get() + 1),
        );
        let elapsed = started.elapsed().as_millis();
        stopper.join().unwrap();
        assert_eq!(kept, Ok(true));
        assert!(
            (2..=elapsed / 100 + 1).contains(&observed.get()),
            "observed {} times in {elapsed} ms",
            observed.get()
        );
    }
    #[test]
    fn a_recording_stopped_before_any_audio_never_becomes_ready() {
        let Recording {
            stop,
            ready,
            thread,
            ..
        } = recording();
        std::thread::sleep(Duration::from_millis(50));
        stop.send(true).unwrap();
        assert_eq!(thread.join().unwrap(), Ok(true));
        assert_eq!(*ready.locked(), None);
    }
    #[test]
    fn a_kept_stream_that_sends_no_audio_is_opened_again_and_the_recording_continues() {
        let (stop, receive) = mpsc::channel();
        let heard = Arc::new(AtomicBool::new(false));
        let mut input = Fake::new(true);
        input.hears_when_reopened = Some(heard.clone());
        let reopened = input.reopened.clone();
        let ready = Arc::new(Mutex::new(None));
        let started = Instant::now();
        let thread = {
            let (heard, ready) = (heard.clone(), ready.clone());
            std::thread::spawn(move || {
                record(
                    &receive,
                    &mut input,
                    &heard,
                    &Mutex::new(vec![]),
                    SHORT,
                    || *ready.locked() = Some(Instant::now()),
                    |_| (),
                )
            })
        };
        while ready.locked().is_none() && started.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let at = ready
            .locked()
            .expect("the recording never became ready from the new stream");
        assert!(
            at - started >= SHORT.kept,
            "opened again before the wait ended"
        );
        assert_eq!(reopened.load(Ordering::SeqCst), 1);
        stop.send(true).unwrap();
        assert_eq!(thread.join().unwrap(), Ok(true));
    }
    #[test]
    fn a_new_stream_that_sends_no_audio_fails_the_recording_instead_of_starting_forever() {
        let (_stop, receive) = mpsc::channel();
        let mut input = Fake::new(false);
        let reopened = input.reopened.clone();
        let started = Instant::now();
        let result = record(
            &receive,
            &mut input,
            &AtomicBool::new(false),
            &Mutex::new(vec![]),
            SHORT,
            || panic!("no audio arrived"),
            |_| (),
        );
        assert_eq!(result, Err(NO_AUDIO.into()));
        assert!(started.elapsed() >= SHORT.opened);
        assert_eq!(reopened.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn a_kept_stream_reopened_without_audio_fails_after_the_new_stream_also_waits() {
        let (_stop, receive) = mpsc::channel();
        let mut input = Fake::new(true);
        let reopened = input.reopened.clone();
        let started = Instant::now();
        let result = record(
            &receive,
            &mut input,
            &AtomicBool::new(false),
            &Mutex::new(vec![]),
            SHORT,
            || panic!("no audio arrived"),
            |_| (),
        );
        assert_eq!(result, Err(NO_AUDIO.into()));
        assert!(started.elapsed() >= SHORT.kept + SHORT.opened);
        assert_eq!(reopened.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn a_stream_whose_audio_arrives_in_time_is_never_opened_again() {
        let (stop, receive) = mpsc::channel();
        let mut input = Fake::new(true);
        let reopened = input.reopened.clone();
        let heard = AtomicBool::new(true);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(SHORT.kept + SHORT.opened + Duration::from_millis(100));
            stop.send(true).unwrap();
        });
        let result = record(
            &receive,
            &mut input,
            &heard,
            &Mutex::new(vec![]),
            SHORT,
            || (),
            |_| (),
        );
        stopper.join().unwrap();
        assert_eq!(result, Ok(true));
        assert_eq!(reopened.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn audio_that_arrives_as_a_kept_stream_is_replaced_keeps_that_stream() {
        let (stop, receive) = mpsc::channel();
        let heard = Arc::new(AtomicBool::new(false));
        let mut input = Fake::new(true);
        input.hears_when_detached = Some(heard.clone());
        let reopened = input.reopened.clone();
        let ready = std::cell::Cell::new(false);
        let mut observed = 0;
        let result = record(
            &receive,
            &mut input,
            &heard,
            &Mutex::new(vec![]),
            SHORT,
            || ready.set(true),
            |_| {
                observed += 1;
                if observed == 3 {
                    stop.send(true).unwrap();
                }
            },
        );
        assert_eq!(result, Ok(true));
        assert!(ready.get(), "the audio that arrived never made it ready");
        assert_eq!(reopened.load(Ordering::SeqCst), 0);
    }
    /// Records with the stop already sent and a thread that next runs only
    /// after `late`, past the wait for the first audio.
    fn stopped_late(input: &mut Fake, late: Duration) -> Result<bool, String> {
        let (stop, receive) = mpsc::channel();
        stop.send(true).unwrap();
        record(
            &receive,
            input,
            &AtomicBool::new(false),
            &Mutex::new(vec![]),
            SHORT,
            || (),
            |_| std::thread::sleep(late),
        )
    }
    #[test]
    fn a_stop_sent_before_the_wait_ends_never_opens_the_microphone_again() {
        let mut input = Fake::new(true);
        let reopened = input.reopened.clone();
        let result = stopped_late(&mut input, SHORT.kept * 2);
        assert_eq!(result, Ok(true));
        assert_eq!(reopened.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn a_stop_sent_before_the_wait_ends_never_fails_the_recording() {
        let result = stopped_late(&mut Fake::new(false), SHORT.opened * 2);
        assert_eq!(result, Ok(true));
    }
    #[test]
    fn a_stop_sent_as_a_silent_stream_is_detached_ends_the_recording_without_opening_it_again() {
        for (kept, keep) in [(true, true), (true, false), (false, true), (false, false)] {
            let (stop, receive) = mpsc::channel();
            let mut input = Fake::new(kept);
            input.stops_when_detached = Some((stop, keep));
            let reopened = input.reopened.clone();
            let result = record(
                &receive,
                &mut input,
                &AtomicBool::new(false),
                &Mutex::new(vec![]),
                SHORT,
                || (),
                |_| (),
            );
            assert_eq!(result, Ok(keep), "kept {kept}, keep {keep}");
            assert_eq!(reopened.load(Ordering::SeqCst), 0, "kept {kept}");
        }
    }
    fn sink(heard: &Arc<AtomicBool>) -> Mutex<Option<Sink>> {
        Mutex::new(Some(Sink {
            buffer: Arc::new(Mutex::new(vec![])),
            resampler: Resampler::new(RATE as f64),
            channels: 1,
            level: Arc::new(AtomicU32::new(0)),
            heard: heard.clone(),
        }))
    }
    #[test]
    fn a_silent_stream_is_detached_and_one_that_was_heard_keeps_its_recording() {
        let heard = Arc::new(AtomicBool::new(false));
        let silent = sink(&heard);
        deliver(&silent, &[0.0f32; 160]);
        assert!(detach_if_silent(&silent, &heard));
        assert!(silent.locked().is_none(), "the silent stream still records");
        let heard = Arc::new(AtomicBool::new(false));
        let speaking = sink(&heard);
        deliver(&speaking, &[0.1f32; 160]);
        assert!(!detach_if_silent(&speaking, &heard));
        assert!(speaking.locked().is_some(), "the heard stream was detached");
    }
    #[test]
    fn a_recording_whose_stop_is_gone_as_a_silent_stream_is_detached_is_discarded() {
        for kept in [true, false] {
            let (stop, receive) = mpsc::channel();
            let mut input = Fake::new(kept);
            input.disconnects_when_detached = Some(stop);
            let reopened = input.reopened.clone();
            let result = record(
                &receive,
                &mut input,
                &AtomicBool::new(false),
                &Mutex::new(vec![]),
                SHORT,
                || (),
                |_| (),
            );
            assert_eq!(result, Ok(false), "kept {kept}");
            assert_eq!(reopened.load(Ordering::SeqCst), 0, "kept {kept}");
        }
    }
    #[test]
    fn wav_preserves_the_pcm_and_the_last_partial_block() {
        for count in [0, 1, 19_713] {
            let samples: Vec<_> = [-1.3, -0.75, 0.0, 0.42, 1.0, 2.0]
                .into_iter()
                .cycle()
                .take(count)
                .collect();
            let data = wav(&samples).unwrap();
            let mut reader = hound::WavReader::new(std::io::Cursor::new(data)).unwrap();
            assert_eq!(reader.spec().channels, 1);
            assert_eq!(reader.spec().sample_rate, RATE);
            assert_eq!(reader.spec().bits_per_sample, 16);
            assert!(
                reader.samples::<i16>().map(Result::unwrap).eq(samples
                    .iter()
                    .map(|sample| (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16))
            );
        }
    }
    #[test]
    fn retry_encodes_every_sample_even_after_the_tail_was_transcribed() {
        let mut chunker = crate::chunk::Chunker::default();
        let recording = Captured {
            samples: [
                vec![0.25; 9 * RATE as usize],
                vec![0.0; RATE as usize],
                vec![-0.5; RATE as usize],
            ]
            .concat(),
        };
        let first = chunker.poll(&recording.samples).unwrap();
        let tail = chunker.tail(&recording.samples).unwrap();
        assert_eq!(tail.start, first.end);
        assert_eq!(recording.wav().unwrap(), wav(&recording.samples).unwrap());
    }
}

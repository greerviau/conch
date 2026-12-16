//! The microphone in open mic. macOS takes what the Mac itself plays out of the sound, so Conch
//! neither hears its own voice nor a video.

use std::sync::mpsc::{Receiver, RecvTimeoutError};

/// Passes audio at the rate of the recognizer to `heard` until `stop`.
#[cfg(target_os = "macos")]
pub fn listen(
    device: &str,
    stop: &Receiver<bool>,
    mut heard: impl FnMut(&[f32]),
) -> Result<(), String> {
    use crate::{audio::Resampler, log};
    use std::time::{Duration, Instant};
    unsafe extern "C" {
        fn conch_ears_start(device: *const std::ffi::c_char, echo: bool) -> f64;
        fn conch_ears_read(samples: *mut f32, most: usize) -> usize;
        fn conch_ears_changed() -> bool;
        fn conch_ears_stop();
    }
    /// The longest wait for audio before the microphone is opened again.
    const SILENT: Duration = Duration::from_secs(3);
    const ATTEMPTS: usize = 4;
    let name = std::ffi::CString::new(device).map_err(|_| "The microphone is unavailable")?;
    let start = || {
        let cancelling = unsafe { conch_ears_start(name.as_ptr(), true) };
        if cancelling > 0.0 {
            return cancelling;
        }
        log::warn("audio", "Open mic runs without echo cancellation");
        unsafe { conch_ears_start(name.as_ptr(), false) }
    };
    let mut failures = 0;
    let mut samples = vec![0.0; 48_000];
    let mut result = Ok(());
    'open: while result.is_ok() {
        let rate = start();
        let mut resampler = Resampler::new(rate);
        let mut last = Instant::now();
        while rate > 0.0 && !unsafe { conch_ears_changed() } && last.elapsed() < SILENT {
            match stop.recv_timeout(Duration::from_millis(50)) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => break 'open,
            }
            let count = unsafe { conch_ears_read(samples.as_mut_ptr(), samples.len()) };
            if count > 0 {
                (last, failures) = (Instant::now(), 0);
                let mut audio = vec![];
                for frame in &samples[..count] {
                    resampler.push(*frame, |sample| audio.push(sample));
                }
                heard(&audio);
            }
        }
        // Another microphone was chosen, or this one was unplugged or went silent.
        unsafe { conch_ears_stop() };
        failures += 1;
        if failures >= ATTEMPTS {
            result = Err("The microphone stopped working. Turn it on again".into());
        } else if !matches!(
            stop.recv_timeout(Duration::from_millis(500)),
            Err(RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
    unsafe { conch_ears_stop() };
    result
}
#[cfg(not(target_os = "macos"))]
pub fn listen(_: &str, _: &Receiver<bool>, _: impl FnMut(&[f32])) -> Result<(), String> {
    Err("Open mic needs a Mac".into())
}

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
    use crate::{audio::Resampler, lock::Locked};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    unsafe extern "C" {
        fn conch_ears_start(device: *const std::ffi::c_char) -> f64;
        fn conch_ears_read(samples: *mut f32, most: usize) -> usize;
        fn conch_ears_changed() -> bool;
        fn conch_ears_resume() -> f64;
        fn conch_ears_stop();
    }
    /// The longest wait for audio before the microphone is opened again.
    const SILENT: Duration = Duration::from_secs(3);
    const ATTEMPTS: usize = 4;
    /// Who uses the one microphone that macOS code holds. The next one waits for the last to let
    /// go of it.
    static OWNER: Mutex<()> = Mutex::new(());
    let name = std::ffi::CString::new(device).map_err(|_| "The microphone is unavailable")?;
    let _owner = OWNER.locked();
    let mut worked = false;
    let mut failures = 0;
    let mut samples = vec![0.0; 48_000];
    let mut result = Ok(());
    'open: while result.is_ok() {
        let mut rate = unsafe { conch_ears_start(name.as_ptr()) };
        let mut resampler = Resampler::new(rate);
        let mut last = Instant::now();
        while rate > 0.0 && last.elapsed() < SILENT {
            match stop.recv_timeout(Duration::from_millis(50)) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => break 'open,
            }
            if unsafe { conch_ears_changed() } {
                let next = unsafe { conch_ears_resume() };
                if next != rate {
                    resampler = Resampler::new(next);
                }
                rate = next;
                continue;
            }
            let count = unsafe { conch_ears_read(samples.as_mut_ptr(), samples.len()) };
            if count > 0 {
                (last, failures, worked) = (Instant::now(), 0, true);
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
            // Without that, Conch would take its own voice or a video for the user's.
            result = Err(if worked {
                "The microphone stopped working. Press the shortcut to try again"
            } else {
                "macOS cannot take the sound of this Mac out of this microphone, so it cannot stay on. Choose another one in Settings"
            }
            .into());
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
    Err("Keep mic open needs a Mac".into())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// Opens each of the microphones in `CONCH_MICROPHONES`, separated by commas. An empty name is
    /// the one of macOS. Name at least one that macOS does not use now, because macOS stops that
    /// one once.
    #[test]
    #[ignore]
    fn every_microphone_stays_on() {
        let names = std::env::var("CONCH_MICROPHONES").unwrap();
        for name in names.split(',') {
            let (stop, stopped) = channel();
            let timer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(6));
                let _ = stop.send(true);
            });
            let mut heard = 0;
            let result = listen(name, &stopped, |samples| heard += samples.len());
            println!("{name}: {:.1} s of audio", heard as f32 / 16_000.0);
            assert_eq!(result, Ok(()), "{name}");
            assert!(heard > 3 * 16_000, "{name}: {heard}");
            timer.join().unwrap();
        }
    }
}

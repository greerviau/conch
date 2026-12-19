//! The microphone in open mic. Conch takes what the Mac itself plays out of the sound, so it hears
//! the user over a video and not its own voice. What the Mac plays stays as it is.

use super::listen::Heard;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long the sound of the Mac stays taken out after it stopped, for the pause between two
/// pieces and for what still echoes in the room.
const AFTER: Duration = Duration::from_secs(3);

/// Whether Conch listens to what the Mac plays. It does that only while something plays, because
/// macOS shows the user that it does.
#[derive(Default)]
struct Cleaning {
    /// When something last played.
    played: Option<Instant>,
}
impl Cleaning {
    /// `playing` is whether an app or Conch plays sound now.
    fn wanted(&mut self, playing: bool, now: Instant) -> bool {
        if playing {
            self.played = Some(now);
        }
        self.played.is_some_and(|played| now < played + AFTER)
    }
}

/// Whether Conch may hear what the Mac plays.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Allowed,
    Denied,
    /// macOS asks the user when Conch first listens.
    Unasked,
    /// This Mac cannot do it, or does not tell.
    Unknown,
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Access;
    use std::ffi::{CStr, c_char, c_void};

    unsafe extern "C" {
        fn conch_stream_microphone(name: *const c_char, rate: *mut f64) -> *mut c_void;
        fn conch_stream_mac(rate: *mut f64) -> *mut c_void;
        fn conch_stream_read(
            stream: *mut c_void,
            samples: *mut f32,
            most: usize,
            at: *mut f64,
        ) -> usize;
        fn conch_stream_changed(stream: *mut c_void) -> bool;
        fn conch_stream_close(stream: *mut c_void);
        fn conch_stream_now() -> f64;
        fn conch_sound_elsewhere() -> i32;
        fn conch_sound_access() -> i32;
        fn conch_sound_ask() -> bool;
        fn conch_open_sound_settings();
    }
    /// The sound of a device while it is open.
    pub struct Stream {
        handle: *mut c_void,
        pub rate: f64,
        samples: Vec<f32>,
    }
    impl Stream {
        /// The microphone with this name, or the one of macOS.
        pub fn microphone(name: &CStr) -> Option<Self> {
            Self::open(|rate| unsafe { conch_stream_microphone(name.as_ptr(), rate) })
        }
        /// What all apps play, left and right in turn.
        pub fn mac() -> Option<Self> {
            Self::open(|rate| unsafe { conch_stream_mac(rate) })
        }
        fn open(open: impl FnOnce(*mut f64) -> *mut c_void) -> Option<Self> {
            let mut rate = 0.0;
            let handle = open(&mut rate);
            (!handle.is_null()).then(|| Self {
                handle,
                rate,
                samples: vec![0.0; 32_768],
            })
        }
        /// The next piece, and the time when it began.
        pub fn read(&mut self) -> Option<(&[f32], f64)> {
            let (samples, mut at) = (&mut self.samples, 0.0);
            let most = samples.len();
            let count =
                unsafe { conch_stream_read(self.handle, samples.as_mut_ptr(), most, &mut at) };
            (count > 0).then(|| (&self.samples[..count], at))
        }
        /// Whether it has to be opened again.
        pub fn changed(&self) -> bool {
            unsafe { conch_stream_changed(self.handle) }
        }
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe { conch_stream_close(self.handle) }
        }
    }
    /// The time now, by the clock of the streams.
    pub fn now() -> f64 {
        unsafe { conch_stream_now() }
    }
    /// Whether an app other than Conch plays sound.
    pub fn sounding() -> bool {
        unsafe { conch_sound_elsewhere() > 0 }
    }
    pub fn access() -> Access {
        match unsafe { conch_sound_access() } {
            1 => Access::Allowed,
            0 => Access::Denied,
            -1 => Access::Unasked,
            _ => Access::Unknown,
        }
    }
    /// Lets the user decide whether Conch may hear what the Mac plays.
    pub fn ask() {
        // This only asks. Conch listens to the Mac when something plays.
        if access() != Access::Unasked || unsafe { !conch_sound_ask() } {
            unsafe { conch_open_sound_settings() }
        }
    }
}
#[cfg(target_os = "macos")]
pub use mac::{access, ask};
#[cfg(not(target_os = "macos"))]
pub fn access() -> Access {
    Access::Unknown
}
#[cfg(not(target_os = "macos"))]
pub fn ask() {}

/// Passes what the microphone hears to `heard` until `stop`. `speaking` tells whether Conch itself
/// spoke since the last time it was asked.
#[cfg(target_os = "macos")]
pub fn listen(
    device: &str,
    stop: &Receiver<bool>,
    speaking: impl Fn() -> bool,
    mut heard: impl FnMut(Heard),
) -> Result<(), String> {
    use super::echo::Cleaner;
    use crate::{lock::Locked, log};
    use mac::Stream;
    use std::sync::Mutex;
    /// The longest wait for audio before the microphone is opened again.
    const SILENT: Duration = Duration::from_secs(3);
    /// How often Conch looks whether something plays. A look costs a few milliseconds.
    const LOOK: Duration = Duration::from_millis(300);
    /// How long Conch waits after macOS did not let it hear what the Mac plays.
    const AGAIN: Duration = Duration::from_secs(10);
    const ATTEMPTS: usize = 4;
    /// Who uses the microphone. The next one waits for the last to let go of it.
    static OWNER: Mutex<()> = Mutex::new(());
    let name = std::ffi::CString::new(device).map_err(|_| "The microphone is unavailable")?;
    let _owner = OWNER.locked();
    let mut worked = false;
    let mut failures = 0;
    let mut result = Ok(());
    let (mut until, mut speaks) = (None, false);
    let mut give = |samples: Vec<f32>, cleaner: &Cleaner| {
        if let Some(until) = cleaner.until().filter(|_| !samples.is_empty()) {
            let ago = Duration::try_from_secs_f64(mac::now() - until).unwrap_or_default();
            heard(Heard {
                samples,
                until: Instant::now() - ago,
                partial: cleaner.partial(),
            });
        }
    };
    'open: while result.is_ok() {
        if let Some(mut microphone) = Stream::microphone(&name) {
            let mut cleaner = Cleaner::new(microphone.rate, until);
            let mut last = Instant::now();
            let (mut cleaning, mut looked) = (Cleaning::default(), None::<Instant>);
            let (mut playing, mut refused) = (None::<(Stream, Access)>, None::<Instant>);
            while last.elapsed() < SILENT {
                if looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
                    let now = Instant::now();
                    looked = Some(now);
                    if microphone.changed() {
                        break;
                    }
                    let access = access();
                    let wanted = cleaning.wanted(mac::sounding() || speaks, now)
                        && !matches!(access, Access::Denied);
                    // A yes of the user counts for what is opened after it.
                    let holds =
                        |(open, then): &(Stream, Access)| *then == access && !open.changed();
                    if playing.is_some() && !(wanted && playing.as_ref().is_some_and(holds)) {
                        playing = None;
                        cleaner.stop();
                    }
                    let rested = refused.is_none_or(|refused| refused.elapsed() >= AGAIN);
                    if wanted && playing.is_none() && rested {
                        playing = Stream::mac().map(|open| (open, access));
                        match &playing {
                            Some((open, _)) => cleaner.start(open.rate),
                            None => {
                                refused = Some(now);
                                log::warn("computer use", "Cannot hear what the Mac plays");
                            }
                        }
                    }
                }
                let wait = stop.recv_timeout(Duration::from_millis(50));
                let stopped = !matches!(wait, Err(RecvTimeoutError::Timeout));
                while let Some((samples, at)) = playing.as_mut().and_then(|(open, _)| open.read()) {
                    let (sides, _) = samples.as_chunks::<2>();
                    cleaner.play(sides, at);
                }
                while let Some((samples, at)) = microphone.read() {
                    (last, failures, worked) = (Instant::now(), 0, true);
                    cleaner.hear(samples, at);
                }
                speaks = speaking();
                cleaner.speaks(speaks, mac::now());
                if stopped {
                    // The end of a request can still wait.
                    give(cleaner.rest(), &cleaner);
                    break 'open;
                }
                let samples = cleaner.take();
                until = cleaner.until();
                give(samples, &cleaner);
            }
        }
        // Another microphone was chosen, or this one was unplugged or went silent.
        failures += 1;
        if failures >= ATTEMPTS {
            result = Err(if worked {
                "The microphone stopped working. Press the shortcut to try again"
            } else {
                "The microphone does not start. Choose another one in Settings"
            }
            .into());
        } else if !matches!(
            stop.recv_timeout(Duration::from_millis(500)),
            Err(RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
    result
}
#[cfg(not(target_os = "macos"))]
pub fn listen(
    _: &str,
    _: &Receiver<bool>,
    _: impl Fn() -> bool,
    _: impl FnMut(Heard),
) -> Result<(), String> {
    Err("Keep mic open needs a Mac".into())
}

#[cfg(test)]
mod cleaning {
    use super::*;

    #[test]
    fn conch_listens_to_the_mac_while_something_plays_and_for_a_while_after() {
        let start = Instant::now();
        let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut cleaning = Cleaning::default();
        assert!(!cleaning.wanted(false, at(0.0)), "nothing plays");
        assert!(cleaning.wanted(true, at(1.0)), "something plays");
        assert!(cleaning.wanted(false, at(1.0) + AFTER - Duration::from_millis(1)));
        assert!(!cleaning.wanted(false, at(1.0) + AFTER));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// Opens each of the microphones in `CONCH_MICROPHONES`, separated by commas. An empty name is
    /// the one of macOS.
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
            let result = listen(
                name,
                &stopped,
                || false,
                |piece| heard += piece.samples.len(),
            );
            println!("{name}: {:.1} s of audio", heard as f32 / 16_000.0);
            assert_eq!(result, Ok(()), "{name}");
            assert!(heard > 3 * 16_000, "{name}: {heard}");
            timer.join().unwrap();
        }
    }
}

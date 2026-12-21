//! The microphone in open mic. Conch takes what the Mac itself plays out of the sound, so it hears
//! the user over a video and not its own voice. What the Mac plays stays as it is.

use super::listen::Heard;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long the sound of the Mac stays taken out after it stopped, for the pause between two
/// pieces and for what still echoes in the room.
const AFTER: Duration = Duration::from_secs(3);
/// The longest wait for audio before the microphone is opened again.
const SILENT: Duration = Duration::from_secs(3);
/// How long Conch waits before it tries again what did not work: to hear what the Mac plays, or
/// another microphone.
const AGAIN: Duration = Duration::from_secs(10);

/// What sends sound while it is open.
trait Source {
    /// The next piece, and the time when it began.
    fn read(&mut self) -> Option<(&[f32], f64)>;
    /// Whether it has to be opened again.
    fn changed(&self) -> bool;
    /// Whether another microphone is the right one now.
    fn replaced(&self) -> bool;
}
/// The microphone to use instead of the one that is open. It has to prove that it works first, so
/// Conch never gives up one that hears the user.
struct Turn<S> {
    /// It, and when it last sent something.
    next: Option<(S, Instant)>,
    /// When one did not work.
    failed: Option<Instant>,
}
impl<S> Default for Turn<S> {
    fn default() -> Self {
        Self {
            next: None,
            failed: None,
        }
    }
}
impl<S: Source> Turn<S> {
    /// `wanted` is whether another microphone than the open one is the right one now.
    fn look(&mut self, wanted: bool, now: Instant, open: impl FnOnce() -> Option<S>) {
        let works = |(next, sent): &(S, Instant)| !next.changed() && now < *sent + SILENT;
        if self.next.as_ref().is_some_and(|next| !works(next)) {
            (self.next, self.failed) = (None, Some(now));
        }
        self.next.take_if(|(next, _)| next.replaced());
        if !wanted {
            *self = Self::default();
        } else if self.next.is_none() && self.failed.is_none_or(|failed| now >= failed + AGAIN) {
            // A headset can take seconds to open.
            let began = Instant::now();
            self.next = open().map(|next| (next, now + began.elapsed()));
            self.failed = self.next.is_none().then_some(now);
        }
    }
    /// The other microphone with the first piece in which it hears something, and the time of that.
    fn heard(&mut self, now: Instant) -> Option<(S, Vec<f32>, f64)> {
        let (mut next, mut sent) = self.next.take()?;
        while let Some((samples, at)) = next.read() {
            if samples.iter().any(|sample| *sample != 0.0) {
                let samples = samples.to_vec();
                return Some((next, samples, at));
            }
            sent = now;
        }
        self.next = Some((next, sent));
        None
    }
}

/// What follows from what plays now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// Whether Conch listens to what the Mac plays. It does that only while something plays,
    /// because macOS shows the user that it does.
    wanted: bool,
    /// Whether the microphone hears other apps, and the user does not let Conch take that out.
    echoes: bool,
}
/// When an app or Conch last played sound.
#[derive(Default)]
struct Cleaning {
    others: Option<Instant>,
    conch: Option<Instant>,
}
impl Cleaning {
    /// `others` and `conch` are whether another app and Conch itself play sound now.
    fn look(&mut self, others: bool, conch: bool, access: Access, now: Instant) -> Look {
        let recent = |plays: bool, last: &mut Option<Instant>| {
            if plays {
                *last = Some(now);
            }
            last.is_some_and(|last| now < last + AFTER)
        };
        let others = recent(others, &mut self.others);
        let conch = recent(conch, &mut self.conch);
        let denied = access == Access::Denied;
        Look {
            wanted: (others || conch) && !denied,
            echoes: others && denied,
        }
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
    use super::{Access, Source};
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
        fn conch_stream_replaced(stream: *mut c_void) -> bool;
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
    }
    impl Source for Stream {
        fn read(&mut self) -> Option<(&[f32], f64)> {
            let (samples, mut at) = (&mut self.samples, 0.0);
            let most = samples.len();
            let count =
                unsafe { conch_stream_read(self.handle, samples.as_mut_ptr(), most, &mut at) };
            (count > 0).then(|| (&self.samples[..count], at))
        }
        fn changed(&self) -> bool {
            unsafe { conch_stream_changed(self.handle) }
        }
        fn replaced(&self) -> bool {
            unsafe { conch_stream_replaced(self.handle) }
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
    /// How often Conch looks whether something plays. A look costs a few milliseconds.
    const LOOK: Duration = Duration::from_millis(300);
    const ATTEMPTS: usize = 5;
    /// Who uses the microphone. The next one waits for the last to let go of it.
    static OWNER: Mutex<()> = Mutex::new(());
    let name = std::ffi::CString::new(device).map_err(|_| "The microphone is unavailable")?;
    let _owner = OWNER.locked();
    let (mut worked, mut warned) = (false, false);
    let mut failures = 0;
    let mut result = Ok(());
    let (mut until, mut speaks) = (None, false);
    let mut give = |samples: Vec<f32>, cleaner: &Cleaner, echoes: bool| {
        if let Some(until) = cleaner.until().filter(|_| !samples.is_empty()) {
            let ago = Duration::try_from_secs_f64(mac::now() - until).unwrap_or_default();
            heard(Heard {
                samples,
                until: Instant::now() - ago,
                partial: cleaner.partial(),
                echoes,
            });
        }
    };
    'open: while result.is_ok() {
        if let Some(mut microphone) = Stream::microphone(&name) {
            let mut cleaner = Cleaner::new(microphone.rate, until);
            let mut last = Instant::now();
            let (mut cleaning, mut looked) = (Cleaning::default(), None::<Instant>);
            let mut echoes = false;
            let mut turn = Turn::default();
            let (mut playing, mut refused) = (None::<(Stream, Access)>, None::<Instant>);
            while last.elapsed() < SILENT {
                if looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
                    let now = Instant::now();
                    looked = Some(now);
                    if microphone.changed() {
                        // What it heard until now still counts.
                        while let Some((samples, at)) = microphone.read() {
                            cleaner.hear(samples, at);
                        }
                        let samples = cleaner.rest();
                        until = cleaner.until();
                        give(samples, &cleaner, echoes);
                        break;
                    }
                    turn.look(microphone.replaced(), now, || Stream::microphone(&name));
                    let access = access();
                    let look = cleaning.look(mac::sounding(), speaks, access, now);
                    let wanted = look.wanted;
                    if look.echoes && !warned {
                        warned = true;
                        let text = "Without System Audio Recording, the microphone also hears what other apps play";
                        log::warn("computer use", text);
                    }
                    echoes = look.echoes;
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
                    give(cleaner.rest(), &cleaner, echoes);
                    break 'open;
                }
                if let Some((next, samples, at)) = turn.heard(Instant::now()) {
                    log::info("computer use", "Turned to another microphone");
                    give(cleaner.rest(), &cleaner, echoes);
                    cleaner = cleaner.follow(next.rate);
                    if let Some((open, _)) = &playing {
                        cleaner.start(open.rate);
                    }
                    cleaner.speaks(speaks, mac::now());
                    cleaner.hear(&samples, at);
                    (microphone, last) = (next, Instant::now());
                }
                let samples = cleaner.take();
                until = cleaner.until();
                give(samples, &cleaner, echoes);
            }
        }
        // The microphone was unplugged or went silent.
        failures += 1;
        if failures >= ATTEMPTS {
            result = Err(if worked {
                "The microphone stopped working. Press the shortcut to try again"
            } else {
                "The microphone does not start. Choose another one in Settings"
            }
            .into());
        } else {
            // The first try comes at once, because the user can be speaking.
            let wait = Duration::from_millis(if failures == 1 { 0 } else { 500 });
            if !matches!(stop.recv_timeout(wait), Err(RecvTimeoutError::Timeout)) {
                break;
            }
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
mod turning {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    #[derive(Default)]
    struct Fake {
        pieces: VecDeque<(Vec<f32>, f64)>,
        now: Vec<f32>,
        gone: Rc<Cell<bool>>,
        replaced: bool,
    }
    impl Source for Fake {
        fn read(&mut self) -> Option<(&[f32], f64)> {
            let (samples, at) = self.pieces.pop_front()?;
            self.now = samples;
            Some((&self.now, at))
        }
        fn changed(&self) -> bool {
            self.gone.get()
        }
        fn replaced(&self) -> bool {
            self.replaced
        }
    }
    fn sends(pieces: &[(f32, f64)]) -> Option<Fake> {
        let pieces = pieces.iter().map(|(level, at)| (vec![*level; 4], *at));
        Some(Fake {
            pieces: pieces.collect(),
            ..Fake::default()
        })
    }
    fn after(start: Instant, seconds: f64) -> Instant {
        start + Duration::from_secs_f64(seconds)
    }

    #[test]
    fn conch_turns_to_the_other_microphone_only_when_it_hears_something() {
        let start = Instant::now();
        let mut turn = Turn::default();
        turn.look(false, start, || -> Option<Fake> {
            panic!("the right one is open")
        });
        turn.look(true, start, || sends(&[]));
        assert!(turn.heard(start).is_none(), "nothing came yet");
        // A headset sends silence before its microphone works, for however long.
        let mut now = start;
        for i in 0..5 {
            now = after(start, 2.0 * i as f64);
            turn.next
                .as_mut()
                .unwrap()
                .0
                .pieces
                .push_back((vec![0.0; 4], i as f64));
            assert!(turn.heard(now).is_none(), "{i}");
            turn.look(true, now, || panic!("it is open already"));
        }
        let next = &mut turn.next.as_mut().unwrap().0;
        next.pieces.extend([
            (vec![0.0; 4], 8.0),
            (vec![0.1; 4], 9.0),
            (vec![0.2; 4], 10.0),
        ]);
        let (mut next, samples, at) = turn.heard(now).unwrap();
        assert_eq!((samples, at), (vec![0.1; 4], 9.0));
        assert_eq!(next.read().unwrap().1, 10.0, "the rest is still in it");
        assert!(turn.next.is_none());
    }
    #[test]
    fn a_silent_microphone_makes_room_at_once_for_a_better_one() {
        let now = Instant::now();
        let mut turn = Turn::default();
        turn.look(true, now, || sends(&[(0.0, 1.0)]));
        assert!(turn.heard(now).is_none());
        turn.next.as_mut().unwrap().0.replaced = true;
        turn.look(true, now, || sends(&[(0.1, 2.0)]));
        assert_eq!(turn.heard(now).unwrap().2, 2.0);
    }
    #[test]
    fn a_microphone_that_does_not_work_is_tried_again_only_after_a_while() {
        let start = Instant::now();
        let opened = Cell::new(0);
        let gone = Rc::new(Cell::new(false));
        let mut turn = Turn::default();
        let mut look = |now, works: bool| {
            turn.look(true, after(start, now), || {
                opened.set(opened.get() + 1);
                gone.set(false);
                let gone = gone.clone();
                works.then(|| Fake {
                    gone,
                    ..Fake::default()
                })
            });
            (opened.get(), turn.next.is_some())
        };
        let (again, silent) = (AGAIN.as_secs_f64(), SILENT.as_secs_f64());
        assert_eq!(look(0.0, false), (1, false), "it does not start");
        assert_eq!(look(again - 0.1, true), (1, false));
        assert_eq!(look(again, true), (2, true));
        assert_eq!(look(again + silent - 0.1, true), (2, true));
        assert_eq!(
            look(again + silent + 0.1, true),
            (2, false),
            "it sends nothing"
        );
        let later = 2.0 * again + silent + 0.1;
        assert_eq!(look(later, true), (3, true));
        gone.set(true);
        assert_eq!(look(later + 0.1, true), (3, false), "it is unplugged again");
        assert_eq!(look(later + again + 0.1, true), (4, true));
        turn.look(false, after(start, later + again + 0.2), || {
            panic!("no other is wanted")
        });
        assert!(turn.next.is_none());
    }
}

#[cfg(test)]
mod cleaning {
    use super::*;

    #[test]
    fn conch_listens_to_the_mac_while_something_plays_and_for_a_while_after() {
        let start = Instant::now();
        let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut cleaning = Cleaning::default();
        let mut wanted = |others, conch, now| cleaning.look(others, conch, Access::Allowed, now);
        let (on, off) = (
            Look {
                wanted: true,
                echoes: false,
            },
            Look::default(),
        );
        assert_eq!(wanted(false, false, at(0.0)), off, "nothing plays");
        assert_eq!(wanted(true, false, at(1.0)), on, "something plays");
        let after = at(1.0) + AFTER;
        assert_eq!(wanted(false, false, after - Duration::from_millis(1)), on);
        assert_eq!(wanted(false, false, after), off);
        assert_eq!(wanted(false, true, after), on, "Conch speaks");
    }
    #[test]
    fn without_access_the_microphone_also_hears_what_other_apps_play() {
        let start = Instant::now();
        let look = |others, conch, access| Cleaning::default().look(others, conch, access, start);
        let echoes = Look {
            wanted: false,
            echoes: true,
        };
        assert_eq!(look(true, false, Access::Denied), echoes);
        assert_eq!(look(false, false, Access::Denied), Look::default());
        // Conch silences what the microphone hears of its own voice.
        assert_eq!(look(false, true, Access::Denied), Look::default());
        // macOS asks the user, or does not tell.
        for access in [Access::Allowed, Access::Unasked, Access::Unknown] {
            assert!(!look(true, false, access).echoes, "{access:?}");
        }
        // The pause between two pieces does not take the warning away for a moment.
        let mut cleaning = Cleaning::default();
        cleaning.look(true, false, Access::Denied, start);
        let paused = start + AFTER - Duration::from_millis(1);
        assert_eq!(cleaning.look(false, false, Access::Denied, paused), echoes);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_long, c_void};
    use std::ptr::null;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    unsafe extern "C" {
        fn conch_input_for(name: *const c_char) -> u32;
        fn CFDataCreate(from: *const c_void, bytes: *const u8, length: c_long) -> *const c_void;
        fn CFPropertyListCreateWithData(
            from: *const c_void,
            data: *const c_void,
            options: u64,
            format: *mut c_long,
            error: *mut *const c_void,
        ) -> *const c_void;
        fn CFStringGetCString(text: *const c_void, to: *mut c_char, size: c_long, code: u32) -> u8;
        fn CFRelease(object: *const c_void);
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const [u32; 3],
            size: u32,
            qualifier: *const c_void,
            length: *mut u32,
            value: *mut c_void,
        ) -> i32;
        fn AudioHardwareCreateAggregateDevice(description: *const c_void, device: *mut u32) -> i32;
        fn AudioHardwareDestroyAggregateDevice(device: u32) -> i32;
    }
    /// What macOS calls `device`, which stays the same when it is plugged in again.
    fn identifier(device: u32) -> String {
        let address = [
            u32::from_be_bytes(*b"uid "),
            u32::from_be_bytes(*b"glob"),
            0,
        ];
        let mut text = null::<c_void>();
        let mut length = size_of_val(&text) as u32;
        let mut name = [0; 512];
        unsafe {
            let value = (&raw mut text).cast();
            let read = AudioObjectGetPropertyData(device, &address, 0, null(), &mut length, value);
            assert_eq!(read, 0);
            assert_ne!(
                CFStringGetCString(text, name.as_mut_ptr(), 512, 0x0800_0100),
                0
            );
            CFRelease(text);
            CStr::from_ptr(name.as_ptr()).to_str().unwrap().into()
        }
    }
    /// A microphone with a `name` that only this process sees. Its sound would be the one of
    /// `device`, but nothing here listens to it.
    fn plug_in(name: &str, device: u32) -> u32 {
        let of = identifier(device)
            .replace('&', "&amp;")
            .replace('<', "&lt;");
        let list = format!(
            "<plist version=\"1.0\"><dict><key>name</key><string>{name}</string>\
             <key>uid</key><string>{name}</string><key>private</key><integer>1</integer>\
             <key>subdevices</key><array><dict><key>uid</key><string>{of}</string></dict></array>\
             </dict></plist>"
        );
        let mut made = 0;
        unsafe {
            let data = CFDataCreate(null(), list.as_ptr(), list.len() as c_long);
            let (format, error) = (std::ptr::null_mut(), std::ptr::null_mut());
            let description = CFPropertyListCreateWithData(null(), data, 0, format, error);
            assert!(!description.is_null());
            assert_eq!(
                AudioHardwareCreateAggregateDevice(description, &mut made),
                0
            );
            CFRelease(description);
            CFRelease(data);
        }
        made
    }
    /// Conch compares this with the microphone that is open. A Mac without a microphone has
    /// nothing to compare.
    #[test]
    fn the_chosen_microphone_is_the_one_to_open_as_soon_as_it_is_there() {
        let name = format!("Conch test {}", std::process::id());
        let chosen = CString::new(name.clone()).unwrap();
        let find = |name: &CStr| unsafe { conch_input_for(name.as_ptr()) };
        let system = find(c"");
        if system == 0 {
            return;
        }
        assert_eq!(find(&chosen), system, "it is not there yet");
        let device = plug_in(&name, system);
        // macOS lists a new device a moment later.
        let start = Instant::now();
        while find(&chosen) != device && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (found, other) = (find(&chosen), find(c""));
        assert_eq!(unsafe { AudioHardwareDestroyAggregateDevice(device) }, 0);
        assert_eq!((found, other), (device, system));
        let start = Instant::now();
        while find(&chosen) != system && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(find(&chosen), system, "it is gone again");
    }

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

//! A picture from a camera, for a question about what is in front of it.

use super::shot;
use regex::Regex;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// A picture for the assistant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Photo {
    /// A JPEG in base64.
    pub data: String,
    /// The camera that took it, and the others.
    pub name: String,
    pub others: Vec<String>,
}

/// How long a camera gets to adapt to the light, and to send anything at all.
const SETTLE: Duration = Duration::from_millis(800);
const WAIT: Duration = Duration::from_secs(6);

/// Asks macOS for the permission, which shows its question the first time.
pub fn ask() {
    native::ask();
}
/// Takes one picture with the camera whose name has `name` in it, or with the one that macOS
/// prefers. `go` tells whether the request still runs, and the camera goes off when it does not.
pub fn take(name: Option<&str>, go: &dyn Fn() -> bool) -> Result<Photo, String> {
    const OFF: &str = "the user stopped it or turned to something else";
    native::ask();
    // The user can be reading the question of macOS.
    while native::status() == native::UNDECIDED {
        if !go() {
            return Err(OFF.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if native::status() != native::ALLOWED {
        return Err("macOS does not let Conch use the camera. The user can allow it in System Settings, under Camera in Privacy & Security".into());
    }
    // The setting can have changed since the question.
    if !go() {
        return Err(OFF.into());
    }
    let mut names = native::names();
    let chosen = pick(&names, name)?;
    let name = names.remove(chosen);
    let camera = native::Camera::open(&name).ok_or("the camera did not start")?;
    let start = Instant::now();
    loop {
        if !go() {
            return Err(OFF.into());
        }
        if let Some(data) = camera.picture(SETTLE) {
            return Ok(Photo {
                data,
                name,
                others: names,
            });
        }
        if start.elapsed() > WAIT {
            return Err("the camera sent no picture. Another app can be using it".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}
/// The place of the camera that `name` means, or the first one.
fn pick(names: &[String], name: Option<&str>) -> Result<usize, String> {
    if names.is_empty() {
        return Err("there is no camera that works now".into());
    }
    let Some(name) = name.map(str::to_lowercase) else {
        return Ok(0);
    };
    let found = names
        .iter()
        .position(|it| it.to_lowercase().contains(&name));
    found.ok_or_else(|| format!("there is only: {}", names.join(", ")))
}
/// Words to use a camera, also in the other languages of `safety.rs`, and for what only one sees.
/// Other words can come after them that make it something else, such as "camera settings".
static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:use|open|start|turn on|switch on|activate|through|with|from|via|on|in|into)",
        r" (?:\w+ ){0,3}(?:web ?cam|camera)",
        r"(?:$|[.,;:!?]| (?:and|to|please|so|then|for|now|tell|what|who)\b)",
        r"|\b(?:durch|mit|\u{f6}ffne|benutze|ouvre|utilise|avec|abre|usa|con|pela|com|abra|apri|met|door|gebruik)",
        r" (?:\w+ ){0,2}(?:kamera|webcam|cam\u{e9}ra|c\u{e1}mara|c\u{e2}m[ae]ra|(?:foto|tele)?camera)\b",
        r"|\b(?:look at|see) me\b|\bdo i look(?:$|[.,;:!?]| (?:ok|okay|good|fine|like|today|now|in)\b)",
        r"|\bam i (?:holding|wearing)(?:$|[.,;:!?]| (?:now|here|today|up)\b)",
        r"|\bin my hands?\b|\b(?:behind|in front of) me\b|\b(?:picture|photo) of me\b",
    ))
    .unwrap()
});
/// Whether the user's words ask Conch to see something through a camera.
pub fn wanted(request: &str) -> bool {
    shot::asks(&WORDS, request)
}

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::time::Duration;
    pub const UNDECIDED: i32 = 0;
    pub const ALLOWED: i32 = 3;
    unsafe extern "C" {
        fn conch_camera_status() -> i32;
        fn conch_camera_ask();
        fn conch_camera_names(names: *mut c_char, size: usize);
        fn conch_camera_open(name: *const c_char) -> *mut c_void;
        fn conch_camera_picture(camera: *mut c_void, settle: f64) -> *mut c_char;
        fn conch_camera_close(camera: *mut c_void);
        fn free(memory: *mut c_void);
    }
    pub fn status() -> i32 {
        unsafe { conch_camera_status() }
    }
    pub fn ask() {
        unsafe { conch_camera_ask() }
    }
    pub fn names() -> Vec<String> {
        let mut names = vec![0; 4096];
        unsafe { conch_camera_names(names.as_mut_ptr(), names.len()) };
        let names = unsafe { CStr::from_ptr(names.as_ptr()) }.to_string_lossy();
        names.lines().map(str::to_string).collect()
    }
    /// A camera that is on until this goes away.
    pub struct Camera(*mut c_void);
    impl Camera {
        pub fn open(name: &str) -> Option<Self> {
            let name = CString::new(name).ok()?;
            let camera = unsafe { conch_camera_open(name.as_ptr()) };
            (!camera.is_null()).then_some(Self(camera))
        }
        pub fn picture(&self, settle: Duration) -> Option<String> {
            let text = unsafe { conch_camera_picture(self.0, settle.as_secs_f64()) };
            if text.is_null() {
                return None;
            }
            let copy = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            unsafe { free(text.cast()) };
            Some(copy)
        }
    }
    impl Drop for Camera {
        fn drop(&mut self) {
            unsafe { conch_camera_close(self.0) }
        }
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use std::time::Duration;
    pub const UNDECIDED: i32 = 0;
    pub const ALLOWED: i32 = 3;
    pub fn status() -> i32 {
        1
    }
    pub fn ask() {}
    pub fn names() -> Vec<String> {
        vec![]
    }
    pub struct Camera;
    impl Camera {
        pub fn open(_: &str) -> Option<Self> {
            None
        }
        pub fn picture(&self, _: Duration) -> Option<String> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_is_found_by_a_part_of_its_name() {
        let names = ["Desk Cam C920", "Phone"].map(str::to_string);
        assert_eq!(pick(&names, None), Ok(0));
        assert_eq!(pick(&names, Some("phone")), Ok(1));
        assert!(pick(&names, Some("Lid")).unwrap_err().contains("Desk Cam"));
        assert!(pick(&[], None).unwrap_err().contains("no camera"));
    }
    #[test]
    fn only_words_for_what_a_camera_sees_ask_for_it() {
        for request in [
            "open my webcam and tell me what you see",
            "look through the camera",
            "What am I holding?",
            "how do I look",
            "can you see me",
            "what is behind me",
            "Was siehst du durch die Kamera",
            "use the webcam please",
            "How do I look today?",
            "can you see what I have here? Turn on the camera",
        ] {
            assert!(wanted(request), "{request}");
        }
        for request in [
            "what do you see in this window",
            "summarize this mail",
            "don't use the camera, just tell me the time",
            "look at this chart",
            "How do I look up my IP address?",
            "Summarize these camera reviews",
            "open the camera settings",
            "compare the cameras on this page",
            "I am holding a meeting on Friday, add it",
        ] {
            assert!(!wanted(request), "{request}");
        }
    }
}

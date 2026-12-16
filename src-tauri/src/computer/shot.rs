//! Pictures of a window or the screen that the user asks for.

use super::agent::{Shot, time};
use super::marks;
use super::safety::{Frame, Rules};
use crate::app::AppState;
use crate::lock::Locked;
use regex::Regex;
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::channel;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Words for a screenshot, also in the other languages of `safety.rs`.
static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\bscreen ?(?:shot|grab|capture)|\bsnapshot|\bbildschirmfoto",
        r"|\bcapture d['\u{2019}]\u{e9}cran|\bcaptura de (?:pantalla|ecr\u{e3}|tela)",
        r"|\bschermata|\bschermafbeelding",
    ))
    .unwrap()
});
/// Whether the user asks for a screenshot, so what is drawn can be what they want in it.
pub fn wanted(request: &str) -> bool {
    WORDS.is_match(request)
}

/// How long the main thread gets.
const WAIT: Duration = Duration::from_secs(5);
/// How long macOS takes to show the screen without the widget.
const BLINK: Duration = Duration::from_millis(120);
/// How long a drawing takes until it is whole.
const DRAWN: Duration = Duration::from_millis(1500);

/// A folder that only the user can read and that goes away with it.
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("conch-{}", uuid::Uuid::new_v4()));
        let mut folder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        let made = folder.create(&path);
        made.map_err(|_| "there is no place for the picture")?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
/// Hides the widget, answers, and unless `marks` the drawings, until it goes away.
struct Veil(AppHandle);
impl Veil {
    fn new(app: &AppHandle, marks: bool) -> Result<Self, String> {
        let veil = Self(app.clone());
        on_main(app, move || native::veil(true, marks))?;
        std::thread::sleep(if marks { DRAWN } else { BLINK });
        Ok(veil)
    }
}
impl Drop for Veil {
    fn drop(&mut self) {
        let _ = self.0.run_on_main_thread(|| native::veil(false, false));
    }
}
fn on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (done, wait) = channel();
    let _ = app.run_on_main_thread(move || drop(done.send(work())));
    let busy = |_| "Conch is busy".to_string();
    wait.recv_timeout(WAIT).map_err(busy)
}

/// Why there is no picture of the whole screen while `app`, which is blocked, shows on it.
pub fn in_view(app: &str) -> String {
    format!("{app} is on the screen, and the user blocked it. They can minimize it")
}
/// Takes a picture with `capture`, which writes it into a file, and puts it where the user wants
/// it. Returns where that is. `go` tells whether the request still runs.
pub fn take(
    app: &AppHandle,
    shot: &Shot,
    capture: &mut dyn FnMut(&Path) -> Result<(), String>,
    go: &dyn Fn() -> bool,
) -> Result<String, String> {
    let scratch = Scratch::new()?;
    let file = scratch.0.join("picture.png");
    if let Some(window) = &shot.window {
        capture(&file)?;
        let over = if shot.marks {
            marks::over(app, window.id)
        } else {
            vec![]
        };
        if !over.is_empty() {
            let (file, bounds) = (file.clone(), window.bounds);
            if !on_main(app, move || native::add(&file, &bounds, &over))? {
                return Err("the drawings could not be added".into());
            }
        }
    } else {
        // Something of a blocked app can show without being a window that Conch works in, such as
        // what hangs from the menu bar, and it can come while the picture is taken.
        let clear = || {
            let state = app.state::<AppState>();
            let rules = state.inner.locked().settings.computer_use.rules();
            let found = blocked(native::seen(), &rules);
            found.map_or(Ok(()), |name| Err(in_view(&name)))
        };
        clear()?;
        let veil = Veil::new(app, shot.marks)?;
        let taken = capture(&file);
        drop(veil);
        taken?;
        clear()?;
    }
    if !go() {
        return Err("the user stopped it".into());
    }
    if !native::copy(&file) {
        return Err("the clipboard did not take the picture".into());
    }
    let mut told = "copied to the clipboard".to_string();
    if shot.file {
        let folder = native::folder().or_else(desktop);
        let saved = folder
            .ok_or(())
            .and_then(|folder| save(&file, &folder, &name()).map_err(|_| ()));
        told.push_str(&match saved {
            Ok(path) => format!(" and saved as {}", path.display()),
            Err(()) => ", but macOS did not let Conch save it as a file".into(),
        });
    }
    Ok(told)
}
fn blocked(seen: Vec<String>, rules: &Rules) -> Option<String> {
    seen.into_iter().find(|name| rules.blocked(name))
}
fn desktop() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join("Desktop"))
}
fn name() -> String {
    let when = time(c" %Y-%m-%d at %H.%M.%S").unwrap_or_default();
    format!("Conch screenshot{when}")
}
/// Copies `file` into `folder` under `name`, or with a number when there is such a file.
fn save(file: &Path, folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    for number in 1..100 {
        let again = if number > 1 {
            format!(" {number}")
        } else {
            String::new()
        };
        let path = folder.join(format!("{name}{again}.png"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
            Ok(mut new) => {
                std::io::copy(&mut File::open(file)?, &mut new)?;
                return Ok(path);
            }
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(target_os = "macos")]
mod native {
    use super::{Frame, Path, PathBuf};
    use std::ffi::{CStr, CString, c_char, c_int};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn conch_veil(on: bool, marks: bool);
        fn conch_seen(names: *mut c_char, size: usize);
        fn conch_shot_add(
            file: *const c_char,
            bounds: *const f64,
            sheets: *const u64,
            count: c_int,
        ) -> bool;
        fn conch_shot_copy(file: *const c_char) -> bool;
        fn conch_shot_folder(path: *mut c_char, size: usize) -> bool;
    }
    fn path(file: &Path) -> CString {
        CString::new(file.as_os_str().as_bytes()).unwrap_or_default()
    }
    pub fn veil(on: bool, marks: bool) {
        unsafe { conch_veil(on, marks) }
    }
    /// The apps with anything on the main screen.
    pub fn seen() -> Vec<String> {
        let mut names = vec![0; 16384];
        unsafe { conch_seen(names.as_mut_ptr(), names.len()) };
        let names = unsafe { CStr::from_ptr(names.as_ptr()) }.to_string_lossy();
        names.lines().map(str::to_string).collect()
    }
    /// Adds drawings to the picture of a window that is at `bounds`.
    pub fn add(file: &Path, bounds: &Frame, sheets: &[u64]) -> bool {
        let bounds = [bounds.x, bounds.y, bounds.width, bounds.height];
        let count = c_int::try_from(sheets.len()).unwrap_or(0);
        unsafe { conch_shot_add(path(file).as_ptr(), bounds.as_ptr(), sheets.as_ptr(), count) }
    }
    pub fn copy(file: &Path) -> bool {
        unsafe { conch_shot_copy(path(file).as_ptr()) }
    }
    /// Where the user told macOS to keep screenshots, if anywhere.
    pub fn folder() -> Option<PathBuf> {
        let mut path = [0; 2048];
        let told = unsafe { conch_shot_folder(path.as_mut_ptr(), path.len()) };
        let path = unsafe { CStr::from_ptr(path.as_ptr()) }.to_string_lossy();
        told.then(|| PathBuf::from(&*path))
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::{Frame, Path, PathBuf};
    pub fn veil(_: bool, _: bool) {}
    pub fn seen() -> Vec<String> {
        vec![]
    }
    pub fn add(_: &Path, _: &Frame, _: &[u64]) -> bool {
        false
    }
    pub fn copy(_: &Path) -> bool {
        false
    }
    pub fn folder() -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::safety::{Access, AppRule};
    use super::*;

    #[test]
    fn only_words_for_a_screenshot_ask_for_one() {
        for request in [
            "screenshot this window",
            "Take a screen shot of it",
            "mach ein Bildschirmfoto",
            "haz una captura de pantalla",
        ] {
            assert!(wanted(request), "{request}");
        }
        for request in ["what is on the screen", "shoot Maya a message"] {
            assert!(!wanted(request), "{request}");
        }
    }
    #[test]
    fn a_saved_picture_replaces_no_other_one() {
        let folder = tempfile::tempdir().unwrap();
        let picture = folder.path().join("taken");
        std::fs::write(&picture, "new").unwrap();
        std::fs::write(folder.path().join("Shot.png"), "old").unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        let saved = save(&picture, folder.path(), "Shot").unwrap();
        assert_eq!(saved, folder.path().join("Shot 2.png"));
        assert_eq!(
            (read("Shot.png"), read("Shot 2.png")),
            ("old".into(), "new".into())
        );
        assert!(save(&picture, &folder.path().join("none"), "Shot").is_err());
    }
    #[test]
    fn nobody_else_can_read_a_picture_and_it_goes_away() {
        let scratch = Scratch::new().unwrap();
        let path = scratch.0.clone();
        std::fs::write(path.join("picture.png"), "private").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        drop(scratch);
        assert!(!path.exists());
    }
    #[test]
    fn a_blocked_app_is_found_by_any_of_its_windows() {
        let rules = Rules {
            apps: vec![AppRule {
                name: "Vault".into(),
                access: Access::Blocked,
            }],
            ..Rules::default()
        };
        let seen = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        assert_eq!(
            blocked(seen(&["Finder", "Vault"]), &rules).as_deref(),
            Some("Vault")
        );
        assert_eq!(blocked(seen(&["Finder", "Mail"]), &rules), None);
    }
}

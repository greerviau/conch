//! Circles on the screen that show what an answer means. Clicks go through them.

use super::{agent::Mark, safety::Frame};
use crate::lock::Locked;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// The most circles at once.
const MOST: usize = 5;
/// How long circles stay after the last one was drawn and the answer was spoken.
const STAY: Duration = Duration::from_secs(12);

#[derive(Default)]
pub struct Marks(Mutex<Shown>);
#[derive(Default)]
struct Shown {
    marks: Vec<Mark>,
    last: Option<Instant>,
    watched: bool,
}
/// Whether `mark` no longer lies on what it was drawn around, whose window is at `now`.
fn moved(mark: &Mark, now: Option<Frame>) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1.5;
    !now.is_some_and(|now| {
        let was = mark.bounds;
        near(was.x, now.x)
            && near(was.y, now.y)
            && near(was.width, now.width)
            && near(was.height, now.height)
    })
}

/// Draws a circle around `mark`, or removes all of them. Returns whether nothing covers it.
pub fn show(app: &AppHandle, mark: Option<Mark>) -> Result<bool, String> {
    let marks = app.state::<Marks>();
    let Some(mark) = mark else {
        clear(app);
        return Ok(true);
    };
    let (x, y) = (
        mark.frame.x + mark.frame.width / 2.0,
        mark.frame.y + mark.frame.height / 2.0,
    );
    if native::window_at(x, y) != Some(mark.window) {
        return Ok(false);
    }
    let mut shown = marks.0.locked();
    if shown.marks.len() >= MOST {
        return Err("there are five circles already".into());
    }
    shown.marks.push(mark.clone());
    shown.last = Some(Instant::now());
    let watched = std::mem::replace(&mut shown.watched, true);
    drop(shown);
    let _ = app.run_on_main_thread(move || native::draw(&mark));
    if !watched {
        let app = app.clone();
        std::thread::spawn(move || watch(&app));
    }
    Ok(true)
}
pub fn clear(app: &AppHandle) {
    let state = app.state::<Marks>();
    let mut shown = state.0.locked();
    if !shown.marks.is_empty() {
        shown.marks.clear();
        drop(shown);
        let _ = app.run_on_main_thread(native::clear);
    }
}
/// Removes the circles when they are old or wrong.
fn watch(app: &AppHandle) {
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let talking = app.state::<super::Computer>().talking();
        let state = app.state::<Marks>();
        let mut shown = state.0.locked();
        if shown.marks.is_empty() {
            shown.watched = false;
            return;
        }
        if talking {
            shown.last = Some(Instant::now());
        }
        let old = shown.last.is_none_or(|last| last.elapsed() > STAY);
        let wrong = |mark: &Mark| moved(mark, native::bounds(mark.window));
        if old || native::touched() || shown.marks.iter().any(wrong) {
            drop(shown);
            clear(app);
        }
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::{Frame, Mark};
    use std::ffi::{CString, c_char};
    unsafe extern "C" {
        fn conch_marks_draw(x: f64, y: f64, width: f64, height: f64, label: *const c_char);
        fn conch_marks_clear();
        fn conch_marks_touched() -> bool;
        fn conch_window_at(x: f64, y: f64) -> i64;
        fn conch_window_bounds(window: i64, bounds: *mut f64) -> bool;
    }
    pub fn draw(mark: &Mark) {
        let Frame {
            x,
            y,
            width,
            height,
        } = mark.frame;
        let label = CString::new(mark.label.replace('\0', "")).unwrap_or_default();
        unsafe { conch_marks_draw(x, y, width, height, label.as_ptr()) }
    }
    pub fn clear() {
        unsafe { conch_marks_clear() }
    }
    /// Whether the user scrolled or clicked since the first circle.
    pub fn touched() -> bool {
        unsafe { conch_marks_touched() }
    }
    pub fn window_at(x: f64, y: f64) -> Option<i64> {
        Some(unsafe { conch_window_at(x, y) }).filter(|window| *window > 0)
    }
    /// Where a window is, or nothing when it is not on the screen.
    pub fn bounds(window: i64) -> Option<Frame> {
        let mut found = [0.0; 4];
        let visible = unsafe { conch_window_bounds(window, found.as_mut_ptr()) };
        let [x, y, width, height] = found;
        visible.then_some(Frame {
            x,
            y,
            width,
            height,
        })
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::{Frame, Mark};
    pub fn draw(_: &Mark) {}
    pub fn clear() {}
    pub fn touched() -> bool {
        false
    }
    pub fn window_at(_: f64, _: f64) -> Option<i64> {
        None
    }
    pub fn bounds(_: i64) -> Option<Frame> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_wrong_once_its_window_moves_resizes_or_goes() {
        let at = |x, width| Frame {
            x,
            y: 20.0,
            width,
            height: 300.0,
        };
        let mark = Mark {
            bounds: at(10.0, 400.0),
            ..Mark::default()
        };
        assert!(!moved(&mark, Some(at(10.5, 400.0))));
        assert!(moved(&mark, Some(at(14.0, 400.0))));
        assert!(moved(&mark, Some(at(10.0, 380.0))));
        assert!(moved(&mark, None));
    }
}

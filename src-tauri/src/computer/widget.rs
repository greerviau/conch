//! The widget's window: a floating panel that takes typing while the app in front stays in
//! front, so the agent and the user keep the same app.

use crate::lock::Locked;
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::SeqCst},
    mpsc::channel,
};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "widget";
/// Whether the widget gave its keyboard to the app in front and gets it back.
static LENT: AtomicBool = AtomicBool::new(false);
const WIDTH: f64 = 448.0;
/// The height before the page reports its own.
const HEIGHT: f64 = 108.0;
const TALLEST: f64 = 560.0;
static POSITION: Mutex<Position> = Mutex::new(Position::BottomRight);

/// Where the widget opens on the screen. The user can drag it away from there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Position {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    #[default]
    BottomRight,
}
impl Position {
    /// The column from left to right and the row from bottom to top, each from -1 to 1.
    fn place(self) -> (i32, i32) {
        use Position::*;
        let column = match self {
            TopLeft | Left | BottomLeft => -1,
            Top | Center | Bottom => 0,
            TopRight | Right | BottomRight => 1,
        };
        let row = match self {
            TopLeft | Top | TopRight => 1,
            Left | Center | Right => 0,
            BottomLeft | Bottom | BottomRight => -1,
        };
        (column, row)
    }
}
/// Chooses where the widget opens the next time.
pub fn position(position: Position) {
    *POSITION.locked() = position;
}

/// Creates the hidden window unless it exists.
pub fn create(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?widget".into()))
        .title("Conch computer use")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .accept_first_mouse(true)
        .visible(false)
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .build()
        .map_err(|_| "Cannot create the computer use widget")?;
    with_panel(app, native::setup);
    Ok(())
}
/// Shows the widget and puts the cursor in its entry.
pub fn open(app: &AppHandle) {
    with_panel(app, |panel| native::show(panel, true));
    let _ = app.emit_to(LABEL, "computer-focus", ());
}
/// Shows the widget and leaves the keyboard where it is.
pub fn reveal(app: &AppHandle) {
    with_panel(app, |panel| native::show(panel, false));
}
/// Gives the keyboard to the app in front for good.
pub fn release(app: &AppHandle) {
    with_panel(app, |panel| {
        LENT.store(false, SeqCst);
        native::yield_keyboard(panel);
    });
}
/// Takes the keyboard from the widget, so keys reach the app in front, or gives it back. It
/// returns whether that is done after a wait for the main thread, so the caller may not hold a
/// lock that the main thread takes.
pub fn lend_keyboard(app: &AppHandle, lend: bool) -> bool {
    let (done, wait) = channel();
    with_panel(app, move |panel| {
        if lend {
            LENT.store(native::yield_keyboard(panel), SeqCst);
        } else if LENT.swap(false, SeqCst) {
            native::show(panel, true);
        }
        let _ = done.send(());
    });
    wait.recv_timeout(Duration::from_secs(2)).is_ok()
}
pub fn hide(app: &AppHandle) {
    with_panel(app, |panel| {
        LENT.store(false, SeqCst);
        native::hide(panel);
    });
}
/// Whether the widget is on screen and has the keyboard.
pub fn focused(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL)
        .is_some_and(|window| window.is_focused().unwrap_or(false))
}
/// Gives the window the height of its page. The edge at its place on the screen stays: one at
/// the top grows downward, one at the bottom upward, and one in the middle both ways.
pub fn fit(app: &AppHandle, height: f64) {
    if height.is_finite() {
        let height = height.clamp(60.0, TALLEST);
        with_panel(app, move |panel| native::fit(panel, height));
    }
}
/// Runs `work` on the window in the main thread, where AppKit needs it.
fn with_panel(app: &AppHandle, work: impl FnOnce(*mut std::ffi::c_void) + Send + 'static) {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(window) = handle.get_webview_window(LABEL)
                && let Ok(panel) = window.ns_window()
            {
                work(panel);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, work);
}

#[cfg(target_os = "macos")]
mod native {
    use super::{Locked, POSITION};
    use std::ffi::c_void;
    unsafe extern "C" {
        fn conch_widget_setup(window: *mut c_void);
        fn conch_widget_show(window: *mut c_void, typing: bool, column: i32, row: i32);
        fn conch_widget_yield(window: *mut c_void) -> bool;
        fn conch_widget_hide(window: *mut c_void);
        fn conch_widget_fit(window: *mut c_void, height: f64);
    }
    pub fn setup(window: *mut c_void) {
        unsafe { conch_widget_setup(window) }
    }
    pub fn show(window: *mut c_void, typing: bool) {
        let (column, row) = POSITION.locked().place();
        unsafe { conch_widget_show(window, typing, column, row) }
    }
    /// Returns whether the widget had the keyboard.
    pub fn yield_keyboard(window: *mut c_void) -> bool {
        unsafe { conch_widget_yield(window) }
    }
    pub fn hide(window: *mut c_void) {
        unsafe { conch_widget_hide(window) }
    }
    pub fn fit(window: *mut c_void, height: f64) {
        unsafe { conch_widget_fit(window, height) }
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use std::ffi::c_void;
    pub fn setup(_: *mut c_void) {}
    pub fn show(_: *mut c_void, _: bool) {}
    pub fn yield_keyboard(_: *mut c_void) -> bool {
        false
    }
    pub fn hide(_: *mut c_void) {}
    pub fn fit(_: *mut c_void, _: f64) {}
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn conch_widget_origin(
            area: *const f64,
            size: *const f64,
            column: i32,
            row: i32,
            origin: *mut f64,
        );
        fn conch_widget_grown(y: f64, before: f64, after: f64, row: i32) -> f64;
    }
    /// Every position with the corner of a widget of 400 by 100 on a screen that begins at
    /// (1000, 50) and has 1200 by 800 points. Positions count from the bottom left.
    const PLACES: [(&str, f64, f64); 9] = [
        ("top-left", 1024.0, 726.0),
        ("top", 1400.0, 726.0),
        ("top-right", 1776.0, 726.0),
        ("left", 1024.0, 400.0),
        ("center", 1400.0, 400.0),
        ("right", 1776.0, 400.0),
        ("bottom-left", 1024.0, 74.0),
        ("bottom", 1400.0, 74.0),
        ("bottom-right", 1776.0, 74.0),
    ];
    #[test]
    fn the_widget_opens_at_each_place_of_the_screen() {
        for (name, x, y) in PLACES {
            let position: Position = serde_json::from_value(name.into()).unwrap();
            let (column, row) = position.place();
            let mut origin = [0.0; 2];
            let area = [1000.0, 50.0, 1200.0, 800.0];
            unsafe {
                conch_widget_origin(
                    area.as_ptr(),
                    [400.0, 100.0].as_ptr(),
                    column,
                    row,
                    origin.as_mut_ptr(),
                );
            }
            assert_eq!(origin, [x, y], "{name}");
        }
    }
    #[test]
    fn the_widget_grows_away_from_the_edge_it_stands_at() {
        // From 100 to 160 points high, with its lower edge at 300.
        for (row, y) in [(1, 240.0), (0, 270.0), (-1, 300.0)] {
            assert_eq!(unsafe { conch_widget_grown(300.0, 100.0, 160.0, row) }, y);
        }
    }
}

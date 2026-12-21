//! The widget's window: a floating panel that takes typing while the app in front stays in
//! front, so the agent and the user keep the same app.

use super::safety::Frame;
use crate::{lock::Locked, log};
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::SeqCst},
    mpsc::channel,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "widget";
/// Whether the widget gave its keyboard to the app in front and gets it back.
static LENT: AtomicBool = AtomicBool::new(false);
const FULL: f64 = 448.0;
/// The small widget with the room for the close button on its corner.
const SMALL: f64 = 372.0;
/// The height before the page reports its own.
const HEIGHT: f64 = 60.0;
const SHORTEST: f64 = 40.0;
const TALLEST: f64 = 560.0;
/// How often Conch looks whether an app fills the screen while the widget is open.
const GLANCE: Duration = Duration::from_millis(400);
/// How long the widget stays over a full screen while nothing goes on and the user leaves it alone.
const STAY: Duration = Duration::from_secs(4);
static CHOSEN: Mutex<Option<Chosen>> = Mutex::new(None);
static STAGE: Mutex<Stage> = Mutex::new(Stage::new());

/// How much the widget shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    /// One line, which grows for questions and answers.
    #[default]
    Small,
    /// Also the steps and the words that Conch hears.
    Full,
}
/// What the settings say about the widget.
#[derive(Clone, PartialEq)]
struct Chosen {
    position: Position,
    size: Size,
    tuck: bool,
    shortcut: String,
}
/// What the page has to know to draw the widget.
#[derive(Clone, Serialize)]
pub struct Look {
    small: bool,
    shortcut: String,
}
/// Whether the widget belongs on the screen.
struct Stage {
    /// Whether the user or a request opened it and nobody closed it.
    open: bool,
    /// Whether an app fills the screen, for which the widget leaves.
    full: bool,
    /// Whether something goes on that the user follows or can stop.
    busy: bool,
    /// Whether there is an answer.
    unread: bool,
    /// Whether the user opened it, or an answer came, since an app fills the screen.
    called: bool,
    /// Whether the user points at it or types into it.
    used: bool,
    /// When something last kept it there.
    kept: Option<Instant>,
}
impl Stage {
    const fn new() -> Self {
        Self {
            open: false,
            full: false,
            busy: false,
            unread: false,
            called: false,
            used: false,
            kept: None,
        }
    }
    fn open(&mut self) {
        (self.open, self.called, self.kept) = (true, true, None);
    }
    fn close(&mut self) {
        (self.open, self.called) = (false, false);
    }
    fn full(&mut self, full: bool) {
        self.called &= self.full || !full;
        self.full = full;
    }
    fn news(&mut self, busy: bool, unread: bool) {
        if !busy && !unread && (self.busy || self.unread) {
            self.called = false;
        }
        // An answer that just came is for the user.
        self.called |= self.open && self.busy && !busy && unread;
        (self.busy, self.unread) = (busy, unread);
    }
    /// Lets the widget leave a full screen some time after it was called, when nothing came of
    /// that. `used` tells whether the user points at it or types into it.
    fn rest(&mut self, now: Instant, used: bool) {
        self.used = used;
        let since = *self.kept.get_or_insert(now);
        if used || self.busy || self.unread || !self.full {
            self.kept = Some(now);
        } else if now.saturating_duration_since(since) >= STAY {
            self.called = false;
        }
    }
    /// Why the widget is on the screen or not.
    fn why(&self) -> String {
        let yes = |is| if is { "yes" } else { "no" };
        format!(
            "open {}\nfull screen {}\nsomething goes on {}\nan answer waits {}\ncalled there {}\nused {}",
            yes(self.open),
            yes(self.full),
            yes(self.busy),
            yes(self.unread),
            yes(self.called),
            yes(self.used)
        )
    }
    fn visible(&self) -> bool {
        self.open && (!self.full || self.busy || self.called || self.used)
    }
}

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
/// Follows the settings.
pub fn configure(app: &AppHandle, settings: &super::ComputerUse) {
    let chosen = Chosen {
        position: settings.position,
        size: settings.size,
        tuck: settings.tuck,
        shortcut: settings.shortcut.clone(),
    };
    let before = CHOSEN.locked().replace(chosen.clone());
    if before.as_ref() != Some(&chosen) {
        let _ = app.emit_to(LABEL, "computer-look", look());
    }
}
/// How the widget looks now. Over a full screen it is always small.
pub fn look() -> Look {
    let full = STAGE.locked().full;
    let chosen = CHOSEN.locked();
    Look {
        small: full || chosen.as_ref().is_none_or(|c| c.size == Size::Small),
        shortcut: chosen
            .as_ref()
            .map(|c| c.shortcut.clone())
            .unwrap_or_default(),
    }
}

/// Creates the hidden window unless it exists.
pub fn create(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?widget".into()))
        .title("Conch computer use")
        .inner_size(SMALL, HEIGHT)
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
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(GLANCE);
            if STAGE.locked().open {
                let handle = app.clone();
                with_panel(&app, move |panel| settle(&handle, panel, false));
            }
        }
    });
    Ok(())
}
/// Brings the widget onto the screen or takes it off, as things are now. It runs on the main
/// thread. `call` brings it there for the user.
fn settle(app: &AppHandle, panel: *mut std::ffi::c_void, call: bool) {
    let tuck = CHOSEN.locked().as_ref().is_none_or(|chosen| chosen.tuck);
    let full = tuck && native::full_screen(panel);
    let (changed, visible, why) = {
        let mut stage = STAGE.locked();
        let before = stage.full;
        stage.full(full);
        if call {
            stage.open();
        }
        stage.rest(Instant::now(), native::used(panel));
        (before != full, stage.visible(), stage.why())
    };
    if changed {
        let _ = app.emit_to(LABEL, "computer-look", look());
    }
    let shown = native::shown(panel);
    if visible != shown || changed {
        let message = match (shown, visible) {
            (false, true) => "The widget appeared",
            (true, false) => "The widget left the screen",
            (_, true) => "The widget stays on the screen",
            (_, false) => "The widget stays hidden",
        };
        log::record(log::Level::Info, "widget", message, Some(&why));
    }
    if call || visible != shown {
        if visible {
            native::show(panel, false);
        } else {
            native::hide(panel);
        }
    }
}
/// Shows the widget. It never takes the keyboard by itself: only a click in its field does.
pub fn reveal(app: &AppHandle) {
    let handle = app.clone();
    with_panel(app, move |panel| settle(&handle, panel, true));
}
/// Tells whether something goes on, and whether there is an answer to read.
pub fn news(app: &AppHandle, busy: bool, unread: bool) {
    let mut stage = STAGE.locked();
    if (stage.busy, stage.unread) == (busy, unread) {
        return;
    }
    stage.news(busy, unread);
    let (open, handle) = (stage.open, app.clone());
    drop(stage);
    if open {
        with_panel(app, move |panel| settle(&handle, panel, false));
    }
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
/// Moves the widget with the pointer until the user lets go of the button.
pub fn drag(app: &AppHandle) {
    with_panel(app, native::drag);
}
pub fn hide(app: &AppHandle) {
    with_panel(app, |panel| {
        LENT.store(false, SeqCst);
        STAGE.locked().close();
        if native::shown(panel) {
            log::info("widget", "The widget was closed");
        }
        native::hide(panel);
    });
}
/// Where the widget is on the screen, or nothing while it is hidden. It waits for the main
/// thread, like `lend_keyboard`.
pub fn place(app: &AppHandle) -> Option<Frame> {
    let (done, wait) = channel();
    with_panel(app, move |panel| {
        let _ = done.send(native::frame(panel));
    });
    wait.recv_timeout(Duration::from_secs(2)).ok().flatten()
}
/// Whether the widget is on screen and has the keyboard.
pub fn focused(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL)
        .is_some_and(|window| window.is_focused().unwrap_or(false))
}
/// Gives the window the width of its size and the height of its page. The edge at its place on the screen stays: one at
/// the top grows downward, one at the bottom upward, and one in the middle both ways.
pub fn fit(app: &AppHandle, small: bool, height: f64) {
    if height.is_finite() {
        let height = height.clamp(SHORTEST, TALLEST);
        let width = if small { SMALL } else { FULL };
        with_panel(app, move |panel| native::fit(panel, width, height));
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
    use super::{CHOSEN, Frame, Locked};
    use std::ffi::c_void;
    unsafe extern "C" {
        fn conch_widget_setup(window: *mut c_void);
        fn conch_widget_show(window: *mut c_void, typing: bool, column: i32, row: i32);
        fn conch_widget_yield(window: *mut c_void) -> bool;
        fn conch_widget_hide(window: *mut c_void);
        fn conch_widget_drag(window: *mut c_void);
        fn conch_widget_shown(window: *mut c_void) -> bool;
        fn conch_widget_fit(window: *mut c_void, width: f64, height: f64);
        fn conch_full_screen(window: *mut c_void) -> bool;
        fn conch_widget_used(window: *mut c_void) -> bool;
        fn conch_widget_frame(window: *mut c_void, values: *mut f64) -> bool;
    }
    pub fn setup(window: *mut c_void) {
        unsafe { conch_widget_setup(window) }
    }
    pub fn show(window: *mut c_void, typing: bool) {
        let position = CHOSEN.locked().as_ref().map(|chosen| chosen.position);
        let (column, row) = position.unwrap_or_default().place();
        unsafe { conch_widget_show(window, typing, column, row) }
    }
    /// Returns whether the widget had the keyboard.
    pub fn yield_keyboard(window: *mut c_void) -> bool {
        unsafe { conch_widget_yield(window) }
    }
    pub fn hide(window: *mut c_void) {
        unsafe { conch_widget_hide(window) }
    }
    pub fn drag(window: *mut c_void) {
        unsafe { conch_widget_drag(window) }
    }
    pub fn fit(window: *mut c_void, width: f64, height: f64) {
        unsafe { conch_widget_fit(window, width, height) }
    }
    /// Whether the widget is on the screen and not on its way out.
    pub fn shown(window: *mut c_void) -> bool {
        unsafe { conch_widget_shown(window) }
    }
    /// Whether the user points at the widget or types into it.
    pub fn used(window: *mut c_void) -> bool {
        unsafe { conch_widget_used(window) }
    }
    pub fn frame(window: *mut c_void) -> Option<Frame> {
        let mut found = [0.0; 4];
        let shown = unsafe { conch_widget_frame(window, found.as_mut_ptr()) };
        let [x, y, width, height] = found;
        shown.then_some(Frame {
            x,
            y,
            width,
            height,
        })
    }
    /// Whether an app fills the screen of the widget.
    pub fn full_screen(window: *mut c_void) -> bool {
        unsafe { conch_full_screen(window) }
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::Frame;
    use std::ffi::c_void;
    pub fn frame(_: *mut c_void) -> Option<Frame> {
        None
    }
    pub fn setup(_: *mut c_void) {}
    pub fn show(_: *mut c_void, _: bool) {}
    pub fn yield_keyboard(_: *mut c_void) -> bool {
        false
    }
    pub fn hide(_: *mut c_void) {}
    pub fn drag(_: *mut c_void) {}
    pub fn fit(_: *mut c_void, _: f64, _: f64) {}
    pub fn shown(_: *mut c_void) -> bool {
        false
    }
    pub fn used(_: *mut c_void) -> bool {
        false
    }
    pub fn full_screen(_: *mut c_void) -> bool {
        false
    }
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
        fn conch_covers(window: *const f64, screen: *const f64, notch: f64, menu: bool) -> bool;
        fn conch_filled(
            windows: *const f64,
            count: i32,
            screen: *const f64,
            notch: f64,
            menu: bool,
        ) -> bool;
    }
    #[test]
    fn a_window_is_in_full_screen_when_nothing_else_fits_on_its_screen() {
        let screen = [1200.0, 0.0, 1800.0, 1169.0];
        let covers = |window: [f64; 4], notch, menu| unsafe {
            conch_covers(window.as_ptr(), screen.as_ptr(), notch, menu)
        };
        assert!(covers(screen, 0.0, false));
        // A game can lie over the menu bar, which is still there.
        assert!(covers(screen, 0.0, true));
        // Beside the camera of a MacBook there is no window. A zoomed one ends there too, but
        // then the menu bar is on the screen.
        let below = [1200.0, 38.0, 1800.0, 1131.0];
        assert!(covers(below, 38.0, false));
        assert!(!covers(below, 38.0, true));
        assert!(!covers(below, 0.0, false));
        assert!(!covers([1200.0, 0.0, 900.0, 1169.0], 0.0, false));
        assert!(!covers([0.0, 0.0, 1800.0, 1169.0], 0.0, false));
        assert!(!covers([1200.0, 0.0, 1800.0, 1100.0], 0.0, false));
    }
    #[test]
    fn the_app_on_top_of_a_screen_fills_it_whichever_has_the_keyboard() {
        let screen = [0.0, 0.0, 3440.0, 1440.0];
        let filled = |windows: &[[f64; 5]]| unsafe {
            let count = windows.len() as i32;
            conch_filled(windows.as_ptr().cast(), count, screen.as_ptr(), 0.0, false)
        };
        let video = [7.0, 0.0, 0.0, 3440.0, 1440.0];
        assert!(filled(&[video]));
        // A browser has its bar as a window of its own, and hides another above the screen.
        let above = [8.0, 0.0, -40.0, 3440.0, 40.0];
        assert!(filled(&[above, [7.0, 0.0, 0.0, 3440.0, 109.0], video]));
        // Other apps have windows on the next screen.
        assert!(filled(&[[8.0, 3440.0, 0.0, 800.0, 600.0], video]));
        // The user brought another window in front of it.
        assert!(!filled(&[[8.0, 100.0, 100.0, 800.0, 600.0], video]));
        assert!(!filled(&[[7.0, 100.0, 100.0, 800.0, 600.0]]));
        let between = [8.0, 100.0, 100.0, 800.0, 600.0];
        assert!(!filled(&[[7.0, 0.0, 0.0, 3440.0, 109.0], between, video]));
        assert!(!filled(&[]));
    }
    #[test]
    fn a_full_screen_hides_the_widget_until_the_user_needs_it() {
        let mut stage = Stage::new();
        stage.full(true);
        assert!(!stage.visible());
        stage.open();
        assert!(stage.visible(), "the user opened it there");
        // What was said came to nothing.
        stage.news(true, false);
        stage.news(false, false);
        assert!(!stage.visible());
        // A request and its answer, which stays until it is cleared.
        stage.open();
        stage.news(true, false);
        assert!(stage.visible());
        stage.news(false, true);
        assert!(stage.visible());
        stage.news(false, false);
        assert!(!stage.visible());
        stage.full(false);
        assert!(stage.visible(), "nobody closed it");
        stage.close();
        stage.news(true, false);
        assert!(!stage.visible());
    }
    #[test]
    fn a_widget_that_nothing_follows_leaves_a_full_screen_again() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut stage = Stage::new();
        stage.full(true);
        stage.open();
        stage.rest(start, false);
        assert!(stage.visible());
        // The user points at it or types into it.
        stage.rest(after(10), true);
        stage.rest(after(12), false);
        assert!(stage.visible());
        // A request goes on for as long as it takes, and its answer waits for the user.
        stage.news(true, false);
        stage.rest(after(40), false);
        stage.news(false, true);
        stage.rest(after(80), false);
        assert!(stage.visible());
        stage.open();
        stage.news(false, false);
        // It ended before it came to the front.
        stage.open();
        stage.rest(after(82), false);
        assert!(stage.visible());
        stage.rest(after(87), false);
        assert!(!stage.visible());
        stage.full(false);
        assert!(stage.visible(), "nobody closed it");
        stage.rest(after(200), false);
        assert!(stage.visible(), "nothing fills the screen");
    }
    #[test]
    fn a_widget_that_the_user_types_into_stays_when_the_listening_ends() {
        let now = Instant::now();
        let mut stage = Stage::new();
        stage.full(true);
        stage.open();
        stage.news(true, false);
        // The click in its field ends the listening.
        stage.news(false, false);
        stage.rest(now, true);
        assert!(stage.visible());
        stage.rest(now, false);
        assert!(!stage.visible());
    }
    #[test]
    fn an_old_answer_leaves_with_the_start_of_a_full_screen_and_work_does_not() {
        let mut stage = Stage::new();
        stage.open();
        stage.news(false, true);
        stage.full(true);
        assert!(!stage.visible());
        stage.full(false);
        stage.news(true, false);
        stage.full(true);
        assert!(stage.visible());
        // Nothing new happened at the next look at the screen.
        stage.news(false, true);
        stage.open();
        stage.full(true);
        assert!(stage.visible());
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

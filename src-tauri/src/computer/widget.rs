//! The widget's window: a floating panel that takes typing while the app in front stays in
//! front, so the agent and the user keep the same app.

use std::sync::{
    atomic::{AtomicBool, Ordering::SeqCst},
    mpsc::channel,
};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "widget";
/// Whether the widget gave its keyboard to the app in front and gets it back.
static LENT: AtomicBool = AtomicBool::new(false);
const WIDTH: f64 = 448.0;
/// The height before the page reports its own.
const HEIGHT: f64 = 108.0;
const TALLEST: f64 = 560.0;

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
/// Gives the window the height of its page. It grows upward from where it stands.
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
    use std::ffi::c_void;
    unsafe extern "C" {
        fn conch_widget_setup(window: *mut c_void);
        fn conch_widget_show(window: *mut c_void, typing: bool);
        fn conch_widget_yield(window: *mut c_void) -> bool;
        fn conch_widget_hide(window: *mut c_void);
        fn conch_widget_fit(window: *mut c_void, height: f64);
    }
    pub fn setup(window: *mut c_void) {
        unsafe { conch_widget_setup(window) }
    }
    pub fn show(window: *mut c_void, typing: bool) {
        unsafe { conch_widget_show(window, typing) }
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

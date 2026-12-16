//! Notices that the user uses the mouse in the app that a task works in, so the task waits.

use super::agent::Control;
use std::time::{Duration, Instant};

/// How long the mouse has to rest before the task goes on.
const REST: Duration = Duration::from_secs(2);
/// How far the pointer has to go, in points. A desk that shakes moves it less.
const FAR: f64 = 8.0;

/// What the mouse did since a task began.
#[derive(Default)]
pub struct Hand {
    /// Where the pointer came to rest.
    rest: Option<(f64, f64)>,
    used: Option<Instant>,
}
impl Hand {
    /// Takes where the pointer is, whether a button or the wheel was just used, and whether the
    /// pointer is over the app of the task. Returns whether the task has to wait.
    pub fn see(&mut self, at: (f64, f64), pressed: bool, inside: bool, now: Instant) -> bool {
        let rest = *self.rest.get_or_insert(at);
        let moved = (at.0 - rest.0).hypot(at.1 - rest.1) >= FAR;
        if moved || pressed || !inside {
            self.rest = Some(at);
        }
        if (moved || pressed) && inside {
            self.used = Some(now);
        }
        self.used
            .is_some_and(|used| now.saturating_duration_since(used) < REST)
    }
}

/// Where the pointer is.
pub fn pointer() -> (f64, f64) {
    native::mouse().0
}
/// How often Conch looks at the mouse while a task runs.
const GLANCE: Duration = Duration::from_millis(40);
/// How long to wait until a move in an app that the task has just turned to is noticed.
pub const NOTICE: Duration = GLANCE.saturating_mul(4);
/// Tells `control` whether the user uses the mouse where its task works, until Conch quits.
/// `working` is whether a task runs.
pub fn watch(control: &Control, working: impl Fn() -> bool) {
    let mut hand = Hand::default();
    loop {
        std::thread::sleep(GLANCE);
        if !working() {
            hand = Hand::default();
            control.mouse(false);
            continue;
        }
        let (at, used) = native::mouse();
        let place = control.place();
        // Looking which window is there takes longer than the rest, so only a move asks for it.
        let still = hand.rest == Some(at) && used > GLANCE * 2;
        let inside = still || place != 0 && native::process_at(at) == place;
        control.mouse(hand.see(at, used <= GLANCE * 2, inside, Instant::now()));
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::Duration;
    unsafe extern "C" {
        fn conch_mouse(values: *mut f64);
        fn conch_process_at(x: f64, y: f64) -> i32;
    }
    /// Where the pointer is, and how long ago a button or the wheel was used.
    pub fn mouse() -> ((f64, f64), Duration) {
        let mut found = [0.0; 3];
        unsafe { conch_mouse(found.as_mut_ptr()) };
        let used = Duration::try_from_secs_f64(found[2]).unwrap_or(Duration::MAX);
        ((found[0], found[1]), used)
    }
    pub fn process_at(at: (f64, f64)) -> i64 {
        unsafe { conch_process_at(at.0, at.1) }.into()
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::Duration;
    pub fn mouse() -> ((f64, f64), Duration) {
        ((0.0, 0.0), Duration::MAX)
    }
    pub fn process_at(_: (f64, f64)) -> i64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: (f64, f64) = (100.0, 100.0);
    fn after(start: Instant, seconds: f64) -> Instant {
        start + Duration::from_secs_f64(seconds)
    }
    #[test]
    fn a_task_waits_while_the_mouse_moves_and_until_it_rested() {
        let (mut hand, start) = (Hand::default(), Instant::now());
        // Where the pointer is when the task begins does not matter.
        assert!(!hand.see(HOME, false, true, start));
        assert!(!hand.see((104.0, 103.0), false, true, after(start, 1.0)));
        assert!(hand.see((130.0, 100.0), false, true, after(start, 2.0)));
        assert!(hand.see((160.0, 100.0), false, true, after(start, 3.0)));
        assert!(hand.see((160.0, 100.0), false, true, after(start, 4.9)));
        assert!(!hand.see((160.0, 100.0), false, true, after(start, 5.1)));
    }
    #[test]
    fn a_small_shake_never_adds_up_and_a_slow_way_does() {
        let (mut hand, start) = (Hand::default(), Instant::now());
        for step in 0..100 {
            let place = (100.0 + f64::from(step % 2) * 5.0, 100.0);
            assert!(!hand.see(place, false, true, after(start, f64::from(step))));
        }
        let mut hand = Hand::default();
        let slow = (0..40).map(|step| {
            let place = (100.0 + f64::from(step), 100.0);
            hand.see(place, false, true, after(start, f64::from(step) * 0.05))
        });
        assert!(slow.last().unwrap());
    }
    #[test]
    fn a_click_or_the_wheel_counts_without_a_move() {
        let (mut hand, start) = (Hand::default(), Instant::now());
        assert!(!hand.see(HOME, false, true, start));
        assert!(hand.see(HOME, true, true, after(start, 1.0)));
    }
    #[test]
    fn the_mouse_in_another_app_holds_up_nothing() {
        let (mut hand, start) = (Hand::default(), Instant::now());
        hand.see(HOME, false, false, start);
        assert!(!hand.see((500.0, 100.0), true, false, after(start, 1.0)));
        // Nor does the way there count once it comes back and rests.
        assert!(!hand.see((502.0, 100.0), false, true, after(start, 1.5)));
    }
}

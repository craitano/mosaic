//! Remembers which windows are flashing on the taskbar, which Windows only reports as it happens

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    HSHELL_REDRAW, HSHELL_WINDOWACTIVATED, HSHELL_WINDOWDESTROYED, RegisterShellHookWindow,
    RegisterWindowMessageW,
};
use windows::core::w;

// Windows sets this bit on a redraw that lights the button, and on an activation that
// happens over a full-screen window
const HIGH_BIT: u32 = 0x8000;
const LIT: u32 = HSHELL_REDRAW | HIGH_BIT;
const ACTIVATED_OVER_FULL_SCREEN: u32 = HSHELL_WINDOWACTIVATED | HIGH_BIT;

// Longer than the slowest blink Windows allows, which is 1.2 seconds
const LONGEST_BLINK: Duration = Duration::from_millis(2500);

// The outline holds at full strength, changes quickly, holds hidden, and changes back
const PULSE_HOLD: Duration = Duration::from_millis(450);
const PULSE_CHANGE: Duration = Duration::from_millis(150);

static REPORT_MESSAGE: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static FLASHING: RefCell<Flashing> = RefCell::default();
}

/// The windows whose buttons are flashing, each with when its button last went unlit, if it is
#[derive(Default)]
struct Flashing(HashMap<isize, Option<Instant>>);

impl Flashing {
    /// Updates the windows from a taskbar report
    fn note(&mut self, event: u32, window: isize, now: Instant) {
        match event {
            LIT => {
                self.0.insert(window, None);
            }
            // A flashing button goes unlit between blinks, so this alone does not end it
            HSHELL_REDRAW => {
                if let Some(unlit) = self.0.get_mut(&window) {
                    *unlit = Some(now);
                }
            }
            HSHELL_WINDOWACTIVATED | ACTIVATED_OVER_FULL_SCREEN | HSHELL_WINDOWDESTROYED => {
                self.0.remove(&window);
            }
            _ => {}
        }
        self.0.retain(|_, unlit| !has_stopped(*unlit, now));
    }

    /// Returns whether a window is still flashing
    fn includes(&self, window: isize, now: Instant) -> bool {
        self.0
            .get(&window)
            .is_some_and(|&unlit| !has_stopped(unlit, now))
    }
}

/// Returns whether a button has stayed unlit for too long to be between blinks
fn has_stopped(unlit: Option<Instant>, now: Instant) -> bool {
    unlit.is_some_and(|since| now.duration_since(since) > LONGEST_BLINK)
}

/// Asks Windows to send taskbar reports to a window, for as long as it exists
pub fn start(receiver: HWND) {
    // Without the reports no window is highlighted, so a failure is ignored
    // SAFETY: the string is static, and the other call takes only a window handle
    unsafe {
        REPORT_MESSAGE.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let _ = RegisterShellHookWindow(receiver);
    }
}

/// Returns the message that carries taskbar reports, or 0 before `start`
pub fn report_message() -> u32 {
    REPORT_MESSAGE.load(Ordering::Relaxed)
}

/// Updates the flashing windows from a taskbar report
pub fn note(event: u32, window: HWND) {
    FLASHING.with_borrow_mut(|flashing| flashing.note(event, window.0 as isize, Instant::now()));
}

/// Returns whether a window is flashing on the taskbar
pub fn wanted_by(window: HWND) -> bool {
    FLASHING.with_borrow(|flashing| flashing.includes(window.0 as isize, Instant::now()))
}

/// Returns how strong the outline is this long after the switcher opened, between 0 and 1
pub fn pulse_strength(elapsed: Duration) -> f32 {
    let half = (PULSE_HOLD + PULSE_CHANGE).as_secs_f32();
    let time = elapsed.as_secs_f32() % (half * 2.0);
    let changed = ((time % half - PULSE_HOLD.as_secs_f32()) / PULSE_CHANGE.as_secs_f32()).max(0.0);
    if time < half { 1.0 - changed } else { changed }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLINK: Duration = Duration::from_millis(530);

    #[test]
    fn the_outline_holds_at_full_and_at_hidden() {
        let half = PULSE_HOLD + PULSE_CHANGE;
        let strength_after = |time: Duration| pulse_strength(time + Duration::from_millis(1));
        let is_near = |strength: f32, expected: f32| (strength - expected).abs() < 0.01;
        assert!(is_near(strength_after(Duration::ZERO), 1.0));
        assert!(is_near(strength_after(PULSE_HOLD / 2), 1.0));
        assert!(is_near(strength_after(half), 0.0));
        assert!(is_near(strength_after(half + PULSE_HOLD / 2), 0.0));
        assert!(is_near(strength_after(half * 2), 1.0));
    }

    #[test]
    fn the_outline_changes_quickly_between_holds() {
        let midway = pulse_strength(PULSE_HOLD + PULSE_CHANGE / 2);
        assert!(midway > 0.2 && midway < 0.8);
    }

    #[test]
    fn a_window_wants_attention_through_every_blink() {
        let mut flashing = Flashing::default();
        let mut now = Instant::now();
        for event in [LIT, HSHELL_REDRAW, LIT, HSHELL_REDRAW] {
            flashing.note(event, 1, now);
            assert!(flashing.includes(1, now));
            now += BLINK;
            assert!(flashing.includes(1, now));
        }
        assert!(!flashing.includes(2, now));
    }

    #[test]
    fn a_button_left_lit_keeps_wanting_attention() {
        let mut flashing = Flashing::default();
        let now = Instant::now();
        flashing.note(LIT, 1, now);
        assert!(flashing.includes(1, now + Duration::from_secs(3600)));
    }

    #[test]
    fn a_button_left_unlit_stops_wanting_attention() {
        let mut flashing = Flashing::default();
        let now = Instant::now();
        flashing.note(LIT, 1, now);
        flashing.note(HSHELL_REDRAW, 1, now);
        assert!(!flashing.includes(1, now + LONGEST_BLINK + BLINK));
    }

    #[test]
    fn a_redraw_alone_is_not_a_flash() {
        let mut flashing = Flashing::default();
        let now = Instant::now();
        flashing.note(HSHELL_REDRAW, 1, now);
        assert!(!flashing.includes(1, now));
    }

    #[test]
    fn activating_or_closing_a_window_ends_its_flashing() {
        let mut flashing = Flashing::default();
        let now = Instant::now();
        for event in [HSHELL_WINDOWACTIVATED, HSHELL_WINDOWDESTROYED] {
            flashing.note(LIT, 1, now);
            flashing.note(event, 1, now);
            assert!(!flashing.includes(1, now));
        }
    }
}

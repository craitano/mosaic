//! Remembers when each window was last in front, which Windows does not record

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, GA_ROOTOWNER, GetAncestor, GetForegroundWindow, IsWindow,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

thread_local! {
    static LAST_ACTIVE: RefCell<HashMap<isize, Instant>> = RefCell::default();
}

/// Starts following which window is in front, for as long as Mosaic runs
pub fn start() {
    // Without the hook windows simply keep their front-to-back order, so a failure is ignored
    // SAFETY: the callback is a plain function that Windows calls on this thread
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground_change),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
    }
    note_foreground();
}

/// Records the window in front right now, in case Windows never reported it coming forward
pub fn note_foreground() {
    // SAFETY: this call takes no arguments
    record(unsafe { GetForegroundWindow() });
}

/// Returns when a window was last in front, if that happened while Mosaic was running
pub fn last_active(window: HWND) -> Option<Instant> {
    LAST_ACTIVE.with_borrow(|times| times.get(&(window.0 as isize)).copied())
}

/// Describes how long ago a window was used, such as "now", "4m", "2h" or "yesterday"
pub fn describe(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    match (days, hours, minutes) {
        (0, 0, 0) => "now".to_string(),
        (0, 0, _) => format!("{minutes}m"),
        (0, _, _) => format!("{hours}h"),
        (1, _, _) => "yesterday".to_string(),
        _ => format!("{days}d"),
    }
}

/// Marks a window, and the window that owns it, as used now
fn record(window: HWND) {
    if window.is_invalid() {
        return;
    }
    // Using a dialog counts as using its owner, which is the window the switcher lists
    // SAFETY: this call takes only a window handle, and stale handles simply fail
    let owner = unsafe { GetAncestor(window, GA_ROOTOWNER) };
    let now = Instant::now();
    LAST_ACTIVE.with_borrow_mut(|times| {
        // Windows reuses the handles of closed windows, so their times must not linger
        times.retain(|&handle, _| is_open(handle));
        times.insert(window.0 as isize, now);
        times.insert(owner.0 as isize, now);
    });
}

/// Returns whether a handle still names an open window
fn is_open(handle: isize) -> bool {
    // SAFETY: this call takes only a window handle, and stale handles simply fail
    unsafe { IsWindow(Some(HWND(handle as *mut c_void))) }.as_bool()
}

/// Records a window that Windows reports has come to the front
unsafe extern "system" fn on_foreground_change(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    record(window);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(seconds: u64) -> String {
        describe(Duration::from_secs(seconds))
    }

    #[test]
    fn times_use_the_largest_unit_that_fits() {
        assert_eq!(after(0), "now");
        assert_eq!(after(59), "now");
        assert_eq!(after(60), "1m");
        assert_eq!(after(59 * 60 + 59), "59m");
        assert_eq!(after(60 * 60), "1h");
        assert_eq!(after(23 * 60 * 60), "23h");
        assert_eq!(after(24 * 60 * 60), "yesterday");
        assert_eq!(after(48 * 60 * 60), "2d");
    }
}

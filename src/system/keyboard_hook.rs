//! Takes over Alt+Tab and Alt+` with a keyboard hook on its own thread
//!
//! Windows silently removes a keyboard hook whose callback is slow, so the callback only decides
//! what a key means and leaves the work to the switcher's thread

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS,
    KEYBDINPUT, KEYEVENTF_KEYUP, LASTINPUTINFO, SendInput, VIRTUAL_KEY, VK_ESCAPE, VK_LMENU,
    VK_MENU, VK_OEM_3, VK_RMENU, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG,
    MSLLHOOKSTRUCT, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WHEEL_DELTA, WM_KEYDOWN, WM_MOUSEWHEEL, WM_SYSKEYDOWN, WM_TIMER,
};

use crate::desktop::window_list;
use crate::switcher::{self, Command};
use crate::system::settings::Settings;

// A key code that no keyboard sends and no app acts on
const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
// Marks the keys Mosaic sends itself, so the hook lets them through
const OWN_INPUT: usize = 0x4D6F_7361;
const CHECK_INTERVAL_MS: u32 = 2000;

static ENABLED: AtomicBool = AtomicBool::new(true);

thread_local! {
    // Set from the first Alt+Tab or Alt+` until Alt is released
    static SWITCHING: Cell<bool> = const { Cell::new(false) };
    // Installed only while switching, so that it costs nothing the rest of the time
    static MOUSE_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    // How far the wheel has turned toward its next step
    static WHEEL_TURN: Cell<i32> = const { Cell::new(0) };
    // When the hook was last called, in the tick count Windows uses for input times
    static LAST_CALL: Cell<u32> = const { Cell::new(0) };
}

/// Starts taking over Alt+Tab, on a thread of its own
pub fn start() {
    thread::spawn(watch);
}

/// Returns whether Mosaic is handling Alt+Tab
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Turns Mosaic's handling of Alt+Tab on or off
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Installs the hook and keeps this thread ready for Windows to call it, installing it again
/// whenever Windows seems to have removed it
fn watch() {
    let mut hook = install();
    // SAFETY: this call takes no pointers
    unsafe { SetTimer(None, 0, CHECK_INTERVAL_MS, None) };
    let mut message = MSG::default();
    // Windows calls the hook from inside GetMessageW, on the thread that installed it
    // SAFETY: `message` outlives every call that borrows it
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_TIMER && missed_input() {
            // The new hook goes in first so no key slips between the two
            let stale = std::mem::replace(&mut hook, install());
            if let Some(stale) = stale {
                // SAFETY: this call takes only a hook handle, and a removed hook simply fails
                let _ = unsafe { UnhookWindowsHookEx(stale) };
            }
        }
    }
}

/// Installs the keyboard hook on this thread
fn install() -> Option<HHOOK> {
    // SAFETY: this call takes no arguments
    LAST_CALL.set(unsafe { GetTickCount() });
    // SAFETY: the callback is a function, which lives as long as the program
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) }.ok()
}

/// Returns whether there has been input since the hook was last called, which happens when
/// Windows has removed the hook, and also when only the mouse was used
fn missed_input() -> bool {
    let mut last_input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last_input` outlives the call, and `cbSize` is set
    let known = unsafe { GetLastInputInfo(&mut last_input) }.as_bool();
    known && is_after(last_input.dwTime, LAST_CALL.get())
}

/// Returns whether one tick count is later than another, allowing for the count wrapping around
fn is_after(tick: u32, other: u32) -> bool {
    (tick.wrapping_sub(other) as i32) > 0
}

/// Hands the keys that drive the switcher to it and passes every other key on unchanged
unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: this call takes no arguments
        LAST_CALL.set(unsafe { GetTickCount() });
        // SAFETY: with this code Windows passes a pointer to a valid KBDLLHOOKSTRUCT
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if enabled() && key.dwExtraInfo != OWN_INPUT && handle(wparam.0 as u32, key) {
            return LRESULT(1);
        }
    }
    // SAFETY: the arguments are passed through unchanged from Windows
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Sends the switcher the command for a key, returning true if the key should be swallowed
fn handle(message: u32, key: &KBDLLHOOKSTRUCT) -> bool {
    let switching = SWITCHING.get();
    let Some(command) = command(message, key, switching, is_held(VK_SHIFT)) else {
        return false;
    };
    if !switching {
        if is_ignored_in_full_screen() {
            // Tab is swallowed so that Windows' own switcher does not open in Mosaic's place
            return VIRTUAL_KEY(key.vkCode as u16) == VK_TAB;
        }
        send_mask_key();
    }
    SWITCHING.set(!matches!(command, Command::Commit | Command::Cancel));
    watch_wheel(SWITCHING.get());
    switcher::send(command);
    // Alt going up is passed on so that no app is left thinking it is still held
    command != Command::Commit
}

/// Returns whether the user has asked for Alt+Tab to do nothing just now, because a full-screen
/// app is in front
fn is_ignored_in_full_screen() -> bool {
    window_list::front_app_is_full_screen() && Settings::load().ignores_alt_tab_in_full_screen
}

/// Maps a key event to a switcher command
fn command(message: u32, key: &KBDLLHOOKSTRUCT, switching: bool, shift: bool) -> Option<Command> {
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let alt = key.flags.contains(LLKHF_ALTDOWN);
    match VIRTUAL_KEY(key.vkCode as u16) {
        VK_TAB if down && alt && shift => Some(Command::Backward),
        VK_TAB if down && alt => Some(Command::Forward),
        VK_OEM_3 if down && alt && shift => Some(Command::PreviousInApp),
        VK_OEM_3 if down && alt => Some(Command::NextInApp),
        VK_ESCAPE if down && alt && switching => Some(Command::Cancel),
        VK_MENU | VK_LMENU | VK_RMENU if !down && switching => Some(Command::Commit),
        _ => None,
    }
}

/// Starts or stops watching the mouse wheel
fn watch_wheel(watch: bool) {
    let hook = match (MOUSE_HOOK.take(), watch) {
        // SAFETY: the callback is a function, which lives as long as the program
        (None, true) => unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0) }.ok(),
        (Some(hook), false) => {
            // SAFETY: this call takes only a hook handle, and a removed hook simply fails
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            WHEEL_TURN.set(0);
            None
        }
        (hook, _) => hook,
    };
    MOUSE_HOOK.set(hook);
}

/// Turns the mouse wheel into steps through the switcher while Alt is held
unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Checking Alt keeps a missed release from leaving the wheel captured
    if code == HC_ACTION as i32 && wparam.0 as u32 == WM_MOUSEWHEEL && is_held(VK_MENU) {
        // SAFETY: with this code Windows passes a pointer to a valid MSLLHOOKSTRUCT
        let mouse = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let turned = (mouse.mouseData >> 16) as i16;
        let (steps, left_over) = wheel_steps(WHEEL_TURN.get(), turned);
        WHEEL_TURN.set(left_over);
        for _ in 0..steps.abs() {
            // Scrolling down moves forward
            switcher::send(if steps < 0 {
                Command::Forward
            } else {
                Command::Backward
            });
        }
        return LRESULT(1);
    }
    // SAFETY: the arguments are passed through unchanged from Windows
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Returns how many whole steps the wheel has made after turning further, and the part of a
/// step left over, since precise wheels and touchpads turn in fractions of a step
fn wheel_steps(carried: i32, turned: i16) -> (i32, i32) {
    let total = carried + i32::from(turned);
    let step = WHEEL_DELTA as i32;
    (total / step, total % step)
}

/// Returns whether a key is held down
fn is_held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: this call takes no pointers
    unsafe { GetAsyncKeyState(key.0.into()) < 0 }
}

/// Sends a press of the mask key to prevent alt key up from selecting menu in the new foreground window
fn send_mask_key() {
    let press = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: MASK_KEY,
                dwFlags: flags,
                dwExtraInfo: OWN_INPUT,
                ..Default::default()
            },
        },
    };
    let presses = [press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)];
    // SAFETY: `presses` outlives the call, and the size matches its items
    unsafe { SendInput(&presses, size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_A;
    use windows::Win32::UI::WindowsAndMessaging::{KBDLLHOOKSTRUCT_FLAGS, WM_KEYUP, WM_SYSKEYUP};

    use super::*;

    fn key(code: VIRTUAL_KEY, flags: KBDLLHOOKSTRUCT_FLAGS) -> KBDLLHOOKSTRUCT {
        KBDLLHOOKSTRUCT {
            vkCode: code.0.into(),
            flags,
            ..Default::default()
        }
    }

    const NO_ALT: KBDLLHOOKSTRUCT_FLAGS = KBDLLHOOKSTRUCT_FLAGS(0);

    #[test]
    fn tab_with_alt_held_steps_in_the_direction_shift_gives() {
        let tab = key(VK_TAB, LLKHF_ALTDOWN);
        assert_eq!(
            command(WM_SYSKEYDOWN, &tab, false, false),
            Some(Command::Forward)
        );
        assert_eq!(
            command(WM_SYSKEYDOWN, &tab, true, true),
            Some(Command::Backward)
        );
        assert_eq!(command(WM_SYSKEYUP, &tab, true, false), None);
        assert_eq!(
            command(WM_KEYDOWN, &key(VK_TAB, NO_ALT), false, false),
            None
        );
        assert_eq!(
            command(WM_SYSKEYDOWN, &key(VK_A, LLKHF_ALTDOWN), true, false),
            None
        );
    }

    #[test]
    fn releasing_alt_commits_only_during_a_switch() {
        let alt = key(VK_LMENU, NO_ALT);
        assert_eq!(command(WM_KEYUP, &alt, true, false), Some(Command::Commit));
        assert_eq!(command(WM_KEYUP, &alt, false, false), None);
        assert_eq!(
            command(WM_SYSKEYDOWN, &key(VK_LMENU, LLKHF_ALTDOWN), true, false),
            None
        );
    }

    #[test]
    fn escape_cancels_only_during_a_switch() {
        let escape = key(VK_ESCAPE, LLKHF_ALTDOWN);
        assert_eq!(
            command(WM_SYSKEYDOWN, &escape, true, false),
            Some(Command::Cancel)
        );
        assert_eq!(command(WM_SYSKEYDOWN, &escape, false, false), None);
        assert_eq!(
            command(WM_KEYDOWN, &key(VK_ESCAPE, NO_ALT), true, false),
            None
        );
    }

    #[test]
    fn backtick_with_alt_held_steps_within_the_app() {
        let backtick = key(VK_OEM_3, LLKHF_ALTDOWN);
        assert_eq!(
            command(WM_SYSKEYDOWN, &backtick, false, false),
            Some(Command::NextInApp)
        );
        assert_eq!(
            command(WM_SYSKEYDOWN, &backtick, true, true),
            Some(Command::PreviousInApp)
        );
        assert_eq!(
            command(WM_KEYDOWN, &key(VK_OEM_3, NO_ALT), false, false),
            None
        );
    }

    #[test]
    fn the_wheel_steps_once_for_each_full_notch() {
        assert_eq!(wheel_steps(0, 120), (1, 0));
        assert_eq!(wheel_steps(0, -240), (-2, 0));
        assert_eq!(wheel_steps(0, 40), (0, 40));
        assert_eq!(wheel_steps(80, 40), (1, 0));
        assert_eq!(wheel_steps(-100, -30), (-1, -10));
    }

    #[test]
    fn tick_counts_compare_across_the_wrap() {
        assert!(is_after(2_000, 1_000));
        assert!(!is_after(1_000, 1_000));
        assert!(!is_after(1_000, 2_000));
        assert!(is_after(5, u32::MAX - 5));
    }
}

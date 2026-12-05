//! Closes other apps' windows

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, PostMessageW, SC_CLOSE,
    WM_SYSCOMMAND,
};

/// Asks a window to close as its close button would, or ends its app if it is not responding
pub fn close(window: HWND) {
    // SAFETY: this call takes only a window handle, and a stale handle simply fails
    if unsafe { IsHungAppWindow(window) }.as_bool() {
        end_process(window);
        return;
    }
    let close = WPARAM(SC_CLOSE as usize);
    // Posted, not sent, so an app that is slow to answer cannot hold up the switcher
    // SAFETY: this call takes no pointers, and a stale handle simply fails
    let _ = unsafe { PostMessageW(Some(window), WM_SYSCOMMAND, close, LPARAM(0)) };
}

/// Returns whether a window is gone, either destroyed or hidden by its app
pub fn has_closed(window: HWND) -> bool {
    // SAFETY: this call takes only a window handle, and a stale handle simply fails
    !unsafe { IsWindowVisible(window) }.as_bool()
}

/// Ends the process that owns a window
fn end_process(window: HWND) {
    let mut process_id = 0;
    // SAFETY: `process_id` outlives the call, and the process handle is closed once
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process_id));
        if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, process_id) {
            let _ = TerminateProcess(process, 1);
            let _ = CloseHandle(process);
        }
    }
}

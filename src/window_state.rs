//! Reads the window states that the switcher marks

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
};

use crate::attention;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    pub minimized: bool,
    pub not_responding: bool,
    pub wants_attention: bool,
    pub administrator: bool,
    pub playing_audio: bool,
}

impl WindowState {
    /// Reads a window's current state
    pub fn of(window: HWND) -> Self {
        // SAFETY: these calls take only a window handle, and a stale handle simply fails
        let (minimized, not_responding) = unsafe {
            (
                IsIconic(window).as_bool(),
                IsHungAppWindow(window).as_bool(),
            )
        };
        Self {
            minimized,
            not_responding,
            wants_attention: attention::wanted_by(window),
            administrator: runs_as_administrator(window),
            // Windows reports sound for each app, not each window, so the caller decides
            playing_audio: false,
        }
    }

    /// Returns the states in words, or nothing for an ordinary window
    pub fn description(self) -> Option<String> {
        let states = [
            (self.not_responding, "Not responding"),
            (self.wants_attention, "Wants attention"),
            (self.playing_audio, "Playing audio"),
            (self.administrator, "Administrator"),
            (self.minimized, "Minimized"),
        ];
        let names: Vec<&str> = states
            .into_iter()
            .filter_map(|(set, name)| set.then_some(name))
            .collect();
        (!names.is_empty()).then(|| names.join(" · "))
    }
}

/// Returns whether a window's process runs as administrator
fn runs_as_administrator(window: HWND) -> bool {
    let mut process_id = 0;
    // SAFETY: `process_id` outlives the call, and the process handle is closed once
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process_id));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) else {
            return false;
        };
        let elevated = is_elevated(process);
        let _ = CloseHandle(process);
        elevated
    }
}

/// Returns whether a process is elevated
fn is_elevated(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: `token` outlives the call and is closed below when it opens
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_err() {
        // Only an elevated process refuses a normal app its token
        return true;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // SAFETY: `elevation` outlives the call, the size matches it, and `token` is open
    unsafe {
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_window_has_no_description() {
        assert_eq!(WindowState::default().description(), None);
    }

    #[test]
    fn states_are_described_together() {
        let state = WindowState {
            minimized: true,
            not_responding: true,
            ..Default::default()
        };
        let description = state.description();
        assert_eq!(description.as_deref(), Some("Not responding · Minimized"));
    }
}

//! Reads the light and dark mode settings from Windows

use std::ffi::c_void;

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{PCWSTR, w};

/// A Windows color mode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    /// Reads the color mode of the taskbar
    pub fn taskbar() -> Self {
        Self::read(w!("SystemUsesLightTheme"))
    }

    /// Reads the color mode of app windows
    pub fn apps() -> Self {
        Self::read(w!("AppsUseLightTheme"))
    }

    /// Reads one color mode setting, assuming dark if Windows doesn't report it
    fn read(setting: PCWSTR) -> Self {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `value` and `size` outlive the call, and `size` matches the buffer
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                setting,
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut c_void),
                Some(&mut size),
            )
        };
        if result.is_ok() && value != 0 {
            Self::Light
        } else {
            Self::Dark
        }
    }
}

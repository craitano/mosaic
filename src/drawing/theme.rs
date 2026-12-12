//! Reads the light and dark mode settings from Windows

use std::ffi::c_void;

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{PCWSTR, w};

use crate::drawing::palette::Color;

const PERSONALIZE_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const DWM_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\DWM");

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
        match read_number(PERSONALIZE_KEY, setting) {
            Some(value) if value != 0 => Self::Light,
            _ => Self::Dark,
        }
    }
}

/// Returns the accent color chosen in Windows settings
pub fn accent_color() -> Option<Color> {
    read_number(DWM_KEY, w!("AccentColor")).map(color_from_accent)
}

/// Converts the accent setting, stored as 0xAABBGGRR, to an opaque color
fn color_from_accent(value: u32) -> Color {
    let [_, blue, green, red] = value.to_be_bytes();
    Color(u32::from_be_bytes([red, green, blue, u8::MAX]))
}

/// Reads a number from the current user's registry settings
fn read_number(key: PCWSTR, setting: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `value` and `size` outlive the call, and `size` matches the buffer
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            setting,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    result.is_ok().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accent_setting_becomes_an_opaque_color() {
        assert_eq!(color_from_accent(0xC4D47800), Color(0x0078D4FF));
    }
}

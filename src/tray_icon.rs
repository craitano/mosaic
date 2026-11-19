//! Loads the tray icon that matches the taskbar's light or dark mode

use std::ffi::c_void;

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXSMICON,
};
use windows::core::{PCWSTR, Result, w};

// These match the IDs in build/tray_icons.rs
const DARK_ICON: usize = 101;
const LIGHT_ICON: usize = 102;

/// The color mode Windows uses for the taskbar
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarTheme {
    Dark,
    Light,
}

impl TaskbarTheme {
    /// Reads the current taskbar color mode, assuming dark if Windows doesn't report one
    pub fn current() -> Self {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `value` and `size` outlive the call, and `size` matches the buffer
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("SystemUsesLightTheme"),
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

/// Loads the embedded icon for a theme at the size Windows uses for small icons
pub fn create(theme: TaskbarTheme) -> Result<HICON> {
    let resource = match theme {
        TaskbarTheme::Dark => DARK_ICON,
        TaskbarTheme::Light => LIGHT_ICON,
    };
    // SAFETY: a small integer is a valid resource name for LoadImageW, and the icon is not
    // shared, so the caller owns the returned handle
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadImageW(
            Some(instance),
            PCWSTR(resource as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )?;
        Ok(HICON(icon.0))
    }
}

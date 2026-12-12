//! Loads the tray icon that matches the taskbar's light or dark mode

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXSMICON,
};
use windows::core::{PCWSTR, Result};

use crate::drawing::theme::Theme;

// These match the IDs in build/tray_icons.rs
const DARK_ICON: usize = 101;
const LIGHT_ICON: usize = 102;

/// Loads the embedded icon for a theme at the size Windows uses for small icons
pub fn create(theme: Theme) -> Result<HICON> {
    let resource = match theme {
        Theme::Dark => DARK_ICON,
        Theme::Light => LIGHT_ICON,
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

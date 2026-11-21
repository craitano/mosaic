//! The switcher window, opened for now by a temporary developer hotkey

use std::cell::RefCell;
use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, HTCLIENT, HWND_TOPMOST, IDC_ARROW,
    IsWindowVisible, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, RegisterClassW, SW_HIDE,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_NCCALCSIZE, WM_NCHITTEST, WNDCLASSW, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::theme::Theme;
use crate::thumbnails::{self, Thumbnail};
use crate::window_list;

const HOTKEY_ID: i32 = 1;
const HOTKEY_KEY: u32 = 'K' as u32;
const HOTKEY_NAME: &str = "Ctrl+Alt+K";
const SIZE_NUMERATOR: i32 = 3;
const SIZE_DENOMINATOR: i32 = 5;
const DEFAULT_DPI: i32 = 96;
const PADDING: i32 = 24;
const GAP: i32 = 16;

thread_local! {
    static THUMBNAILS: RefCell<Vec<Thumbnail>> = const { RefCell::new(Vec::new()) };
}

/// Creates the hidden switcher window and registers its hotkey
pub fn create() -> Result<()> {
    // SAFETY: `class` and the strings outlive their calls
    let window = unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class_name = w!("MosaicSwitcher");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // DWM shows the backdrop wherever the extended frame is painted black
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("Mosaic Switcher"),
            // The backdrop needs a system frame, which WM_NCCALCSIZE then hides
            WS_POPUP | WS_CAPTION | WS_THICKFRAME,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    apply_backdrop(window)?;

    // SAFETY: `window` is the live window created above
    let registered = unsafe {
        RegisterHotKey(
            Some(window),
            HOTKEY_ID,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            HOTKEY_KEY,
        )
    };
    // Another app holding the hotkey shouldn't stop the tray app from running
    if registered.is_err() {
        warn_hotkey_taken();
    }
    Ok(())
}

/// Tells the user the hotkey couldn't be registered, since release builds have no console
fn warn_hotkey_taken() {
    let text = format!("{HOTKEY_NAME} is already used by another app, so it won't open Mosaic\0");
    let text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `text` is null-terminated and outlives the call
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("Mosaic"),
            MB_ICONWARNING | MB_OK,
        );
    }
}

/// Gives the window rounded corners and the blurred Windows backdrop
fn apply_backdrop(window: HWND) -> Result<()> {
    let whole_window = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: `whole_window` outlives the call, and `window` is live
    unsafe { DwmExtendFrameIntoClientArea(window, &whole_window)? };

    let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
    let corners: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    set_window_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop)?;
    set_window_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corners)
}

/// Sets one DWM attribute on the window
fn set_window_attribute<T>(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) -> Result<()> {
    // SAFETY: `value` outlives the call, and the size matches its type
    unsafe {
        DwmSetWindowAttribute(
            window,
            attribute,
            value as *const T as *const c_void,
            size_of::<T>() as u32,
        )
    }
}

/// Opens the switcher if it is hidden and hides it if it is open
fn toggle(window: HWND) {
    // SAFETY: this call takes only a window handle
    if unsafe { IsWindowVisible(window) }.as_bool() {
        hide(window);
    } else {
        show(window);
    }
}

/// Shows the window centered on the monitor of the focused window
fn show(window: HWND) {
    let Some((work_area, dpi)) = focused_monitor() else {
        return;
    };
    let dark_mode = BOOL::from(Theme::apps() == Theme::Dark);
    let _ = set_window_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode);

    let area = centered_rect(work_area);
    show_thumbnails(window, area, dpi);
    // SAFETY: `window` is live, and these calls take no pointers
    unsafe {
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(window);
    }
}

/// Fills the switcher, placed at `area`, with a live thumbnail of each switchable window
fn show_thumbnails(window: HWND, area: RECT, dpi: i32) {
    let sources = window_list::switchable_windows().unwrap_or_default();
    let padding = PADDING * dpi / DEFAULT_DPI;
    // Thumbnails are placed relative to the switcher, not the screen
    let inside = RECT {
        left: padding,
        top: padding,
        right: area.right - area.left - padding,
        bottom: area.bottom - area.top - padding,
    };
    let cells = thumbnails::grid(sources.len(), inside, GAP * dpi / DEFAULT_DPI);
    let shown = sources
        .into_iter()
        .zip(cells)
        .filter_map(|(source, cell)| Thumbnail::show(window, source, cell).ok())
        .collect();
    THUMBNAILS.with_borrow_mut(|thumbnails| *thumbnails = shown);
}

/// Hides the window and its thumbnails
fn hide(window: HWND) {
    // SAFETY: this call takes only a window handle
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    THUMBNAILS.with_borrow_mut(Vec::clear);
}

/// Returns the usable area and scale of the monitor holding the focused window
fn focused_monitor() -> Option<(RECT, i32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = DEFAULT_DPI as u32;
    let mut vertical_dpi = 0;
    // SAFETY: `info` and the DPI values outlive the calls, and `cbSize` is set
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical_dpi);
    }
    Some((info.rcWork, dpi as i32))
}

/// Centers the window in an area, sized in proportion to it
fn centered_rect(area: RECT) -> RECT {
    let area_width = area.right - area.left;
    let area_height = area.bottom - area.top;
    let width = area_width * SIZE_NUMERATOR / SIZE_DENOMINATOR;
    let height = area_height * SIZE_NUMERATOR / SIZE_DENOMINATOR;
    let left = area.left + (area_width - width) / 2;
    let top = area.top + (area_height - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Handles messages for the switcher window
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCALCSIZE if wparam.0 != 0 => {}
        WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
        WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => toggle(window),
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => hide(window),
        // Without focus Esc can't reach the window, so it must not stay on screen
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => hide(window),
        WM_CLOSE => hide(window),
        // SAFETY: the arguments are passed through unchanged from Windows
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn centers_on_a_landscape_monitor() {
        let centered = centered_rect(rect(0, 0, 1920, 1040));
        assert_eq!(centered, rect(384, 208, 1536, 832));
    }

    #[test]
    fn centers_on_a_portrait_monitor() {
        let centered = centered_rect(rect(0, 0, 1440, 2520));
        assert_eq!(centered, rect(288, 504, 1152, 2016));
    }

    #[test]
    fn centers_on_a_monitor_left_of_and_above_the_primary() {
        let centered = centered_rect(rect(-2560, -300, 0, 1100));
        assert_eq!(centered, rect(-2048, -20, -512, 820));
    }
}

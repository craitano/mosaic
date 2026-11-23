//! The switcher window, opened for now by a temporary developer hotkey

use std::cell::RefCell;
use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, InvalidateRect, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IsIconic,
    IsWindowVisible, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, RegisterClassW, SW_HIDE,
    SW_RESTORE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, WA_INACTIVE,
    WM_ACTIVATE, WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::arrange::{self, Arrangement, PRESSED_SCALE, Tile};
use crate::canvas::Canvas;
use crate::navigation;
use crate::painter;
use crate::recency;
use crate::shelves::{self, Rect};
use crate::theme::Theme;
use crate::thumbnails::Thumbnail;
use crate::window_list;

const HOTKEY_ID: i32 = 1;
const HOTKEY_KEY: u32 = 'K' as u32;
const HOTKEY_NAME: &str = "Ctrl+Alt+K";
const DEFAULT_DPI: f32 = 96.0;
const MAX_WIDTH_SHARE: f32 = 0.92;
const MAX_HEIGHT_SHARE: f32 = 0.88;
// Set in a mouse message's wParam while the left button is held
const LEFT_BUTTON_HELD: usize = 0x0001;

#[derive(Default)]
struct State {
    // One for each tile, missing where Windows could not show the window
    thumbnails: Vec<Option<Thumbnail>>,
    canvas: Option<Canvas>,
    arrangement: Option<Arrangement>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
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

/// Shows the window centered on the monitor the mouse pointer is on
fn show(window: HWND) {
    let Some((work_area, dpi)) = pointer_monitor() else {
        return;
    };
    recency::note_foreground();
    let theme = Theme::apps();
    let dark_mode = BOOL::from(theme == Theme::Dark);
    let _ = set_window_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode);

    let scale = dpi / DEFAULT_DPI;
    let (apps, last_used) = window_list::windows_by_app().unwrap_or_default();
    let (max_width, max_height) = available_space(work_area, scale);
    let mut arrangement = arrange::arrange(&apps, max_width, max_height, theme, dpi);
    // A quick open and Enter goes back to the previous window, like the built-in switcher
    if let Some(window) = last_used {
        arrangement.select_window(window);
    }
    let area = centered_rect(
        work_area,
        (arrangement.width * scale).ceil() as i32,
        (arrangement.height * scale).ceil() as i32,
    );
    let thumbnails = show_thumbnails(window, &arrangement.tiles, scale);
    STATE.with_borrow_mut(|state| {
        state.thumbnails = thumbnails;
        state.arrangement = Some(arrangement);
    });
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
        // The window keeps its last drawing when its size is unchanged
        let _ = InvalidateRect(Some(window), None, true);
        let _ = SetForegroundWindow(window);
    }
}

/// Returns the largest size the switcher may take on a monitor, in device-independent pixels
fn available_space(work_area: RECT, scale: f32) -> (f32, f32) {
    let width = (work_area.right - work_area.left) as f32 / scale;
    let height = (work_area.bottom - work_area.top) as f32 / scale;
    (width * MAX_WIDTH_SHARE, height * MAX_HEIGHT_SHARE)
}

/// Shows a live thumbnail of each window in its tile
fn show_thumbnails(window: HWND, tiles: &[Tile], scale: f32) -> Vec<Option<Thumbnail>> {
    tiles
        .iter()
        .map(|tile| {
            let area = to_pixels(shelves::thumbnail_area(tile.area), scale);
            Thumbnail::show(window, tile.window, area).ok()
        })
        .collect()
}

/// Acts on a key pressed while the switcher is open
fn handle_key(window: HWND, key: VIRTUAL_KEY) {
    match key {
        VK_ESCAPE => hide(window),
        VK_RETURN => switch_to_selected(window),
        _ => move_selection(window, key),
    }
}

/// Moves the selection if the key is one that moves it
fn move_selection(window: HWND, key: VIRTUAL_KEY) {
    // SAFETY: this call takes no pointers
    let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
    let moved = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let target = navigation::target(&arrangement.tiles, arrangement.selected, key, shift)?;
        arrangement.select(target);
        Some(())
    });
    if moved.is_some() {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { InvalidateRect(Some(window), None, true) };
    }
}

/// Highlights the tile under the pointer, differently while the button is held
fn point(window: HWND, position: (i32, i32), pressed: bool) {
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    // Windows sends WM_MOUSELEAVE only once for each request
    // SAFETY: `tracking` outlives the call
    let _ = unsafe { TrackMouseEvent(&mut tracking) };
    set_pointed(window, Some(position), pressed);
}

/// Records the tile under a position in the monitor's pixels, or none when the pointer has
/// left, then shrinks the pressed tile's thumbnail and redraws if the highlight changed
fn set_pointed(window: HWND, position: Option<(i32, i32)>, pressed: bool) {
    let changed = STATE.with_borrow_mut(|state| {
        let Some(arrangement) = state.arrangement.as_mut() else {
            return false;
        };
        let tile = position.and_then(|position| tile_under(arrangement, position));
        let released = arrangement.pressed_tile();
        let changed = arrangement.point_at(tile, pressed);
        let held = arrangement.pressed_tile();
        if released != held {
            for (tile, factor) in [(released, 1.0), (held, PRESSED_SCALE)] {
                let thumbnail = tile.and_then(|tile| state.thumbnails.get(tile)?.as_ref());
                if let Some(thumbnail) = thumbnail {
                    thumbnail.scale(factor);
                }
            }
        }
        changed
    });
    if changed {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { InvalidateRect(Some(window), None, true) };
    }
}

/// Switches to the window whose tile the button was released on
fn click(window: HWND, position: (i32, i32)) {
    let hit = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let tile = tile_under(arrangement, position)?;
        arrangement.select(tile);
        Some(())
    });
    if hit.is_some() {
        switch_to_selected(window);
    } else {
        set_pointed(window, Some(position), false);
    }
}

/// Returns the tile at a position given in the monitor's pixels
fn tile_under(arrangement: &Arrangement, (x, y): (i32, i32)) -> Option<usize> {
    let scale = arrangement.dpi / DEFAULT_DPI;
    arrangement.tile_at(x as f32 / scale, y as f32 / scale)
}

/// Reads the pointer position packed into a mouse message's lParam
fn pointer_position(lparam: LPARAM) -> (i32, i32) {
    // Signed because a drag that ends outside the window gives negative coordinates
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (x.into(), y.into())
}

/// Brings the selected window to the front, restoring it if minimized, and closes the switcher
fn switch_to_selected(window: HWND) {
    let selected =
        STATE.with_borrow(|state| Some(state.arrangement.as_ref()?.selected_tile()?.window));
    if let Some(target) = selected {
        // The switcher still has focus here, which is what lets it hand focus to another window
        // SAFETY: these calls take only a window handle, and stale handles simply fail
        unsafe {
            if IsIconic(target).as_bool() {
                let _ = ShowWindow(target, SW_RESTORE);
            }
            let _ = SetForegroundWindow(target);
        }
    }
    hide(window);
}

/// Converts a rectangle from device-independent pixels to the monitor's pixels
fn to_pixels(area: Rect, scale: f32) -> RECT {
    RECT {
        left: (area.x * scale).round() as i32,
        top: (area.y * scale).round() as i32,
        right: (area.right() * scale).round() as i32,
        bottom: (area.bottom() * scale).round() as i32,
    }
}

/// Draws the switcher's contents
fn paint(window: HWND) {
    STATE.with_borrow_mut(|state| {
        if state.canvas.is_none() {
            state.canvas = Canvas::new(window).ok();
        }
        let (Some(canvas), Some(arrangement)) = (&state.canvas, &state.arrangement) else {
            return;
        };
        if painter::paint(canvas, arrangement).is_err() {
            // Dropping the canvas makes the next paint start with a fresh one
            state.canvas = None;
        }
    });
    // SAFETY: this call takes only a window handle
    let _ = unsafe { ValidateRect(Some(window), None) };
}

/// Hides the window and its thumbnails
fn hide(window: HWND) {
    // SAFETY: this call takes only a window handle
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    STATE.with_borrow_mut(|state| {
        state.thumbnails.clear();
        state.arrangement = None;
    });
}

/// Returns the usable area and DPI of the monitor the mouse pointer is on
fn pointer_monitor() -> Option<(RECT, f32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = DEFAULT_DPI as u32;
    let mut vertical_dpi = 0;
    let mut pointer = POINT::default();
    // SAFETY: `pointer`, `info` and the DPI values outlive the calls, and `cbSize` is set
    unsafe {
        // If the pointer can't be read it stays at the origin, which is on the primary monitor
        let _ = GetCursorPos(&mut pointer);
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical_dpi);
    }
    Some((info.rcWork, dpi as f32))
}

/// Centers a window of the given size in an area, shrinking it to the area if needed
fn centered_rect(area: RECT, width: i32, height: i32) -> RECT {
    let area_width = area.right - area.left;
    let area_height = area.bottom - area.top;
    let width = width.min(area_width);
    let height = height.min(area_height);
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
        WM_PAINT => paint(window),
        WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => toggle(window),
        WM_KEYDOWN => handle_key(window, VIRTUAL_KEY(wparam.0 as u16)),
        WM_MOUSEMOVE | WM_LBUTTONDOWN => {
            let pressed = wparam.0 & LEFT_BUTTON_HELD != 0;
            point(window, pointer_position(lparam), pressed);
        }
        WM_MOUSELEAVE => set_pointed(window, None, false),
        WM_LBUTTONUP => click(window, pointer_position(lparam)),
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
        let centered = centered_rect(rect(0, 0, 1920, 1040), 1152, 624);
        assert_eq!(centered, rect(384, 208, 1536, 832));
    }

    #[test]
    fn centers_on_a_monitor_left_of_and_above_the_primary() {
        let centered = centered_rect(rect(-2560, -300, 0, 1100), 1536, 840);
        assert_eq!(centered, rect(-2048, -20, -512, 820));
    }

    #[test]
    fn a_window_larger_than_the_monitor_shrinks_to_it() {
        let centered = centered_rect(rect(0, 0, 1440, 2520), 2000, 3000);
        assert_eq!(centered, rect(0, 0, 1440, 2520));
    }

    #[test]
    fn the_switcher_may_take_most_of_the_monitor() {
        let (width, height) = available_space(rect(0, 0, 3000, 1500), 1.5);
        assert_eq!((width, height), (1840.0, 880.0));
    }

    #[test]
    fn a_pointer_position_keeps_its_sign() {
        assert_eq!(pointer_position(LPARAM(0x0064_00C8)), (200, 100));
        assert_eq!(pointer_position(LPARAM(0xFFFE_FFFB)), (-5, -2));
    }

    #[test]
    fn pixels_scale_with_the_monitor() {
        let area = Rect::new(10.0, 20.0, 101.0, 50.0);
        assert_eq!(to_pixels(area, 1.5), rect(15, 30, 167, 105));
    }
}

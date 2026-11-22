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
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, InvalidateRect, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromWindow, ValidateRect,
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
    WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::painter::{Icon, Label, Painter, Scene, TextStyle};
use crate::palette::Palette;
use crate::shelves::{self, Layout, Rect};
use crate::theme::Theme;
use crate::thumbnails::Thumbnail;
use crate::window_list::{self, App};

const HOTKEY_ID: i32 = 1;
const HOTKEY_KEY: u32 = 'K' as u32;
const HOTKEY_NAME: &str = "Ctrl+Alt+K";
const DEFAULT_DPI: f32 = 96.0;
const PADDING: f32 = 20.0;
// Kept free for the bar that will show the selected window's details
const BOTTOM_BAR_HEIGHT: f32 = 54.0;
const MAX_WIDTH_SHARE: f32 = 0.92;
const MAX_HEIGHT_SHARE: f32 = 0.88;
const HEADER_GAP: f32 = 6.0;
const ICON_SIZE: f32 = 16.0;
const GROUP_NUMBER_SIZE: f32 = 16.0;
// Number keys can only reach the first nine groups
const NUMBERED_GROUPS: usize = 9;

/// What the switcher is showing while it is open
#[derive(Default)]
struct State {
    thumbnails: Vec<Thumbnail>,
    scene: Option<Scene>,
    painter: Option<Painter>,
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

/// Shows the window centered on the monitor of the focused window
fn show(window: HWND) {
    let Some((work_area, dpi)) = focused_monitor() else {
        return;
    };
    let theme = Theme::apps();
    let dark_mode = BOOL::from(theme == Theme::Dark);
    let _ = set_window_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode);

    let scale = dpi / DEFAULT_DPI;
    let apps = window_list::windows_by_app().unwrap_or_default();
    let window_counts: Vec<usize> = apps.iter().map(|app| app.windows.len()).collect();
    let (max_width, max_height) = layout_space(work_area, scale);
    let layout = shelves::layout(&window_counts, max_width, max_height);
    let area = centered_rect(
        work_area,
        ((layout.width + PADDING * 2.0) * scale).ceil() as i32,
        ((layout.height + PADDING * 2.0) * scale).ceil() as i32,
    );

    let thumbnails = show_thumbnails(window, &apps, &layout, scale);
    let scene = Some(scene(&layout, apps, theme, dpi));
    STATE.with_borrow_mut(|state| {
        state.thumbnails = thumbnails;
        state.scene = scene;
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

/// Returns the largest size groups may take on a monitor, in device-independent pixels
fn layout_space(work_area: RECT, scale: f32) -> (f32, f32) {
    let width = (work_area.right - work_area.left) as f32 / scale;
    let height = (work_area.bottom - work_area.top) as f32 / scale;
    (
        width * MAX_WIDTH_SHARE - PADDING * 2.0,
        height * MAX_HEIGHT_SHARE - PADDING * 2.0 - BOTTOM_BAR_HEIGHT,
    )
}

/// Shows a live thumbnail of each window in its tile
fn show_thumbnails(window: HWND, apps: &[App], layout: &Layout, scale: f32) -> Vec<Thumbnail> {
    let tiles = layout.groups.iter().flat_map(|group| &group.tiles);
    let sources = apps.iter().flat_map(|app| &app.windows);
    sources
        .zip(tiles)
        .filter_map(|(&source, &tile)| {
            let area = to_pixels(place(shelves::thumbnail_area(tile)), scale);
            Thumbnail::show(window, source, area).ok()
        })
        .collect()
}

/// Describes the group backgrounds, thumbnail backings, text and icons to draw for a layout
fn scene(layout: &Layout, apps: Vec<App>, theme: Theme, dpi: f32) -> Scene {
    let groups = layout.groups.iter();
    let tiles = layout.groups.iter().flat_map(|group| &group.tiles);
    Scene {
        palette: Palette::default_for(theme),
        dpi,
        groups: groups.map(|group| place(group.area)).collect(),
        thumbnails: tiles
            .map(|&tile| place(shelves::thumbnail_area(tile)))
            .collect(),
        labels: labels(layout, &apps),
        icons: icons(layout, apps),
    }
}

/// Splits `width` off the left of a group header, returning that part and shrinking the rest
fn take_left(header: &mut Rect, width: f32) -> Rect {
    let taken = Rect { width, ..*header };
    header.x += width + HEADER_GAP;
    header.width -= width + HEADER_GAP;
    taken
}

/// Splits a square for the group's number off the right of its header, centered in its height
fn take_number(header: &mut Rect) -> Rect {
    header.width -= GROUP_NUMBER_SIZE + HEADER_GAP;
    Rect {
        x: header.right() + HEADER_GAP,
        y: header.y + (header.height - GROUP_NUMBER_SIZE) / 2.0,
        width: GROUP_NUMBER_SIZE,
        height: GROUP_NUMBER_SIZE,
    }
}

/// Places each app's icon at the start of its group's header, centered in its height
fn icons(layout: &Layout, apps: Vec<App>) -> Vec<Icon> {
    let groups = layout.groups.iter().zip(apps);
    groups
        .filter_map(|(group, app)| {
            let mut header = place(group.header);
            let slot = take_left(&mut header, ICON_SIZE);
            Some(Icon {
                image: app.icon?,
                area: Rect {
                    y: slot.y + (slot.height - ICON_SIZE) / 2.0,
                    height: ICON_SIZE,
                    ..slot
                },
            })
        })
        .collect()
}

/// Describes each group's app name and number, and each window's title above its thumbnail
fn labels(layout: &Layout, apps: &[App]) -> Vec<Label> {
    let mut labels = Vec::new();
    for (index, (group, app)) in layout.groups.iter().zip(apps).enumerate() {
        let mut header = place(group.header);
        if index < NUMBERED_GROUPS {
            labels.push(Label {
                text: (index + 1).to_string(),
                area: take_number(&mut header),
                style: TextStyle::GroupNumber,
            });
        }
        if app.icon.is_some() {
            take_left(&mut header, ICON_SIZE);
        }
        labels.push(Label {
            text: app.name.clone(),
            area: header,
            style: TextStyle::GroupName,
        });

        for (&tile, &window) in group.tiles.iter().zip(&app.windows) {
            if let Some(caption) = shelves::caption_area(tile) {
                labels.push(Label {
                    text: window_list::window_title(window),
                    area: place(caption),
                    style: TextStyle::Title,
                });
            }
        }
    }
    labels
}

/// Moves a layout rectangle to its place inside the switcher's padding
fn place(area: Rect) -> Rect {
    area.offset(PADDING, PADDING)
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
        if state.painter.is_none() {
            state.painter = Painter::new(window).ok();
        }
        let (Some(painter), Some(scene)) = (&state.painter, &state.scene) else {
            return;
        };
        if painter.paint(scene).is_err() {
            // Dropping the painter makes the next paint start with a fresh one
            state.painter = None;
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
        state.scene = None;
    });
}

/// Returns the usable area and DPI of the monitor holding the focused window
fn focused_monitor() -> Option<(RECT, f32)> {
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
    fn layout_space_leaves_room_around_the_groups_and_for_the_bar() {
        let (width, height) = layout_space(rect(0, 0, 3000, 1500), 1.5);
        assert_eq!((width, height), (1800.0, 786.0));
    }

    #[test]
    fn pixels_scale_with_the_monitor() {
        let area = Rect {
            x: 10.0,
            y: 20.0,
            width: 101.0,
            height: 50.0,
        };
        assert_eq!(to_pixels(area, 1.5), rect(15, 30, 167, 105));
    }
}

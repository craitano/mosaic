//! The switcher window, opened for now by a temporary developer hotkey

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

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
    GetKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VIRTUAL_KEY, VK_1, VK_9,
    VK_DOWN, VK_ESCAPE, VK_LEFT, VK_Q, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, HTCLIENT, HWND_TOPMOST, IDC_ARROW,
    IsIconic, IsWindowVisible, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, RegisterClassW,
    SW_HIDE, SW_RESTORE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow,
    WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_PAINT, WNDCLASSW, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::app_info::AppIcon;
use crate::painter::{Bar, Caption, Icon, Label, Painter, Scene, TextStyle};
use crate::palette::Palette;
use crate::recency;
use crate::shelves::{self, Layout, Rect};
use crate::theme::{self, Theme};
use crate::thumbnails::Thumbnail;
use crate::window_list::{self, App};

const HOTKEY_ID: i32 = 1;
const HOTKEY_KEY: u32 = 'K' as u32;
const HOTKEY_NAME: &str = "Ctrl+Alt+K";
const DEFAULT_DPI: f32 = 96.0;
const PADDING: f32 = 20.0;
// The space below the groups, holding the bar that describes the selected window
const BOTTOM_BAR_HEIGHT: f32 = 54.0;
const BAR_GAP: f32 = 10.0;
const BAR_PADDING: f32 = 6.0;
const BAR_ICON_SIZE: f32 = 24.0;
const BAR_ICON_GAP: f32 = 10.0;
// How much being off to the side counts against a tile when an arrow key picks the next one
const SIDEWAYS_WEIGHT: f32 = 3.0;
const MAX_WIDTH_SHARE: f32 = 0.92;
const MAX_HEIGHT_SHARE: f32 = 0.88;
const HEADER_GAP: f32 = 6.0;
const ICON_SIZE: f32 = 16.0;
const GROUP_NUMBER_SIZE: f32 = 16.0;
// Number keys can only reach the first nine groups
const NUMBERED_GROUPS: usize = 9;

/// What the switcher is showing while it is open
#[derive(Clone, Copy)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Default)]
struct State {
    thumbnails: Vec<Thumbnail>,
    scene: Option<Scene>,
    painter: Option<Painter>,
    tiles: Vec<Tile>,
    selected: usize,
    bar_area: Rect,
}

/// One window's tile, with what the bar shows when it is selected
struct Tile {
    window: HWND,
    group: usize,
    area: Rect,
    title: String,
    last_active: Option<String>,
    icon: Option<Rc<AppIcon>>,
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
    recency::note_foreground();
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
        ((layout.height + PADDING * 2.0 + BOTTOM_BAR_HEIGHT) * scale).ceil() as i32,
    );

    let thumbnails = show_thumbnails(window, &apps, &layout, scale);
    let tiles = tiles(&layout, &apps);
    let scene = scene(&layout, &apps, &tiles, theme, dpi);
    STATE.with_borrow_mut(|state| {
        state.thumbnails = thumbnails;
        state.scene = Some(scene);
        state.tiles = tiles;
        state.bar_area = Rect {
            x: PADDING,
            y: PADDING + layout.height + BAR_GAP,
            width: layout.width,
            height: BOTTOM_BAR_HEIGHT - BAR_GAP,
        };
        select(state, 0);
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

/// Describes everything to draw for a layout except the selection
fn scene(layout: &Layout, apps: &[App], tiles: &[Tile], theme: Theme, dpi: f32) -> Scene {
    let mut palette = Palette::default_for(theme);
    if let Some(accent) = theme::accent_color() {
        palette.selection = accent;
    }
    let groups = layout.groups.iter();
    Scene {
        palette,
        dpi,
        groups: groups.map(|group| place(group.area)).collect(),
        thumbnails: tiles
            .iter()
            .map(|tile| shelves::thumbnail_area(tile.area))
            .collect(),
        labels: headers(layout, apps),
        captions: captions(tiles),
        icons: icons(layout, apps),
        selection: None,
        bar: None,
    }
}

/// Lists every window's tile in the order the selection steps through them
fn tiles(layout: &Layout, apps: &[App]) -> Vec<Tile> {
    let mut tiles = Vec::new();
    for (index, (group, app)) in layout.groups.iter().zip(apps).enumerate() {
        for (&area, &window) in group.tiles.iter().zip(&app.windows) {
            tiles.push(Tile {
                window,
                group: index,
                area: place(area),
                title: window_list::window_title(window),
                last_active: recency::last_active(window)
                    .map(|time| recency::describe(time.elapsed())),
                icon: app.icon.clone(),
            });
        }
    }
    tiles
}

/// Moves the selection to a tile and describes its window in the bar
fn select(state: &mut State, index: usize) {
    let (Some(scene), Some(tile)) = (&mut state.scene, state.tiles.get(index)) else {
        return;
    };
    state.selected = index;
    scene.selection = Some(tile.area);
    scene.bar = Some(bar(state.bar_area, tile));
}

/// Acts on a key pressed while the switcher is open
fn handle_key(window: HWND, key: VIRTUAL_KEY) {
    match key {
        VK_ESCAPE => hide(window),
        VK_RETURN => switch_to_selected(window),
        VK_TAB => {
            let backward = shift_is_held();
            move_selection(window, |tiles, selected| {
                step(tiles.len(), selected, backward)
            });
        }
        VK_Q => move_selection(window, next_group_start),
        VK_LEFT => move_selection(window, |tiles, from| neighbor(tiles, from, Direction::Left)),
        VK_RIGHT => move_selection(window, |tiles, from| {
            neighbor(tiles, from, Direction::Right)
        }),
        VK_UP => move_selection(window, |tiles, from| neighbor(tiles, from, Direction::Up)),
        VK_DOWN => move_selection(window, |tiles, from| neighbor(tiles, from, Direction::Down)),
        VIRTUAL_KEY(digit) if (VK_1.0..=VK_9.0).contains(&digit) => {
            let group = usize::from(digit - VK_1.0);
            move_selection(window, |tiles, _| group_start(tiles, group));
        }
        _ => {}
    }
}

/// Returns whether a Shift key is down
fn shift_is_held() -> bool {
    // SAFETY: this call takes no pointers
    unsafe { GetKeyState(VK_SHIFT.0.into()) < 0 }
}

/// Moves the selection to the tile `target` picks from the tiles and the current selection,
/// leaving it alone when there is none
fn move_selection(window: HWND, target: impl FnOnce(&[Tile], usize) -> Option<usize>) {
    STATE.with_borrow_mut(|state| {
        if let Some(index) = target(&state.tiles, state.selected) {
            select(state, index);
        }
    });
    // SAFETY: this call takes only a window handle
    let _ = unsafe { InvalidateRect(Some(window), None, true) };
}

/// Brings the selected window to the front, restoring it if minimized, and closes the switcher
fn switch_to_selected(window: HWND) {
    let selected =
        STATE.with_borrow(|state| state.tiles.get(state.selected).map(|tile| tile.window));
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

/// Returns the tile after the selected one, or before it when going backward, wrapping around
fn step(count: usize, selected: usize, backward: bool) -> Option<usize> {
    let step = if backward { count.checked_sub(1)? } else { 1 };
    (count > 0).then(|| (selected + step) % count)
}

/// Returns the first tile of a group
fn group_start(tiles: &[Tile], group: usize) -> Option<usize> {
    tiles.iter().position(|tile| tile.group == group)
}

/// Returns the first tile of the group after the selected one, wrapping to the first group
fn next_group_start(tiles: &[Tile], selected: usize) -> Option<usize> {
    let group = tiles.get(selected)?.group;
    group_start(tiles, group + 1).or_else(|| group_start(tiles, 0))
}

/// Returns the nearest tile in a direction, favoring tiles in line with the selected one
fn neighbor(tiles: &[Tile], selected: usize, direction: Direction) -> Option<usize> {
    let (from_x, from_y) = center(tiles.get(selected)?.area);
    let candidates = tiles.iter().enumerate().filter_map(|(index, tile)| {
        let (x, y) = center(tile.area);
        let (ahead, sideways) = match direction {
            Direction::Left => (from_x - x, y - from_y),
            Direction::Right => (x - from_x, y - from_y),
            Direction::Up => (from_y - y, x - from_x),
            Direction::Down => (y - from_y, x - from_x),
        };
        (ahead > 0.5).then(|| (index, ahead + sideways.abs() * SIDEWAYS_WEIGHT))
    });
    candidates
        .min_by(|(_, nearer), (_, farther)| nearer.total_cmp(farther))
        .map(|(index, _)| index)
}

/// Returns the middle point of a rectangle
fn center(area: Rect) -> (f32, f32) {
    (area.x + area.width / 2.0, area.y + area.height / 2.0)
}

/// Lays out the bar under the groups: a dividing line, then the app's icon and the full title
fn bar(area: Rect, tile: &Tile) -> Bar {
    let mut content = Rect {
        y: area.y + BAR_PADDING,
        height: area.height - BAR_PADDING,
        ..area
    };
    let icon = tile.icon.clone().map(|image| Icon {
        image,
        area: centered_square(take_left(&mut content, BAR_ICON_SIZE, BAR_ICON_GAP)),
    });
    Bar {
        divider: Rect {
            height: 1.0,
            ..area
        },
        icon,
        title: Label {
            text: tile.title.clone(),
            area: content,
            style: TextStyle::BarTitle,
        },
    }
}

/// Splits `width` off the left of an area, returning that part and shrinking the rest
fn take_left(area: &mut Rect, width: f32, gap: f32) -> Rect {
    let taken = Rect { width, ..*area };
    area.x += width + gap;
    area.width -= width + gap;
    taken
}

/// Returns the square as wide as a slot, centered in its height
fn centered_square(slot: Rect) -> Rect {
    Rect {
        y: slot.y + (slot.height - slot.width) / 2.0,
        height: slot.width,
        ..slot
    }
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
fn icons(layout: &Layout, apps: &[App]) -> Vec<Icon> {
    let groups = layout.groups.iter().zip(apps);
    groups
        .filter_map(|(group, app)| {
            let mut header = place(group.header);
            Some(Icon {
                image: app.icon.clone()?,
                area: centered_square(take_left(&mut header, ICON_SIZE, HEADER_GAP)),
            })
        })
        .collect()
}

/// Describes each group's app name and number
fn headers(layout: &Layout, apps: &[App]) -> Vec<Label> {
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
            take_left(&mut header, ICON_SIZE, HEADER_GAP);
        }
        labels.push(Label {
            text: app.name.clone(),
            area: header,
            style: TextStyle::GroupName,
        });
    }
    labels
}

/// Describes each window's title and last-active time above its thumbnail
fn captions(tiles: &[Tile]) -> Vec<Caption> {
    tiles
        .iter()
        .filter_map(|tile| {
            Some(Caption {
                title: tile.title.clone(),
                time: tile.last_active.clone(),
                area: shelves::caption_area(tile.area)?,
            })
        })
        .collect()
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
        state.tiles.clear();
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
        WM_KEYDOWN => handle_key(window, VIRTUAL_KEY(wparam.0 as u16)),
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

    fn tile(group: usize, x: f32, y: f32) -> Tile {
        Tile {
            window: HWND::default(),
            group,
            area: Rect {
                x,
                y,
                width: 100.0,
                height: 80.0,
            },
            title: String::new(),
            last_active: None,
            icon: None,
        }
    }

    // Two windows side by side in group 0, one below them in group 1, one to the right in group 2
    fn sample_tiles() -> Vec<Tile> {
        vec![
            tile(0, 0.0, 0.0),
            tile(0, 110.0, 0.0),
            tile(1, 0.0, 120.0),
            tile(2, 240.0, 0.0),
        ]
    }

    #[test]
    fn stepping_wraps_around_at_both_ends() {
        assert_eq!(step(4, 3, false), Some(0));
        assert_eq!(step(4, 0, true), Some(3));
        assert_eq!(step(4, 1, false), Some(2));
        assert_eq!(step(0, 0, false), None);
        assert_eq!(step(0, 0, true), None);
    }

    #[test]
    fn the_next_group_starts_at_its_first_tile_and_wraps() {
        let tiles = sample_tiles();
        assert_eq!(next_group_start(&tiles, 1), Some(2));
        assert_eq!(next_group_start(&tiles, 3), Some(0));
    }

    #[test]
    fn a_number_jumps_to_its_group_only_if_the_group_exists() {
        let tiles = sample_tiles();
        assert_eq!(group_start(&tiles, 2), Some(3));
        assert_eq!(group_start(&tiles, 5), None);
    }

    #[test]
    fn arrows_move_to_the_nearest_tile_in_line() {
        let tiles = sample_tiles();
        assert_eq!(neighbor(&tiles, 0, Direction::Right), Some(1));
        assert_eq!(neighbor(&tiles, 1, Direction::Right), Some(3));
        assert_eq!(neighbor(&tiles, 3, Direction::Left), Some(1));
        assert_eq!(neighbor(&tiles, 0, Direction::Down), Some(2));
        assert_eq!(neighbor(&tiles, 2, Direction::Up), Some(0));
    }

    #[test]
    fn arrows_stop_at_the_edges() {
        let tiles = sample_tiles();
        assert_eq!(neighbor(&tiles, 0, Direction::Left), None);
        assert_eq!(neighbor(&tiles, 0, Direction::Up), None);
        assert_eq!(neighbor(&tiles, 3, Direction::Right), None);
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

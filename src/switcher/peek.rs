//! Shows the selected window full size behind the switcher, along with the rest of its desktop
//! if that is not the current one

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_CLOAKED_APP, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmGetWindowAttribute,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, CombineRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW, GetStockObject, HBRUSH,
    HRGN, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, RGN_OR, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, FindWindowW, GetSystemMetrics, GetWindowPlacement,
    GetWindowRect, IDC_ARROW, IsIconic, IsWindowVisible, IsZoomed, LoadCursorW, RegisterClassW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WINDOWPLACEMENT, WM_LBUTTONUP,
    WNDCLASSW, WPF_RESTORETOMAXIMIZED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::desktop::desktops::{Desktop, Desktops};
use crate::desktop::monitors::Monitors;
use crate::desktop::window_list;
use crate::switcher::thumbnails::Thumbnail;
use crate::switcher::{self, Command};

/// Shows a live, full-size picture of another window
pub struct Peek {
    // Two, so that the next picture is ready in one before the other is hidden: changing a
    // single window in place would show the old picture in the new place for a moment
    windows: [HWND; 2],
    // Which of the windows holds the picture
    shown: usize,
    thumbnail: Option<Thumbnail>,
    // Covers the screen with the peeked window's desktop when that is not the current one. It
    // stays as it is while peeks move between windows of one desktop
    backdrop: HWND,
    // The wallpaper and then the desktop's windows, back to front
    backdrop_thumbnails: Vec<Thumbnail>,
    backdrop_desktop: Option<Desktop>,
}

// A live picture of one window and the part of the screen it goes on
struct Layer {
    thumbnail: Thumbnail,
    area: RECT,
    // The part of the window to show, where that is not all of it
    part: Option<RECT>,
}

// Where a window is drawn, and whether it fills its monitor and so has square corners
struct Placement {
    area: RECT,
    maximized: bool,
}

impl Peek {
    /// Creates the hidden peek windows
    pub fn create() -> Result<Self> {
        let class_name = w!("MosaicPeek");
        // SAFETY: `class` and the string outlive their calls
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(None)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                lpszClassName: class_name,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread());
            }
        }
        Ok(Self {
            windows: [create_window(class_name)?, create_window(class_name)?],
            shown: 0,
            thumbnail: None,
            backdrop: create_window(class_name)?,
            backdrop_thumbnails: Vec::new(),
            backdrop_desktop: None,
        })
    }

    /// Shows `source` where it is on the screen, or where it would return to if it is minimized,
    /// just behind `front`
    ///
    /// A window on another desktop is shown in front of the rest of that desktop, which covers
    /// the current one
    pub fn show(&mut self, source: HWND, front: HWND) {
        let desktops = Desktops::read().ok();
        let desktop = desktops.and_then(|desktops| desktops.other_desktop_of(source));
        if desktop.is_some() && desktop != self.backdrop_desktop {
            // Without its desktop behind it the window is still worth showing
            self.backdrop_thumbnails = backdrop(self.backdrop, source, front).unwrap_or_default();
        }
        let next = 1 - self.shown;
        let Ok(thumbnail) = picture(self.windows[next], source, front) else {
            return self.hide();
        };
        // SAFETY: this call takes only a window handle
        let _ = unsafe { ShowWindow(self.windows[self.shown], SW_HIDE) };
        self.thumbnail = Some(thumbnail);
        self.shown = next;
        if desktop.is_none() {
            self.hide_backdrop();
        }
        self.backdrop_desktop = desktop;
    }

    /// Hides the peek
    pub fn hide(&mut self) {
        self.thumbnail = None;
        for window in self.windows {
            // SAFETY: this call takes only a window handle
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
        self.hide_backdrop();
    }

    /// Hides the other desktop behind the peeked window
    fn hide_backdrop(&mut self) {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { ShowWindow(self.backdrop, SW_HIDE) };
        self.backdrop_thumbnails.clear();
        self.backdrop_desktop = None;
    }
}

/// Creates one hidden peek window
fn create_window(class_name: PCWSTR) -> Result<HWND> {
    // SAFETY: the strings outlive the calls
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            w!("Mosaic Peek"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    }
}

/// Fills a hidden peek window with a live picture of `source`, then shows it where `source`
/// belongs, just behind `front`
fn picture(window: HWND, source: HWND, front: HWND) -> Result<Thumbnail> {
    let mut thumbnail = Thumbnail::attach(window, source)?;
    let Placement { area, maximized } = placement(source, thumbnail.source_size())?;
    thumbnail.place(offset(area, -area.left, -area.top), u8::MAX)?;
    let corners = if maximized {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_ROUND
    };
    round_corners(window, corners);
    move_behind(window, front, area)?;
    Ok(thumbnail)
}

/// Fills the backdrop window with the wallpaper and every window on the desktop `source` is
/// on, then shows it over every monitor's usable area, just behind `front`
fn backdrop(window: HWND, source: HWND, front: HWND) -> Result<Vec<Thumbnail>> {
    let cover = virtual_screen();
    let mut layers: Vec<Layer> = wallpaper(window).into_iter().collect();
    // A window that cannot be drawn is left out
    let windows = desktop_windows(source).into_iter();
    layers.extend(windows.filter_map(|other| layer(window, other).ok()));
    let mut thumbnails = Vec::with_capacity(layers.len());
    for mut layer in layers {
        let area = offset(layer.area, -cover.left, -cover.top);
        match layer.part {
            Some(part) => layer.thumbnail.place_part(part, area)?,
            None => layer.thumbnail.place(area, u8::MAX)?,
        }
        thumbnails.push(layer.thumbnail);
    }
    round_corners(window, DWMWCP_DONOTROUND);
    let work_areas = Monitors::connected().work_areas();
    // SAFETY: `window` is live, and Windows takes over the region
    unsafe { SetWindowRgn(window, Some(region(&work_areas, cover)), false) };
    move_behind(window, front, cover)?;
    Ok(thumbnails)
}

/// Sets whether a peek window has rounded corners
fn round_corners(window: HWND, corners: DWM_WINDOW_CORNER_PREFERENCE) {
    // SAFETY: `corners` outlives the call, and the size matches it
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corners as *const DWM_WINDOW_CORNER_PREFERENCE as *const c_void,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
}

/// Shows a peek window over an area of the screen, just behind `front`, without focusing it
fn move_behind(window: HWND, front: HWND, area: RECT) -> Result<()> {
    let shown_unfocused = SWP_NOACTIVATE | SWP_SHOWWINDOW;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    // SAFETY: this call takes no pointers, and the windows are live
    unsafe {
        SetWindowPos(
            window,
            Some(front),
            area.left,
            area.top,
            width,
            height,
            shown_unfocused,
        )
    }
}

/// Readies a live picture of a window and works out where on the screen it goes
fn layer(window: HWND, source: HWND) -> Result<Layer> {
    let thumbnail = Thumbnail::attach(window, source)?;
    let Placement { area, .. } = placement(source, thumbnail.source_size())?;
    Ok(Layer {
        thumbnail,
        area,
        part: None,
    })
}

/// Readies a live picture of the wallpaper and desktop icons of every monitor
fn wallpaper(window: HWND) -> Option<Layer> {
    let mut area = RECT::default();
    // SAFETY: the string and `area` outlive their calls
    let desktop = unsafe {
        let desktop = FindWindowW(w!("Progman"), None).ok()?;
        GetWindowRect(desktop, &mut area).ok()?;
        desktop
    };
    Some(Layer {
        thumbnail: Thumbnail::attach(window, desktop).ok()?,
        area,
        // Without this only the main monitor's part is shown
        part: Some(offset(area, -area.left, -area.top)),
    })
}

/// Returns the windows showing on a window's desktop, back to front, or none if that is the
/// current desktop
fn desktop_windows(source: HWND) -> Vec<HWND> {
    let windows = window_list::top_level_windows().unwrap_or_default();
    let desktops = Desktops::read().ok();
    let sharing = desktops.and_then(|desktops| desktops.sharing_other_desktop(source, &windows));
    let mut sharing = sharing.unwrap_or_default();
    // SAFETY: these calls take only a window handle, and a stale handle simply fails
    sharing.retain(|&other| unsafe { IsWindowVisible(other).as_bool() });
    // SAFETY: as above
    sharing.retain(|&other| !unsafe { IsIconic(other) }.as_bool());
    sharing.retain(|&other| !is_hidden_by_its_app(other));
    sharing.reverse();
    sharing
}

/// Returns whether a window's own app is keeping it off the screen, as apps do with windows
/// they hold ready in the background
fn is_hidden_by_its_app(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` outlives the call, and the size matches it
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    read.is_ok() && cloaked & DWM_CLOAKED_APP != 0
}

/// Returns the rectangle that holds every monitor
fn virtual_screen() -> RECT {
    // SAFETY: these calls take no pointers
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Returns the shape that these parts of the screen make inside a window that covers `cover`,
/// which leaves the taskbars showing
fn region(parts: &[RECT], cover: RECT) -> HRGN {
    // SAFETY: these calls take no pointers, and each part's region is deleted once combined
    unsafe {
        let whole = CreateRectRgn(0, 0, 0, 0);
        for &part in parts {
            let part = offset(part, -cover.left, -cover.top);
            let part = CreateRectRgn(part.left, part.top, part.right, part.bottom);
            CombineRgn(Some(whole), Some(whole), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
        }
        whole
    }
}

/// Moves a rectangle
fn offset(area: RECT, x: i32, y: i32) -> RECT {
    RECT {
        left: area.left + x,
        top: area.top + y,
        right: area.right + x,
        bottom: area.bottom + y,
    }
}

/// Returns where a window is drawn on the screen, or where it would return to if it is
/// minimized, given the size of its picture
fn placement(source: HWND, picture: SIZE) -> Result<Placement> {
    // SAFETY: these calls take only a window handle, and a stale handle simply fails
    let (minimized, maximized) = unsafe { (IsIconic(source), IsZoomed(source)) };
    if !minimized.as_bool() {
        return Ok(Placement {
            area: visible_bounds(source)?,
            maximized: maximized.as_bool(),
        });
    }

    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `placement` outlives the call, and its length is set
    unsafe { GetWindowPlacement(source, &mut placement)? };
    let restored = placement.rcNormalPosition;
    let (work_area, monitor) = monitor_areas(restored)?;
    if placement.flags.contains(WPF_RESTORETOMAXIMIZED) {
        return Ok(Placement {
            area: work_area,
            maximized: true,
        });
    }
    // A restored position is measured from the corner of the work area, not of the monitor
    let shift = (work_area.left - monitor.left, work_area.top - monitor.top);
    Ok(Placement {
        area: inside_resize_borders(restored, picture, shift),
        maximized: false,
    })
}

/// Returns the part of a window's rectangle that is drawn: a window's rectangle includes unseen
/// resize borders at its sides and bottom, which its picture leaves out
fn inside_resize_borders(window: RECT, picture: SIZE, shift: (i32, i32)) -> RECT {
    let left = window.left + shift.0 + (window.right - window.left - picture.cx) / 2;
    let top = window.top + shift.1;
    RECT {
        left,
        top,
        right: left + picture.cx,
        bottom: top + picture.cy,
    }
}

/// Returns the rectangle a window is drawn in, without its unseen resize borders
fn visible_bounds(window: HWND) -> Result<RECT> {
    let mut bounds = RECT::default();
    // SAFETY: `bounds` outlives the call, and the size matches it
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )?;
    }
    Ok(bounds)
}

/// Returns the usable area and the whole area of the monitor that holds most of a rectangle
fn monitor_areas(area: RECT) -> Result<(RECT, RECT)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `area` and `info` outlive the calls, and `cbSize` is set
    unsafe {
        let monitor = MonitorFromRect(&area, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).ok()?;
    }
    Ok((info.rcWork, info.rcMonitor))
}

/// Handles messages for the peek window
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // A click on the window being shown switches to it
        WM_LBUTTONUP => switcher::send(Command::Commit),
        // SAFETY: the arguments are passed through unchanged from Windows
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minimized_window_is_drawn_inside_its_resize_borders() {
        let window = RECT {
            left: 100,
            top: 50,
            right: 760,
            bottom: 550,
        };
        let picture = SIZE { cx: 646, cy: 493 };
        let drawn = inside_resize_borders(window, picture, (0, 40));
        let expected = RECT {
            left: 107,
            top: 90,
            right: 753,
            bottom: 583,
        };
        assert_eq!(drawn, expected);
    }
}

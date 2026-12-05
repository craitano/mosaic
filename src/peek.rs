//! Shows the selected window full size behind the switcher

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowPlacement, IDC_ARROW, IsIconic, IsZoomed,
    LoadCursorW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
    WINDOWPLACEMENT, WM_LBUTTONUP, WNDCLASSW, WPF_RESTORETOMAXIMIZED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::switcher::{self, Command};
use crate::thumbnails::Thumbnail;

/// Shows a live, full-size picture of another window
pub struct Peek {
    // Two, so that the next picture is ready in one before the other is hidden: changing a
    // single window in place would show the old picture in the new place for a moment
    windows: [HWND; 2],
    // Which of the windows holds the picture
    shown: usize,
    thumbnail: Option<Thumbnail>,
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
        })
    }

    /// Shows `source` where it is on the screen, or where it would return to if it is minimized,
    /// just behind `front`
    pub fn show(&mut self, source: HWND, front: HWND) {
        let next = 1 - self.shown;
        let Ok(thumbnail) = picture(self.windows[next], source, front) else {
            return self.hide();
        };
        // SAFETY: this call takes only a window handle
        let _ = unsafe { ShowWindow(self.windows[self.shown], SW_HIDE) };
        self.thumbnail = Some(thumbnail);
        self.shown = next;
    }

    /// Hides the peek
    pub fn hide(&mut self) {
        self.thumbnail = None;
        for window in self.windows {
            // SAFETY: this call takes only a window handle
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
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
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let whole_window = RECT {
        right: width,
        bottom: height,
        ..Default::default()
    };
    thumbnail.place(whole_window, u8::MAX)?;
    let corners: DWM_WINDOW_CORNER_PREFERENCE = if maximized {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_ROUND
    };
    // SAFETY: `corners` outlives its call and the size matches it, and the windows are live
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corners as *const _ as *const c_void,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let shown_unfocused = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let (x, y) = (area.left, area.top);
        SetWindowPos(window, Some(front), x, y, width, height, shown_unfocused)?;
    }
    Ok(thumbnail)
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

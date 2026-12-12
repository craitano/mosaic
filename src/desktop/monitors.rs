//! A tiny icon of the monitor layout that shows which monitor a window is on

use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, WINDOWPLACEMENT,
};
use windows::core::BOOL;

use crate::layout::shelves::Rect;

const MAX_WIDTH: f32 = 24.0;
const MAX_HEIGHT: f32 = 14.0;
const GAP: f32 = 1.0;
const MIN_SIDE: f32 = 2.0;

/// A small drawing of the monitor layout with one monitor highlighted
pub struct MonitorIcon {
    pub monitors: Rc<[Rect]>,
    pub current: usize,
    pub width: f32,
    pub height: f32,
}

pub struct Monitors {
    handles: Vec<HMONITOR>,
    drawing: Rc<[Rect]>,
    width: f32,
    height: f32,
}

impl Monitors {
    /// Reads the connected monitors
    pub fn connected() -> Self {
        let mut found: Vec<(HMONITOR, RECT)> = Vec::new();
        let list = LPARAM(&raw mut found as isize);
        // SAFETY: the callback only runs during this call, while `found` is alive
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), list) };
        let bounds: Vec<Rect> = found.iter().map(|(_, bounds)| to_rect(bounds)).collect();
        let (drawing, width, height) = draw(&bounds);
        Self {
            handles: found.iter().map(|&(handle, _)| handle).collect(),
            drawing: drawing.into(),
            width,
            height,
        }
    }

    /// Returns the part of each monitor that windows can use, which leaves out the taskbar
    pub fn work_areas(&self) -> Vec<RECT> {
        let areas = self.handles.iter().filter_map(|&monitor| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` outlives the call, and `cbSize` is set
            let read = unsafe { GetMonitorInfoW(monitor, &mut info) };
            read.as_bool().then_some(info.rcWork)
        });
        areas.collect()
    }

    /// Returns the icon for a window's monitor, or nothing if there is only one monitor
    pub fn icon(&self, window: HWND) -> Option<MonitorIcon> {
        if self.handles.len() < 2 {
            return None;
        }
        let monitor = monitor_of(window);
        let current = self.handles.iter().position(|&handle| handle == monitor)?;
        Some(MonitorIcon {
            monitors: self.drawing.clone(),
            current,
            width: self.width,
            height: self.height,
        })
    }
}

/// Adds a monitor to the list passed to `EnumDisplayMonitors`
unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    bounds: *mut RECT,
    list: LPARAM,
) -> BOOL {
    // SAFETY: `list` is the pointer `connected` passed in, and Windows passes valid bounds
    unsafe {
        let found = &mut *(list.0 as *mut Vec<(HMONITOR, RECT)>);
        found.push((monitor, *bounds));
    }
    true.into()
}

/// Returns the monitor a window is on
fn monitor_of(window: HWND) -> HMONITOR {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `placement` outlives the calls, and a stale window handle simply fails
    unsafe {
        // A minimized window sits off-screen, so use the position it restores to
        if IsIconic(window).as_bool() && GetWindowPlacement(window, &mut placement).is_ok() {
            return MonitorFromRect(&placement.rcNormalPosition, MONITOR_DEFAULTTONEAREST);
        }
        MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
    }
}

/// Returns whether a window covers the whole of the monitor it is on, as a game or a video
/// playing full screen does
pub fn covers_its_monitor(window: HWND) -> bool {
    let mut area = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `area` and `info` outlive the calls, and a stale window handle simply fails
    let known = unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        // A maximized window reaches past its monitor's edges when the taskbar hides itself
        !IsZoomed(window).as_bool()
            && GetWindowRect(window, &mut area).is_ok()
            && GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    known && covers(&area, &info.rcMonitor)
}

/// Returns whether one rectangle reaches every edge of another
fn covers(area: &RECT, monitor: &RECT) -> bool {
    area.left <= monitor.left
        && area.top <= monitor.top
        && area.right >= monitor.right
        && area.bottom >= monitor.bottom
}

fn to_rect(bounds: &RECT) -> Rect {
    Rect::new(
        bounds.left as f32,
        bounds.top as f32,
        (bounds.right - bounds.left) as f32,
        (bounds.bottom - bounds.top) as f32,
    )
}

/// Scales the monitors down to icon size, returning each one's shape and the drawing's size
fn draw(bounds: &[Rect]) -> (Vec<Rect>, f32, f32) {
    let edge = |pick: fn(&Rect) -> f32, most: fn(f32, f32) -> f32| {
        bounds.iter().map(pick).reduce(most).unwrap_or(0.0)
    };
    let (left, top) = (edge(|b| b.x, f32::min), edge(|b| b.y, f32::min));
    let (right, bottom) = (edge(Rect::right, f32::max), edge(Rect::bottom, f32::max));
    let scale = (MAX_WIDTH / (right - left)).min(MAX_HEIGHT / (bottom - top));
    // Snap edges to whole pixels so the tiny shapes stay sharp
    let across = |x: f32| ((x - left) * scale).round();
    let down = |y: f32| ((y - top) * scale).round();
    let shapes = bounds.iter().map(|monitor| {
        let (x, y) = (across(monitor.x), down(monitor.y));
        let width = across(monitor.right()) - x - GAP;
        let height = down(monitor.bottom()) - y - GAP;
        Rect::new(x, y, width.max(MIN_SIDE), height.max(MIN_SIDE))
    });
    (shapes.collect(), across(right) - GAP, down(bottom) - GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDSCAPE: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };

    #[test]
    fn a_window_covers_a_monitor_only_by_reaching_every_edge() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let monitor = rect(-1920, 0, 0, 1080);
        assert!(covers(&monitor, &monitor));
        assert!(covers(&rect(-1921, -1, 1, 1081), &monitor));
        // A window that stops at the taskbar
        assert!(!covers(&rect(-1920, 0, 0, 1032), &monitor));
        assert!(!covers(&rect(0, 0, 1920, 1080), &monitor));
    }

    #[test]
    fn two_monitors_side_by_side_fill_the_width_with_a_gap_between() {
        let beside = Rect {
            x: 1920.0,
            ..LANDSCAPE
        };
        let (shapes, width, height) = draw(&[LANDSCAPE, beside]);
        assert_eq!(shapes[0], Rect::new(0.0, 0.0, 11.0, 6.0));
        assert_eq!(shapes[1], Rect::new(12.0, 0.0, 11.0, 6.0));
        assert_eq!((width, height), (23.0, 6.0));
    }

    #[test]
    fn monitors_left_of_and_above_the_primary_keep_their_places() {
        let ultrawide = Rect::new(0.0, 0.0, 3440.0, 1440.0);
        let portrait = Rect::new(-2160.0, -2131.0, 2160.0, 3840.0);
        let above = Rect::new(0.0, -1080.0, 1920.0, 1080.0);
        let (shapes, width, height) = draw(&[portrait, ultrawide, above]);
        assert!(width <= MAX_WIDTH && height <= MAX_HEIGHT);
        assert_eq!((shapes[0].x, shapes[0].y), (0.0, 0.0));
        assert!(shapes[0].height > shapes[0].width);
        assert_eq!(shapes[1].x, shapes[2].x);
        assert!(shapes[2].bottom() < shapes[1].y);
        assert!(shapes[0].right() < shapes[1].x);
    }

    #[test]
    fn a_very_wide_layout_still_shows_every_monitor() {
        let row: Vec<Rect> = (0..6)
            .map(|index| Rect {
                x: index as f32 * 1920.0,
                ..LANDSCAPE
            })
            .collect();
        let (shapes, width, _) = draw(&row);
        assert!(width <= MAX_WIDTH);
        assert!(shapes.iter().all(|shape| shape.height >= MIN_SIDE));
        assert!(shapes.windows(2).all(|pair| pair[0].right() < pair[1].x));
    }
}

//! Finds the windows Alt+Tab would offer and prints them for comparison

use std::cmp::Reverse;
use std::ffi::c_void;
use std::path::Path;
use std::rc::Rc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetLastActivePopup,
    GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR, Result};

use crate::app_info::{self, AppIcon};
use crate::recency;

const FRAME_HOST: &str = "ApplicationFrameHost";
const UNKNOWN_APP: &str = "unknown";

/// The details Mosaic shows about a window's process
struct ProcessInfo {
    app: String,
    path: Option<String>,
    administrator: bool,
}

/// Returns the windows Mosaic would show, frontmost first
pub fn switchable_windows() -> Result<Vec<HWND>> {
    let desktops = desktop_manager()?;
    let windows = top_level_windows()?;
    Ok(windows
        .into_iter()
        .filter(|&window| is_switchable(window, &desktops))
        .collect())
}

pub struct App {
    pub name: String,
    pub icon: Option<Rc<AppIcon>>,
    pub windows: Vec<HWND>,
}

/// Returns the windows Mosaic would show, grouped by app, most recently used first
pub fn windows_by_app() -> Result<Vec<App>> {
    let mut windows = switchable_windows()?;
    // Windows not used since Mosaic started come last and keep their front-to-back order
    windows.sort_by_key(|&window| Reverse(recency::last_active(window)));
    let by_program = windows.into_iter().map(|window| {
        let process = process_info(app_process_id(window));
        ((process.app, process.path), window)
    });
    let apps = group_in_order(by_program).into_iter();
    Ok(apps
        .map(|((program, path), windows)| {
            let path = path.as_deref();
            App {
                name: path.and_then(app_info::display_name).unwrap_or(program),
                icon: path.and_then(app_info::icon).map(Rc::new),
                windows,
            }
        })
        .collect())
}

/// Groups values that share a key, ordering groups and values by first appearance
fn group_in_order<K: PartialEq, V>(pairs: impl IntoIterator<Item = (K, V)>) -> Vec<(K, Vec<V>)> {
    let mut groups: Vec<(K, Vec<V>)> = Vec::new();
    for (key, value) in pairs {
        match groups.iter_mut().find(|(existing, _)| *existing == key) {
            Some((_, values)) => values.push(value),
            None => groups.push((key, vec![value])),
        }
    }
    groups
}

/// Prints one line for each window Mosaic would show
pub fn print_windows() -> Result<()> {
    let desktops = desktop_manager()?;
    println!(
        "{:<24} {:<9} {:<9} {:<9} {:<5} TITLE",
        "APP", "MONITOR", "MINIMIZED", "DESKTOP", "ADMIN"
    );
    for window in switchable_windows()? {
        print_window_details(window, &desktops);
    }
    Ok(())
}

/// Creates the object that reports which virtual desktop a window is on
fn desktop_manager() -> Result<IVirtualDesktopManager> {
    // SAFETY: COM is initialized on this thread before the manager is created, and repeat
    // initializations on the same thread are harmless
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL)
    }
}

/// Prints one window's details as a row of the table
fn print_window_details(window: HWND, desktops: &IVirtualDesktopManager) {
    let process = process_info(app_process_id(window));
    println!(
        "{:<24} {:<9} {:<9} {:<9} {:<5} {}",
        process.app,
        monitor_name(window),
        yes_no(is_minimized(window)),
        desktop_label(window, desktops),
        yes_no(process.administrator),
        window_title(window),
    );
}

/// Formats a flag for the table
fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// Returns every top-level window, frontmost first
fn top_level_windows() -> Result<Vec<HWND>> {
    let mut windows = Vec::new();
    // SAFETY: `windows` outlives the call, and the callback only uses it during the call
    unsafe {
        EnumWindows(
            Some(collect_window),
            LPARAM(&mut windows as *mut _ as isize),
        )?
    };
    Ok(windows)
}

/// Adds each enumerated window to the list passed through `list`
unsafe extern "system" fn collect_window(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: both enumerations pass a pointer to a live `Vec<HWND>`
    let windows = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
    windows.push(window);
    true.into()
}

/// Applies the rules that decide whether Alt+Tab offers a window
fn is_switchable(window: HWND, desktops: &IVirtualDesktopManager) -> bool {
    // SAFETY: these calls take only a window handle, and stale handles simply fail
    let (visible, extended_style) = unsafe {
        (
            IsWindowVisible(window).as_bool(),
            GetWindowLongW(window, GWL_EXSTYLE) as u32,
        )
    };
    if !visible || window_title(window).is_empty() {
        return false;
    }

    let forced_into_list = extended_style & WS_EX_APPWINDOW.0 != 0;
    let hidden_by_style = extended_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
    if !forced_into_list && (hidden_by_style || !leads_owner_chain(window)) {
        return false;
    }

    // Windows cloaks windows on other desktops, which still belong in the list, and also
    // background app frames, which don't
    !is_cloaked(window) || is_on_other_desktop(window, desktops)
}

/// Returns whether this is the window Alt+Tab uses to represent its owner chain
fn leads_owner_chain(window: HWND) -> bool {
    // SAFETY: these calls take only window handles, and stale handles simply fail
    unsafe {
        let mut current = HWND::default();
        let mut next = GetAncestor(window, GA_ROOTOWNER);
        while next != current {
            current = next;
            next = GetLastActivePopup(current);
            if IsWindowVisible(next).as_bool() {
                break;
            }
        }
        current == window
    }
}

/// Returns whether Windows is keeping the window off screen while it stays visible
fn is_cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` outlives the call, and the size matches it
    let result = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    result.is_ok() && cloaked != 0
}

/// Returns whether the window is on a virtual desktop other than the current one
fn is_on_other_desktop(window: HWND, desktops: &IVirtualDesktopManager) -> bool {
    // SAFETY: the manager is a live COM object, and stale handles simply fail
    let on_current = unsafe { desktops.IsWindowOnCurrentVirtualDesktop(window) };
    on_current.is_ok_and(|on_current| !on_current.as_bool())
}

/// Returns whether the window is minimized
fn is_minimized(window: HWND) -> bool {
    // SAFETY: this call takes only a window handle, and stale handles simply fail
    unsafe { IsIconic(window).as_bool() }
}

/// Returns "current", or a short ID for another desktop
fn desktop_label(window: HWND, desktops: &IVirtualDesktopManager) -> String {
    if !is_on_other_desktop(window, desktops) {
        return "current".to_string();
    }
    // SAFETY: the manager is a live COM object, and stale handles simply fail
    match unsafe { desktops.GetWindowDesktopId(window) } {
        Ok(id) => format!("{:08x}", id.data1),
        Err(_) => "unknown".to_string(),
    }
}

/// Returns the window's title, which is empty if it has none
pub fn window_title(window: HWND) -> String {
    // SAFETY: the buffer outlives the call, and its slice gives Windows the length
    unsafe {
        let length = GetWindowTextLengthW(window);
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..copied as usize])
    }
}

/// Returns the monitor's Windows name, such as DISPLAY1
fn monitor_name(window: HWND) -> String {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` outlives the call, and `cbSize` tells Windows it is the extended form
    let found = unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info as *mut _ as *mut MONITORINFO).as_bool()
    };
    if !found {
        return "unknown".to_string();
    }
    let length = info.szDevice.iter().position(|&unit| unit == 0);
    let name = String::from_utf16_lossy(&info.szDevice[..length.unwrap_or(info.szDevice.len())]);
    name.trim_start_matches(r"\\.\").to_string()
}

/// Returns the ID of the process that created the window
fn window_process_id(window: HWND) -> u32 {
    let mut process_id = 0;
    // SAFETY: `process_id` outlives the call
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    process_id
}

/// Returns the process that owns the app, looking inside the frame Store apps are hosted in
fn app_process_id(window: HWND) -> u32 {
    let frame_process = window_process_id(window);
    if process_info(frame_process).app != FRAME_HOST {
        return frame_process;
    }

    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: `children` outlives the call, and the callback only uses it during the call
    let _ = unsafe {
        EnumChildWindows(
            Some(window),
            Some(collect_window),
            LPARAM(&mut children as *mut _ as isize),
        )
    };
    children
        .into_iter()
        .map(window_process_id)
        .find(|&process| process != frame_process)
        .unwrap_or(frame_process)
}

/// Reads a process's name and whether it runs as administrator
fn process_info(process_id: u32) -> ProcessInfo {
    // SAFETY: the process handle is used only after it opens, and is closed once
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) else {
            return ProcessInfo {
                app: UNKNOWN_APP.to_string(),
                path: None,
                administrator: true,
            };
        };
        let path = process_path(process);
        let info = ProcessInfo {
            app: path
                .as_deref()
                .map_or(UNKNOWN_APP.to_string(), program_name),
            path,
            administrator: is_elevated(process),
        };
        let _ = CloseHandle(process);
        info
    }
}

/// Returns the full path of the process's program file
fn process_path(process: HANDLE) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` holds the size of `buffer`, and both outlive the call
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    result
        .is_ok()
        .then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

/// Returns a program file's name without its folder or extension
fn program_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map_or(UNKNOWN_APP.to_string(), |stem| {
            stem.to_string_lossy().into_owned()
        })
}

/// Checks elevation, treating a refused token as elevated
fn is_elevated(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: `token` outlives the call and is closed below when it opens
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_err() {
        // A normal app is refused access to an elevated process's token
        return true;
    }

    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // SAFETY: `elevation` outlives the call, the size matches it, and `token` is open
    unsafe {
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_keep_the_order_their_apps_first_appear() {
        let windows = [
            ("code", 1),
            ("chrome", 2),
            ("code", 3),
            ("spotify", 4),
            ("chrome", 5),
        ];
        assert_eq!(
            group_in_order(windows),
            [
                ("code", vec![1, 3]),
                ("chrome", vec![2, 5]),
                ("spotify", vec![4])
            ]
        );
    }

    #[test]
    fn no_windows_make_no_groups() {
        let windows: [(&str, i32); 0] = [];
        assert!(group_in_order(windows).is_empty());
    }
}

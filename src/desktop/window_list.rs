//! Finds the windows Alt+Tab would offer and groups them by app

use std::cmp::Reverse;
use std::ffi::c_void;
use std::path::Path;
use std::rc::Rc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetLastActivePopup, GetShellWindow, GetWindowLongW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR, Result};

use crate::desktop::app_info::{self, AppIcon};
use crate::desktop::audio;
use crate::desktop::desktops::{Desktop, Desktops};
use crate::desktop::monitors;
use crate::desktop::recency;
use crate::system::settings::Settings;

const FRAME_HOST: &str = "ApplicationFrameHost";
// The class of the window a Store app draws in, which sits inside a frame
const STORE_APP_CONTENT: &str = "Windows.UI.Core.CoreWindow";
const UNKNOWN_APP: &str = "unknown";

/// A process's program name, and the program's path if it could be read
struct ProcessInfo {
    app: String,
    path: Option<String>,
}

/// Returns the windows Mosaic would show, frontmost first
fn switchable_windows() -> Result<Vec<HWND>> {
    let desktops = Desktops::read()?;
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
    pub playing_audio: bool,
    // The desktop its windows are on, or nothing if that is the current one
    pub desktop: Option<Desktop>,
}

/// Returns the windows Mosaic would show, grouped by app, most recently used first, along with
/// the window a quick switch would go to
///
/// Apps on the current desktop come first, then those on each other desktop in Task View's
/// order, so an app with windows on two desktops is listed once for each
pub fn windows_by_app(backward: bool) -> Result<(Vec<App>, Option<HWND>)> {
    let windows = windows_by_recency()?;
    let quick_switch = quick_switch(&windows, backward);
    let desktops = Desktops::read().ok();
    let by_program = windows.into_iter().map(|window| {
        let desktops = desktops.as_ref();
        let desktop = desktops.and_then(|desktops| desktops.other_desktop_of(window));
        ((desktop, program(window)), window)
    });
    let apps = group_in_order(by_program).into_iter();
    let playing = playing_programs();
    let mut apps: Vec<App> = apps
        .map(|((desktop, (program, path)), windows)| {
            // Browsers and others play sound from a helper process of the same program
            let playing_audio = path.is_some() && playing.contains(&path);
            let details = path.as_deref().map(app_info::details);
            let (name, icon) = details.map_or((None, None), |app| (app.name, app.icon));
            App {
                name: name.unwrap_or(program),
                icon,
                windows,
                playing_audio,
                desktop,
            }
        })
        .collect();
    // A stable sort, so each desktop's apps stay most recently used first
    apps.sort_by_key(|app| app.desktop.as_ref().map(Desktop::order));
    Ok((apps, quick_switch))
}

/// Returns the paths of the programs that are making sound
fn playing_programs() -> Vec<Option<String>> {
    let processes = audio::playing_processes().into_iter();
    processes
        .map(|process| process_info(process).path)
        .collect()
}

/// Returns the window a quick switch would go to
pub fn quick_switch_window(backward: bool) -> Option<HWND> {
    quick_switch(&windows_by_recency().ok()?, backward)
}

/// Returns the windows of the app in front, most recently used first, or nothing if the window
/// in front is not one Mosaic would show
pub fn front_app_windows() -> Vec<HWND> {
    let windows = windows_by_recency().unwrap_or_default();
    let in_front = front_window();
    let front = windows
        .iter()
        .find(|&&window| root_owner(window) == in_front);
    let Some(app) = front.map(|&window| program(window)) else {
        return Vec::new();
    };
    windows
        .into_iter()
        .filter(|&window| program(window) == app)
        .collect()
}

/// Returns the name and path of the program a window belongs to, which tell apps apart
fn program(window: HWND) -> (String, Option<String>) {
    let process = process_info(app_process_id(window));
    (process.app, process.path)
}

/// Returns the windows Mosaic would show, most recently used first
fn windows_by_recency() -> Result<Vec<HWND>> {
    let mut windows = switchable_windows()?;
    let settings = Settings::load();
    if settings.hides_anything() {
        windows.retain(|&window| !is_hidden(window, &settings));
    }
    if settings.current_desktop_only
        && let Ok(desktops) = Desktops::read()
    {
        windows.retain(|&window| !desktops.is_elsewhere(window));
    }
    // Windows not used since Mosaic started come last and keep their front-to-back order
    windows.sort_by_key(|&window| Reverse(recency::last_active(window)));
    Ok(windows)
}

/// Returns whether the user has hidden the app a window belongs to
fn is_hidden(window: HWND, settings: &Settings) -> bool {
    let (program, path) = program(window);
    let shown_name = path.and_then(|path| app_info::details(&path).name);
    settings.hides(&program, shown_name.as_deref())
}

/// Returns the window a quick switch goes to, given the windows most recently used first: the
/// last-used one, or the least recently used one when going backward
fn quick_switch(windows: &[HWND], backward: bool) -> Option<HWND> {
    if backward {
        windows.last().copied()
    } else {
        last_used(windows)
    }
}

/// Returns the most recently used window that is not the one in front, given the windows most
/// recently used first
fn last_used(windows: &[HWND]) -> Option<HWND> {
    let in_front = front_window();
    windows
        .iter()
        .copied()
        .find(|&window| root_owner(window) != in_front)
}

/// Returns the window in front, where a dialog counts as the window that owns it
fn front_window() -> HWND {
    // SAFETY: this call takes no arguments
    root_owner(unsafe { GetForegroundWindow() })
}

/// Returns whether the window in front is an app that fills its monitor, which leaves out the
/// desktop itself
pub fn front_app_is_full_screen() -> bool {
    // SAFETY: these calls take no arguments
    let (front, desktop) = unsafe { (GetForegroundWindow(), GetShellWindow()) };
    !front.is_invalid() && front != desktop && monitors::covers_its_monitor(front)
}

/// Returns the window at the top of a window's chain of owners
fn root_owner(window: HWND) -> HWND {
    // SAFETY: this call takes only a window handle, and a stale handle simply fails
    unsafe { GetAncestor(window, GA_ROOTOWNER) }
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

/// Returns every top-level window, frontmost first
pub fn top_level_windows() -> Result<Vec<HWND>> {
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
fn is_switchable(window: HWND, desktops: &Desktops) -> bool {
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
    // On another desktop a Store app's content leaves its frame and would be listed beside it
    if is_store_app_content(window) {
        return false;
    }

    let forced_into_list = extended_style & WS_EX_APPWINDOW.0 != 0;
    let hidden_by_style = extended_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
    if !forced_into_list && (hidden_by_style || !leads_owner_chain(window)) {
        return false;
    }

    // Windows cloaks windows on other desktops, which still belong in the list, and also
    // background app frames, which don't
    !is_cloaked(window) || desktops.is_elsewhere(window)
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
    let content = children.into_iter().chain(detached_content(window));
    content
        .map(window_process_id)
        .find(|&process| process != frame_process)
        .unwrap_or(frame_process)
}

/// Returns the content window of a Store app's frame when it is not inside the frame, which is
/// how Windows keeps it while the app is on another desktop
fn detached_content(frame: HWND) -> Option<HWND> {
    let title = window_title(frame);
    let windows = top_level_windows().ok()?;
    windows
        .into_iter()
        .find(|&window| is_store_app_content(window) && window_title(window) == title)
}

/// Returns whether this is the window a Store app draws in
fn is_store_app_content(window: HWND) -> bool {
    let mut buffer = [0u16; 64];
    // SAFETY: the buffer outlives the call, and its slice gives Windows the length
    let copied = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..copied as usize]) == STORE_APP_CONTENT
}

/// Reads a process's program name and path
fn process_info(process_id: u32) -> ProcessInfo {
    // SAFETY: the process handle is used only after it opens, and is closed once
    let path = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)
            .ok()
            .and_then(|process| {
                let path = process_path(process);
                let _ = CloseHandle(process);
                path
            })
    };
    ProcessInfo {
        app: path
            .as_deref()
            .map_or(UNKNOWN_APP.to_string(), program_name),
        path,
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

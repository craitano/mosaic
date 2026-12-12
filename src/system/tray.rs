//! System tray icon and its menu

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HICON, MENU_ITEM_FLAGS,
    MF_CHECKED, MF_STRING, MF_UNCHECKED, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_NCCREATE,
    WM_NULL, WM_SETTINGCHANGE, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{Result, w};

use crate::drawing::theme::Theme;
use crate::system::keyboard_hook;
use crate::system::settings;
use crate::system::startup;
use crate::system::tray_icon;

const ICON_ID: u32 = 1;
const CALLBACK_MESSAGE: u32 = WM_APP + 1;
const QUIT_COMMAND: usize = 1;
const REPLACE_COMMAND: usize = 2;
const SETTINGS_COMMAND: usize = 3;
const STARTUP_COMMAND: usize = 4;
const TOOLTIP: &str = "Mosaic";

/// Data owned by the tray window and freed when it is destroyed
struct TrayState {
    icon: HICON,
    theme: Theme,
    taskbar_created: u32,
}

/// Creates the hidden window that owns the tray icon and its menu
pub fn create() -> Result<()> {
    // SAFETY: `class` and the strings outlive their calls, and the window takes ownership of
    // `state` during creation
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class_name = w!("MosaicTray");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        let theme = Theme::taskbar();
        let state = Box::new(TrayState {
            icon: tray_icon::create(theme)?,
            theme,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        });
        let state = Box::into_raw(state);

        // A top-level window is required: message-only windows miss the TaskbarCreated broadcast
        // On failure `state` is leaked: WM_DESTROY may have freed it, and the app is exiting
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("Mosaic"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            Some(state as *const c_void),
        )?;
        add_icon(window, (*state).icon);
        Ok(())
    }
}

/// Returns the fields that identify this app's icon to the shell
fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

/// Adds the icon to the tray and enables version 4 callbacks
fn add_icon(window: HWND, icon: HICON) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = CALLBACK_MESSAGE;
    data.hIcon = icon;
    for (slot, unit) in data.szTip.iter_mut().zip(TOOLTIP.encode_utf16()) {
        *slot = unit;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;

    // SAFETY: `data` is fully initialized and outlives both calls
    unsafe {
        // Failure is ignored because TaskbarCreated retries once the shell is ready
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

/// Redraws the icon if the taskbar's light or dark mode has changed
fn refresh_icon(window: HWND, state: &mut TrayState) {
    let theme = Theme::taskbar();
    if theme == state.theme {
        return;
    }
    let Ok(icon) = tray_icon::create(theme) else {
        return;
    };

    let mut data = icon_data(window);
    data.uFlags = NIF_ICON;
    data.hIcon = icon;
    // SAFETY: `data` is fully initialized, and the old icon is no longer shown once replaced
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        let _ = DestroyIcon(state.icon);
    }
    state.icon = icon;
    state.theme = theme;
}

/// Removes the icon from the tray
fn remove_icon(window: HWND) {
    // SAFETY: the icon data is fully initialized and outlives the call
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
    }
}

/// Shows the tray menu at the given screen position and runs the chosen command
fn show_menu(window: HWND, position: POINT) -> Result<()> {
    // SAFETY: `window` is the live tray window, and `menu` is valid until destroyed here
    unsafe {
        let menu = CreatePopupMenu()?;
        AppendMenuW(
            menu,
            MF_STRING | check_mark(keyboard_hook::enabled()),
            REPLACE_COMMAND,
            w!("Replace Alt+Tab"),
        )?;
        AppendMenuW(
            menu,
            MF_STRING | check_mark(startup::enabled()),
            STARTUP_COMMAND,
            w!("Start with Windows"),
        )?;
        AppendMenuW(menu, MF_STRING, SETTINGS_COMMAND, w!("Settings"))?;
        AppendMenuW(menu, MF_STRING, QUIT_COMMAND, w!("Quit Mosaic"))?;

        // Without foreground the menu would not dismiss when clicking elsewhere
        let _ = SetForegroundWindow(window);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            position.x,
            position.y,
            None,
            window,
            None,
        );
        // Windows needs a follow-up message to dismiss tray menus reliably
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        DestroyMenu(menu)?;

        match command.0 as usize {
            QUIT_COMMAND => DestroyWindow(window)?,
            REPLACE_COMMAND => keyboard_hook::set_enabled(!keyboard_hook::enabled()),
            SETTINGS_COMMAND => settings::open_in_editor(),
            STARTUP_COMMAND => startup::set_enabled(!startup::enabled()),
            _ => {}
        }
    }
    Ok(())
}

/// Returns the menu flag that shows or hides an item's check mark
fn check_mark(checked: bool) -> MENU_ITEM_FLAGS {
    if checked { MF_CHECKED } else { MF_UNCHECKED }
}

/// Reads the menu anchor packed into wParam by version 4 tray callbacks
fn callback_position(wparam: WPARAM) -> POINT {
    // Signed because monitors left of or above the primary have negative coordinates
    POINT {
        x: (wparam.0 & 0xFFFF) as u16 as i16 as i32,
        y: ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
    }
}

/// Handles messages for the hidden tray window
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: WM_NCCREATE carries a valid CREATESTRUCTW, and the stored `state` stays valid until
    // WM_DESTROY clears and frees it, all on this thread
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
        }

        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut TrayState;
        if state.is_null() {
            return DefWindowProcW(window, message, wparam, lparam);
        }

        match message {
            CALLBACK_MESSAGE if (lparam.0 & 0xFFFF) as u32 == WM_CONTEXTMENU => {
                let _ = show_menu(window, callback_position(wparam));
                LRESULT(0)
            }
            WM_COMMAND if wparam.0 & 0xFFFF == QUIT_COMMAND => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                refresh_icon(window, &mut *state);
                LRESULT(0)
            }
            WM_DESTROY => {
                remove_icon(window);
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                let state = Box::from_raw(state);
                let _ = DestroyIcon(state.icon);
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Explorer restarted, and its new taskbar has forgotten the icon
            _ if message == (*state).taskbar_created => {
                add_icon(window, (*state).icon);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

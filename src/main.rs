//! Mosaic, a replacement for the Windows Alt+Tab switcher

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_info;
mod painter;
mod palette;
mod recency;
mod shelves;
mod single_instance;
mod switcher;
mod theme;
mod thumbnails;
mod tray;
mod tray_icon;
mod window_list;

use single_instance::SingleInstance;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};
use windows::core::Result;

const LIST_WINDOWS_FLAG: &str = "--list-windows";

/// Runs Mosaic until the user quits it
fn main() -> Result<()> {
    // Checked first so the list also works while the tray app is running
    if std::env::args().any(|argument| argument == LIST_WINDOWS_FLAG) {
        return window_list::print_windows();
    }

    let Some(_instance) = SingleInstance::acquire()? else {
        return Ok(());
    };
    tray::create()?;
    switcher::create()?;
    recency::start();
    run_message_loop();
    Ok(())
}

/// Keeps Mosaic running and responding to Windows messages until the app quits
fn run_message_loop() {
    let mut message = MSG::default();
    // SAFETY: `message` outlives every call that borrows it
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

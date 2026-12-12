//! Mosaic, a replacement for the Windows Alt+Tab switcher

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_info;
mod arrange;
mod attention;
mod audio;
mod canvas;
mod closing;
mod desktop_moves;
mod desktops;
mod keyboard_hook;
mod menu;
mod monitors;
mod navigation;
mod overlay;
mod painter;
mod palette;
mod peek;
mod recency;
mod registry;
mod settings;
mod shelves;
mod single_instance;
mod startup;
mod switcher;
mod theme;
mod thumbnails;
mod tray;
mod tray_icon;
mod window_list;
mod window_state;

use single_instance::SingleInstance;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};
use windows::core::Result;

/// Runs Mosaic until the user quits it
fn main() -> Result<()> {
    let Some(_instance) = SingleInstance::acquire()? else {
        return Ok(());
    };
    tray::create()?;
    switcher::create()?;
    recency::start();
    keyboard_hook::start();
    run_message_loop();
    switcher::release_everything();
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

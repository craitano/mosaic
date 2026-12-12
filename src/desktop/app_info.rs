//! Reads an app's display name and icon from its program file

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;

use windows::Win32::Storage::FileSystem::{
    FILE_FLAGS_AND_ATTRIBUTES, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
use windows::core::{HSTRING, PCWSTR, w};

pub struct AppIcon(HICON);

impl AppIcon {
    /// Returns the icon's handle, which stays valid while this value lives
    pub fn handle(&self) -> HICON {
        self.0
    }
}

impl Drop for AppIcon {
    /// Frees the icon
    fn drop(&mut self) {
        // SAFETY: the icon was created for this value and is not used after this
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

/// What the switcher shows for a program
#[derive(Clone)]
pub struct AppDetails {
    /// The name the program file describes itself with, such as "Visual Studio Code"
    pub name: Option<String>,
    pub icon: Option<Rc<AppIcon>>,
}

thread_local! {
    // Reading a program file takes a few milliseconds, so each program is read once and kept
    // until Mosaic quits
    static DETAILS: RefCell<HashMap<String, AppDetails>> = RefCell::default();
}

/// Returns the display name and icon of a program file
pub fn details(path: &str) -> AppDetails {
    if let Some(known) = DETAILS.with_borrow(|details| details.get(path).cloned()) {
        return known;
    }
    let read = AppDetails {
        name: display_name(path),
        icon: icon(path).map(Rc::new),
    };
    DETAILS.with_borrow_mut(|details| details.insert(path.to_string(), read.clone()));
    read
}

/// Returns the icon Windows shows for a program file
fn icon(path: &str) -> Option<AppIcon> {
    let mut info = SHFILEINFOW::default();
    // SAFETY: `info` outlives the call, and its size is passed with it
    let found = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(path),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    (found != 0 && !info.hIcon.is_invalid()).then_some(AppIcon(info.hIcon))
}

/// Returns the name a program file describes itself with, such as "Visual Studio Code"
fn display_name(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: `version` is as large as Windows asked for and outlives the calls that read it
    let version = unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        let mut version = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, version.as_mut_ptr() as *mut c_void).ok()?;
        version
    };

    // Names are stored per language, so the first language the file lists is used
    let language = version_value(&version, w!("\\VarFileInfo\\Translation"))?;
    let (language, code_page) = (language.first()?, language.get(1)?);
    let key = format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription");
    let name = version_value(&version, PCWSTR(HSTRING::from(key).as_ptr()))?;
    Some(text_before_terminator(name)).filter(|name| !name.is_empty())
}

/// Returns the text before the first terminator, since some files report a length that runs
/// past the end of the value
fn text_before_terminator(units: &[u16]) -> String {
    let end = units.iter().position(|&unit| unit == 0);
    let text = String::from_utf16_lossy(&units[..end.unwrap_or(units.len())]);
    text.trim().to_string()
}

/// Looks up one value in a file's version details, as 16-bit units
fn version_value(version: &[u8], key: PCWSTR) -> Option<&[u16]> {
    let mut value = ptr::null_mut();
    let mut length = 0;
    // SAFETY: `version` holds complete version details, and Windows returns a pointer into it
    // with `length` units, so the slice lives as long as `version`
    unsafe {
        let found = VerQueryValueW(
            version.as_ptr() as *const c_void,
            key,
            &mut value,
            &mut length,
        );
        if !found.as_bool() || value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(
            value as *const u16,
            length as usize,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stops_at_its_terminator() {
        let units: Vec<u16> = "Spotify\0FileV".encode_utf16().collect();
        assert_eq!(text_before_terminator(&units), "Spotify");
    }

    #[test]
    fn a_name_without_a_terminator_is_kept_whole() {
        let units: Vec<u16> = " Google Chrome ".encode_utf16().collect();
        assert_eq!(text_before_terminator(&units), "Google Chrome");
    }
}

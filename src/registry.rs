//! Reads and writes the current user's registry settings

use std::ffi::c_void;

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, Result};

/// Reads a value stored as raw bytes
pub fn read_bytes(key: &str, setting: PCWSTR) -> Option<Vec<u8>> {
    read_value(key, setting, RRF_RT_REG_BINARY)
}

/// Reads a value stored as text
pub fn read_text(key: &str, setting: PCWSTR) -> Option<String> {
    let bytes = read_value(key, setting, RRF_RT_REG_SZ)?;
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// Stores a value as text, creating its key if needed
pub fn write_text(key: &str, setting: PCWSTR, text: &str) -> Result<()> {
    let key = HSTRING::from(key);
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let size = size_of_val(units.as_slice()) as u32;
    // SAFETY: the strings and `units` outlive the call, and `size` is the length of `units`
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            setting,
            REG_SZ.0,
            Some(units.as_ptr() as *const c_void),
            size,
        )
        .ok()
    }
}

/// Removes a value, if it is there
pub fn delete_value(key: &str, setting: PCWSTR) {
    let key = HSTRING::from(key);
    // SAFETY: the strings outlive the call
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, setting) };
}

/// Reads a value of the given kind
fn read_value(key: &str, setting: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let key = HSTRING::from(key);
    let mut size = 0u32;
    // SAFETY: `size` outlives the call, and with no buffer only the size is written
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            setting,
            kind,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let mut value = vec![0u8; size as usize];
    // SAFETY: `value` and `size` outlive the call, and `size` matches the buffer
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            setting,
            kind,
            None,
            Some(value.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    value.truncate(size as usize);
    Some(value)
}

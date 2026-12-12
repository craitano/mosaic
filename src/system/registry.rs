//! Reads the registry, and writes the current user's settings in it

use std::ffi::c_void;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, REG_SZ, RRF_RT_REG_BINARY,
    RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, Result};

/// Reads one of the current user's values stored as raw bytes
pub fn read_bytes(key: &str, setting: PCWSTR) -> Option<Vec<u8>> {
    read_value(HKEY_CURRENT_USER, key, setting, RRF_RT_REG_BINARY)
}

/// Reads one of the current user's values stored as text
pub fn read_text(key: &str, setting: PCWSTR) -> Option<String> {
    let bytes = read_value(HKEY_CURRENT_USER, key, setting, RRF_RT_REG_SZ)?;
    Some(text_from(&bytes))
}

/// Reads one of the whole PC's values stored as text
pub fn read_machine_text(key: &str, setting: PCWSTR) -> Option<String> {
    let bytes = read_value(HKEY_LOCAL_MACHINE, key, setting, RRF_RT_REG_SZ)?;
    Some(text_from(&bytes))
}

/// Reads one of the whole PC's values stored as a number
pub fn read_machine_number(key: &str, setting: PCWSTR) -> Option<u32> {
    let bytes = read_value(HKEY_LOCAL_MACHINE, key, setting, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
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

/// Decodes text as the registry stores it, up to its closing zero
fn text_from(bytes: &[u8]) -> String {
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Reads a value of the given kind from under `root`
fn read_value(root: HKEY, key: &str, setting: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let key = HSTRING::from(key);
    let mut size = 0u32;
    // SAFETY: `size` outlives the call, and with no buffer only the size is written
    unsafe {
        RegGetValueW(root, &key, setting, kind, None, None, Some(&mut size))
            .ok()
            .ok()?;
    }
    let mut value = vec![0u8; size as usize];
    // SAFETY: `value` and `size` outlive the call, and `size` matches the buffer
    unsafe {
        RegGetValueW(
            root,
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

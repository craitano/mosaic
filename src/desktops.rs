//! Tells which virtual desktop a window is on, with the desktops' names and order

use std::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::core::{GUID, HSTRING, PCWSTR, Result, w};

// Where Windows keeps the desktops' order and names, in a format it does not document
const DESKTOPS_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
const UNKNOWN_DESKTOP: &str = "Other desktop";

/// A virtual desktop other than the current one
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
    id: u128,
    /// Its place in Task View, counting from zero, or nothing if Windows did not say
    pub position: Option<usize>,
    pub name: String,
}

impl Desktop {
    /// Returns a value that sorts desktops into Task View's order, with unplaced ones last
    pub fn order(&self) -> (usize, u128) {
        (self.position.unwrap_or(usize::MAX), self.id)
    }
}

pub struct Desktops {
    manager: IVirtualDesktopManager,
    // In Task View's order, and empty if it could not be read
    order: Vec<GUID>,
}

impl Desktops {
    /// Connects to Windows' record of which desktop each window is on
    pub fn read() -> Result<Self> {
        // SAFETY: COM is initialized on this thread before the manager is created, and repeat
        // initializations on the same thread are harmless
        let manager = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL)?
        };
        let order = read_value(DESKTOPS_KEY, w!("VirtualDesktopIDs"), RRF_RT_REG_BINARY);
        Ok(Self {
            manager,
            order: order.as_deref().map(desktop_ids).unwrap_or_default(),
        })
    }

    /// Returns whether a window is on a desktop other than the current one
    pub fn is_elsewhere(&self, window: HWND) -> bool {
        // SAFETY: the manager is a live COM object, and stale handles simply fail
        let on_current = unsafe { self.manager.IsWindowOnCurrentVirtualDesktop(window) };
        on_current.is_ok_and(|on_current| !on_current.as_bool())
    }

    /// Returns the desktop a window is on, or nothing if that is the current one
    pub fn other_desktop_of(&self, window: HWND) -> Option<Desktop> {
        let id = self.other_desktop_id(window)?;
        let position = self.order.iter().position(|&other| other == id);
        Some(Desktop {
            id: id.to_u128(),
            position,
            name: stored_name(id).unwrap_or_else(|| generic_name(position)),
        })
    }

    /// Returns which of `windows` are on the same desktop as `window`, in the order given, or
    /// nothing if that is the current desktop
    pub fn sharing_other_desktop(&self, window: HWND, windows: &[HWND]) -> Option<Vec<HWND>> {
        let desktop = self.other_desktop_id(window)?;
        let sharing = windows
            .iter()
            .copied()
            .filter(|&other| self.other_desktop_id(other) == Some(desktop));
        Some(sharing.collect())
    }

    /// Returns the identifier of the desktop a window is on, or nothing if that is the current
    /// one
    fn other_desktop_id(&self, window: HWND) -> Option<GUID> {
        if !self.is_elsewhere(window) {
            return None;
        }
        // SAFETY: the manager is a live COM object, and stale handles simply fail
        unsafe { self.manager.GetWindowDesktopId(window) }.ok()
    }
}

/// Returns the name Task View shows for a desktop that has not been given one
fn generic_name(position: Option<usize>) -> String {
    match position {
        Some(position) => format!("Desktop {}", position + 1),
        None => UNKNOWN_DESKTOP.to_string(),
    }
}

/// Returns the name the user gave a desktop
fn stored_name(id: GUID) -> Option<String> {
    let key = format!("{DESKTOPS_KEY}\\Desktops\\{{{id:?}}}");
    let bytes = read_value(&key, w!("Name"), RRF_RT_REG_SZ)?;
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .take_while(|&unit| unit != 0)
        .collect();
    let name = String::from_utf16_lossy(&units);
    (!name.is_empty()).then_some(name)
}

/// Splits the stored list of desktops into their identifiers, 16 bytes each
fn desktop_ids(bytes: &[u8]) -> Vec<GUID> {
    let (ids, _) = bytes.as_chunks::<{ size_of::<GUID>() }>();
    ids.iter()
        .map(|id| {
            GUID::from_values(
                u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
                u16::from_le_bytes([id[4], id[5]]),
                u16::from_le_bytes([id[6], id[7]]),
                [id[8], id[9], id[10], id[11], id[12], id[13], id[14], id[15]],
            )
        })
        .collect()
}

/// Reads a value of the given kind from the current user's registry settings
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_identifiers_are_read_sixteen_bytes_at_a_time() {
        let mut bytes = vec![
            0x4A, 0x38, 0x80, 0x7A, 0x41, 0xA2, 0x95, 0x43, 0x83, 0x14, 0x20, 0x89, 0xEB, 0xBF,
            0xE7, 0xB6,
        ];
        bytes.extend([0u8; 16]);
        bytes.extend([1, 2, 3]);
        let ids = desktop_ids(&bytes);
        assert_eq!(ids.len(), 2);
        assert_eq!(
            format!("{:?}", ids[0]),
            "7A80384A-A241-4395-8314-2089EBBFE7B6"
        );
    }

    #[test]
    fn unnamed_desktops_are_named_by_their_place() {
        assert_eq!(generic_name(Some(1)), "Desktop 2");
        assert_eq!(generic_name(None), "Other desktop");
    }

    #[test]
    fn desktops_sort_in_task_view_order_with_unplaced_ones_last() {
        let desktop = |id, position| Desktop {
            id,
            position,
            name: String::new(),
        };
        let mut desktops = [desktop(1, None), desktop(2, Some(3)), desktop(3, Some(1))];
        desktops.sort_by_key(Desktop::order);
        let ids: Vec<u128> = desktops.iter().map(|desktop| desktop.id).collect();
        assert_eq!(ids, [3, 2, 1]);
    }
}

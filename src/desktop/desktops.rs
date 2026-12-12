//! Tells which virtual desktop a window is on, with the desktops' names and order

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::core::{GUID, Result, w};

use crate::system::registry;

// Where Windows keeps the desktops' order and names, in a format it does not document
const DESKTOPS_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
const UNKNOWN_DESKTOP: &str = "Other desktop";
const CURRENT_DESKTOP: &str = "This desktop";

/// A virtual desktop other than the current one
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
    id: u128,
    /// Its place in Task View, counting from zero, or nothing if Windows did not say
    pub position: Option<usize>,
    pub name: String,
}

impl Desktop {
    /// Returns the identifier Windows knows the desktop by
    pub fn id(&self) -> GUID {
        GUID::from_u128(self.id)
    }

    /// Returns a value that sorts desktops into Task View's order, with unplaced ones last
    pub fn order(&self) -> (usize, u128) {
        (self.position.unwrap_or(usize::MAX), self.id)
    }
}

/// A desktop a window can be moved to
#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    pub id: GUID,
    pub name: String,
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
        let order = registry::read_bytes(DESKTOPS_KEY, w!("VirtualDesktopIDs"));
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

    /// Returns the desktop listed after a window's own in the switcher, or before it, given the
    /// desktop being shown
    pub fn neighbor_of(&self, window: HWND, current: GUID, after: bool) -> Option<GUID> {
        // SAFETY: the manager is a live COM object, and stale handles simply fail
        let own = unsafe { self.manager.GetWindowDesktopId(window) }.ok()?;
        neighbor(&self.order, current, own, after)
    }

    /// Returns every desktop as the switcher lists them, given the desktop being shown
    pub fn listed(&self, current: GUID) -> Vec<Destination> {
        let named = |id: GUID| {
            let position = self.order.iter().position(|&other| other == id);
            match id == current {
                true => CURRENT_DESKTOP.to_string(),
                false => stored_name(id).unwrap_or_else(|| generic_name(position)),
            }
        };
        let ids = listed_ids(&self.order, current).into_iter();
        ids.map(|id| Destination {
            id,
            name: named(id),
        })
        .collect()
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

/// Returns the desktops in the order the switcher lists them: the current one first, then the
/// rest in Task View's order
fn listed_ids(order: &[GUID], current: GUID) -> Vec<GUID> {
    let others = order.iter().copied().filter(|&id| id != current);
    std::iter::once(current).chain(others).collect()
}

/// Returns the desktop listed after `own` in the switcher, or before it
fn neighbor(order: &[GUID], current: GUID, own: GUID, after: bool) -> Option<GUID> {
    let listed = listed_ids(order, current);
    let place = listed.iter().position(|&id| id == own)?;
    let target = if after {
        place + 1
    } else {
        place.checked_sub(1)?
    };
    listed.get(target).copied()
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
    let name = registry::read_text(&key, w!("Name"))?;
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
    fn neighbors_follow_the_switcher_with_the_current_desktop_first() {
        let [first, second, third] = [1, 2, 3].map(GUID::from_u128);
        let order = [first, second, third];
        assert_eq!(neighbor(&order, second, second, true), Some(first));
        assert_eq!(neighbor(&order, second, first, true), Some(third));
        assert_eq!(neighbor(&order, second, first, false), Some(second));
        assert_eq!(neighbor(&order, second, second, false), None);
        assert_eq!(neighbor(&order, second, third, true), None);
    }

    #[test]
    fn a_desktop_missing_from_the_stored_order_has_no_neighbors() {
        let [first, second, unknown] = [1, 2, 9].map(GUID::from_u128);
        assert_eq!(neighbor(&[first, second], first, unknown, true), None);
        assert_eq!(neighbor(&[], first, first, true), None);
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

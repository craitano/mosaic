//! Moves windows between virtual desktops, through parts of Windows that are not documented
//! and can change in any update

use std::ffi::c_void;

use windows::Win32::Foundation::{E_INVALIDARG, HWND};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    IServiceProvider,
};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, Result, interface, w};

use crate::desktop::desktops::{Desktops, Destination};
use crate::system::registry;

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
const DESKTOP_MANAGER_SERVICE: GUID = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);

const VERSION_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
// The layouts below were last seen to change in this build of Windows, and older builds answer
// to the same identifiers with different layouts
const OLDEST_KNOWN_BUILD: (u32, u32) = (26100, 2605);

// The methods of each interface must stay in Windows' order, since each is called by its place
// in the list. Methods after the last one used are left out

#[interface("53F5CA0B-158F-4124-900C-057158060B27")]
unsafe trait IVirtualDesktopManagerInternal: IUnknown {
    unsafe fn desktop_count(&self, count: *mut u32) -> HRESULT;
    unsafe fn move_view_to_desktop(&self, view: *mut c_void, desktop: *mut c_void) -> HRESULT;
    unsafe fn can_move_view(&self, view: *mut c_void, can_move: *mut i32) -> HRESULT;
    unsafe fn current_desktop(&self, desktop: *mut Option<IVirtualDesktop>) -> HRESULT;
    unsafe fn desktops(&self, desktops: *mut Option<IObjectArray>) -> HRESULT;
    unsafe fn adjacent_desktop(
        &self,
        desktop: *mut c_void,
        direction: u32,
        adjacent: *mut Option<IVirtualDesktop>,
    ) -> HRESULT;
    unsafe fn switch_desktop(&self, desktop: *mut c_void) -> HRESULT;
    unsafe fn switch_desktop_with_front_view(&self, desktop: *mut c_void) -> HRESULT;
    unsafe fn create_desktop(&self, desktop: *mut Option<IVirtualDesktop>) -> HRESULT;
}

#[interface("3F07F4BE-B107-441A-AF0F-39D82529072C")]
unsafe trait IVirtualDesktop: IUnknown {
    unsafe fn is_view_visible(&self, view: *mut c_void, visible: *mut u32) -> HRESULT;
    unsafe fn id(&self, id: *mut GUID) -> HRESULT;
}

#[interface("1841C6D7-4F9D-42C0-AF41-8747538F10E5")]
unsafe trait IApplicationViewCollection: IUnknown {
    unsafe fn views(&self, views: *mut c_void) -> HRESULT;
    unsafe fn views_by_z_order(&self, views: *mut c_void) -> HRESULT;
    unsafe fn views_by_app(&self, app: *const u16, views: *mut c_void) -> HRESULT;
    unsafe fn view_for_window(&self, window: HWND, view: *mut Option<IUnknown>) -> HRESULT;
}

/// Moves a window to the desktop listed after its own in the switcher, or before it, and returns
/// whether it moved
pub fn move_to_neighbor(window: HWND, after: bool) -> bool {
    let moved = || {
        let mover = DesktopMover::connect()?;
        let current = mover.current_desktop().ok()?;
        let target = Desktops::read().ok()?.neighbor_of(window, current, after)?;
        mover.move_window(window, target).ok()
    };
    moved().is_some()
}

/// Returns the desktops a window can be moved to, as the switcher lists them, or none if this
/// build of Windows is not one that moving is known to work on
pub fn destinations() -> Vec<Destination> {
    let listed = || {
        let current = DesktopMover::connect()?.current_desktop().ok()?;
        Some(Desktops::read().ok()?.listed(current))
    };
    listed().unwrap_or_default()
}

/// Moves a window to a desktop, and returns whether it moved
pub fn move_to(window: HWND, desktop: GUID) -> bool {
    DesktopMover::connect().is_some_and(|mover| mover.move_window(window, desktop).is_ok())
}

/// Shows another desktop, and returns whether it did
pub fn switch_to(desktop: GUID) -> bool {
    DesktopMover::connect().is_some_and(|mover| mover.switch_to(desktop).is_ok())
}

/// Moves a window to a new desktop made for it, and returns whether it moved
pub fn move_to_new(window: HWND) -> bool {
    DesktopMover::connect().is_some_and(|mover| mover.move_to_new(window).is_ok())
}

struct DesktopMover {
    manager: IVirtualDesktopManagerInternal,
    views: IApplicationViewCollection,
}

impl DesktopMover {
    /// Connects to the part of Windows that moves windows, or returns nothing if this build of
    /// Windows is not one it is known to work on
    fn connect() -> Option<Self> {
        if !is_known_build(windows_build()?) {
            return None;
        }
        // SAFETY: COM is initialized on this thread before the shell is asked for, and repeat
        // initializations on the same thread are harmless
        let shell: IServiceProvider = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
            CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER).ok()?
        };
        // SAFETY: the shell is a live COM object, and it refuses interfaces it does not have
        unsafe {
            Some(Self {
                manager: shell.QueryService(&DESKTOP_MANAGER_SERVICE).ok()?,
                views: shell.QueryService(&IApplicationViewCollection::IID).ok()?,
            })
        }
    }

    /// Returns the identifier of the desktop being shown
    fn current_desktop(&self) -> Result<GUID> {
        let mut desktop = None;
        // SAFETY: the manager is a live COM object, and `desktop` outlives the call
        unsafe { self.manager.current_desktop(&mut desktop) }.ok()?;
        let mut id = GUID::zeroed();
        // SAFETY: the desktop is a live COM object, and `id` outlives the call
        unsafe { desktop.ok_or(E_INVALIDARG)?.id(&mut id) }.ok()?;
        Ok(id)
    }

    /// Moves a window to the desktop with the given identifier
    fn move_window(&self, window: HWND, desktop: GUID) -> Result<()> {
        let desktop = self.desktop(desktop)?;
        self.move_view(&self.view(window)?, &desktop)
    }

    /// Shows the desktop with the given identifier
    fn switch_to(&self, desktop: GUID) -> Result<()> {
        let desktop = self.desktop(desktop)?;
        // SAFETY: the desktop stays alive for the call, which only borrows it
        unsafe { self.manager.switch_desktop(desktop.as_raw()).ok() }
    }

    /// Makes a new desktop after the others and moves a window to it
    fn move_to_new(&self, window: HWND) -> Result<()> {
        // Found first, so that a window that cannot be moved leaves no empty desktop behind
        let view = self.view(window)?;
        let mut desktop = None;
        // SAFETY: the manager is a live COM object, and `desktop` outlives the call
        unsafe { self.manager.create_desktop(&mut desktop) }.ok()?;
        self.move_view(&view, &desktop.ok_or(E_INVALIDARG)?)
    }

    /// Returns what Windows moves between desktops for a window
    fn view(&self, window: HWND) -> Result<IUnknown> {
        let mut view = None;
        // SAFETY: the collection is a live COM object, `view` outlives the call, and stale
        // handles simply fail
        unsafe { self.views.view_for_window(window, &mut view) }.ok()?;
        Ok(view.ok_or(E_INVALIDARG)?)
    }

    /// Moves a window's view to a desktop
    fn move_view(&self, view: &IUnknown, desktop: &IVirtualDesktop) -> Result<()> {
        // SAFETY: the view and desktop stay alive for the call, which only borrows them
        unsafe {
            self.manager
                .move_view_to_desktop(view.as_raw(), desktop.as_raw())
                .ok()
        }
    }

    /// Finds the desktop with the given identifier
    fn desktop(&self, wanted: GUID) -> Result<IVirtualDesktop> {
        let mut desktops = None;
        // SAFETY: the manager is a live COM object, and `desktops` outlives the call
        unsafe { self.manager.desktops(&mut desktops) }.ok()?;
        let desktops = desktops.ok_or(E_INVALIDARG)?;
        // SAFETY: the list is a live COM object
        let count = unsafe { desktops.GetCount() }?;
        for index in 0..count {
            // SAFETY: `index` is within the list, which refuses entries of another kind
            let desktop: IVirtualDesktop = unsafe { desktops.GetAt(index) }?;
            let mut id = GUID::zeroed();
            // SAFETY: the desktop is a live COM object, and `id` outlives the call
            unsafe { desktop.id(&mut id) }.ok()?;
            if id == wanted {
                return Ok(desktop);
            }
        }
        Err(E_INVALIDARG.into())
    }
}

/// Returns the build of Windows that is running, as its number and update revision
fn windows_build() -> Option<(u32, u32)> {
    let build = registry::read_machine_text(VERSION_KEY, w!("CurrentBuildNumber"))?;
    let revision = registry::read_machine_number(VERSION_KEY, w!("UBR"))?;
    Some((build.parse().ok()?, revision))
}

/// Returns whether a build of Windows is recent enough to have the layouts used here
fn is_known_build(build: (u32, u32)) -> bool {
    build >= OLDEST_KNOWN_BUILD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_older_than_the_last_layout_change_are_refused() {
        assert!(!is_known_build((22631, 9999)));
        assert!(!is_known_build((26100, 2604)));
        assert!(is_known_build((26100, 2605)));
        assert!(is_known_build((26300, 1)));
    }
}

//! The switcher window, opened and driven by the keyboard hook

pub mod closing;
pub mod menu;
pub mod navigation;
pub mod overlay;
pub mod peek;
pub mod thumbnails;

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, InvalidateRect, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint, ScreenToClient, UpdateWindow, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_MOUSE, ReleaseCapture, SendInput, SetCapture, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IsIconic,
    IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, RegisterClassW, SW_HIDE, SW_RESTORE,
    SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, WA_INACTIVE,
    WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SYSCHAR,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, Result, w};

use crate::desktop::attention;
use crate::desktop::desktop_moves;
use crate::desktop::recency;
use crate::desktop::window_list::{self, App};
use crate::drawing::canvas::Canvas;
use crate::drawing::painter;
use crate::drawing::theme::Theme;
use crate::layout::arrange::{self, Arrangement, PRESSED_SCALE, Tile};
use crate::layout::shelves::{self, Rect};
use menu::{Action, Menu};
use overlay::Overlay;
use peek::Peek;
use thumbnails::Thumbnail;

const COMMAND_MESSAGE: u32 = WM_APP + 1;
const COMMANDS: [Command; 6] = [
    Command::Forward,
    Command::Backward,
    Command::Commit,
    Command::Cancel,
    Command::NextInApp,
    Command::PreviousInApp,
];
const OPEN_TIMER: usize = 1;
const PULSE_TIMER: usize = 2;
const PULSE_FRAME_MS: u32 = 33;
const REFLOW_TIMER: usize = 3;
const PEEK_TIMER: usize = 4;
// How long the selection stays on a window before the window is shown full size
const PEEK_DELAY_MS: u32 = 600;
const REFLOW_CHECK_MS: u32 = 50;
// How long the switcher watches a window it asked to close, which may ask to save first
const LONGEST_CLOSE: Duration = Duration::from_secs(5);
// How long Alt+Tab waits before showing the switcher, so that a quick tap switches without it
const OPEN_DELAY_MS: u32 = 150;
// How solid a minimized window's thumbnail is, out of 255
const MINIMIZED_OPACITY: u8 = 110;
// How solid a window's thumbnail is while a copy of it is being dragged, out of 255
const DRAGGED_OPACITY: u8 = 80;
// How far the pointer moves with the button held before a press becomes a drag
const DRAG_DISTANCE: f32 = 6.0;
// How much of its thumbnail's size the copy of a dragged window is
const DRAGGED_SCALE: f32 = 0.6;
const DEFAULT_DPI: f32 = 96.0;
const MAX_WIDTH_SHARE: f32 = 0.92;
const MAX_HEIGHT_SHARE: f32 = 0.88;
// Set in a mouse message's wParam while the left button is held
const LEFT_BUTTON_HELD: usize = 0x0001;

/// What the keyboard hook can ask of the switcher
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Open the switcher, or step to the next window if it is open
    Forward,
    /// Open the switcher, or step to the previous window if it is open
    Backward,
    /// Switch to the selected window
    Commit,
    /// Close the switcher without switching
    Cancel,
    /// Bring the next window of the app in front to the front
    NextInApp,
    /// Bring the previous window of the app in front to the front
    PreviousInApp,
}

// The switcher window's handle, for other threads to post to
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// A press of the left button that has not been released yet
#[derive(Clone, Copy)]
struct Press {
    at: (i32, i32),
    // Cleared once a drag from this press has been tried and there was nowhere to drag to
    may_drag: bool,
}

#[derive(Default)]
struct State {
    // One for each tile, missing where Windows could not show the window
    thumbnails: Vec<Option<Thumbnail>>,
    canvas: Option<Canvas>,
    // Draws on top of the thumbnails, which cover anything the switcher window draws
    overlay: Option<Overlay>,
    arrangement: Option<Arrangement>,
    // The direction of an Alt+Tab that has not shown the switcher yet
    waiting: Option<bool>,
    // When the switcher was shown, while a wants-attention outline is blinking
    pulsing_since: Option<Instant>,
    // Shows the selected window full size behind the switcher
    peek: Option<Peek>,
    // Whether a window is being shown full size, so that the next one selected is shown at once
    peeking: bool,
    // Whether the window to show full size is the one under the pointer, not the selected one:
    // whichever of the pointer and the keyboard was used last decides
    peek_follows_pointer: bool,
    // Where the pointer was when the switcher opened, until it moves, so that a pointer that
    // just happens to be over the switcher is not taken for pointing
    resting_pointer: Option<(i32, i32)>,
    // The usable area and DPI of the monitor the switcher is shown on
    monitor: Option<(RECT, f32)>,
    // Windows asked to close that are still open, and when to stop watching them
    closing: Vec<HWND>,
    closing_until: Option<Instant>,
    // The windows Alt+` is stepping through, and which of them is in front
    app_windows: Option<(Vec<HWND>, usize)>,
    // Forgotten when the layout changes, so that a release acts only on what was pressed
    press: Option<Press>,
    // A second preview of the window being dragged, which follows the pointer
    dragged: Option<Thumbnail>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Releases everything the switcher holds, including its drawing surfaces
pub fn release_everything() {
    // Windows faults the app if Direct2D is released while the process is shutting down, which
    // is when a thread's own storage is dropped
    drop(STATE.take());
}

/// Creates the hidden switcher window
pub fn create() -> Result<()> {
    // SAFETY: `class` and the strings outlive their calls
    let window = unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class_name = w!("MosaicSwitcher");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // DWM shows the backdrop wherever the extended frame is painted black
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("Mosaic Switcher"),
            // The backdrop needs a system frame, which WM_NCCALCSIZE then hides
            WS_POPUP | WS_CAPTION | WS_THICKFRAME,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    apply_backdrop(window)?;
    WINDOW.store(window.0 as isize, Ordering::Relaxed);
    // Without the overlay or the peek the switcher still works, so a failure is ignored
    STATE.with_borrow_mut(|state| {
        state.overlay = Overlay::create(window).ok();
        state.peek = Peek::create().ok();
    });
    attention::start(window);
    Ok(())
}

/// Asks the switcher to do something, from any thread
pub fn send(command: Command) {
    let window = HWND(WINDOW.load(Ordering::Relaxed) as *mut c_void);
    let command = WPARAM(command as usize);
    // SAFETY: this call takes no pointers, and posting to a missing window simply fails
    let _ = unsafe { PostMessageW(Some(window), COMMAND_MESSAGE, command, LPARAM(0)) };
}

/// Does what the keyboard hook asked
fn obey(window: HWND, command: Command) {
    // SAFETY: this call takes only a window handle
    let open = unsafe { IsWindowVisible(window) }.as_bool();
    let backward = command == Command::Backward;
    let waiting = stop_waiting(window);
    let stepping = matches!(command, Command::Forward | Command::Backward);
    if stepping && is_dragging() {
        return;
    }
    match (command, waiting) {
        (Command::Forward | Command::Backward, None) if !open => wait_to_show(window, backward),
        (Command::Forward | Command::Backward, _) => {
            if let Some(first) = waiting {
                show(window, first);
            }
            move_selection(window, VK_TAB, backward);
        }
        (Command::NextInApp | Command::PreviousInApp, _) if !open => {
            return switch_within_app(command == Command::PreviousInApp);
        }
        // Letting go of Alt in the middle of a drag gives the drag up
        (Command::Commit, _) if open && cancel_drag(window) => hide(window),
        (Command::Commit, _) if open => switch_to_selected(window),
        (Command::Commit, Some(first)) => quick_switch(first),
        (Command::Cancel, _) if open => hide(window),
        _ => {}
    }
    // Alt has been released, so the next Alt+` starts from the window then in front
    if matches!(command, Command::Commit | Command::Cancel) {
        STATE.with_borrow_mut(|state| state.app_windows = None);
    }
}

/// Brings the next or previous window of the app in front to the front, stepping through the
/// app's windows in the order they were last used when the stepping began
fn switch_within_app(backward: bool) {
    let target = STATE.with_borrow_mut(|state| {
        let (windows, front) = state.app_windows.get_or_insert_with(|| {
            recency::note_foreground();
            (window_list::front_app_windows(), 0)
        });
        *front = navigation::step(windows.len(), *front, backward)?;
        windows.get(*front).copied()
    });
    if let Some(target) = target {
        activate(target);
    }
}

/// Holds back showing the switcher for a moment, in case Alt is released first
fn wait_to_show(window: HWND, backward: bool) {
    STATE.with_borrow_mut(|state| state.waiting = Some(backward));
    // SAFETY: this call takes no pointers, and `window` is live
    unsafe { SetTimer(Some(window), OPEN_TIMER, OPEN_DELAY_MS, None) };
}

/// Stops holding back the switcher, returning the direction of the Alt+Tab it was held for
fn stop_waiting(window: HWND) -> Option<bool> {
    // SAFETY: this call takes only a window handle, and fails harmlessly with no timer running
    let _ = unsafe { KillTimer(Some(window), OPEN_TIMER) };
    STATE.with_borrow_mut(|state| state.waiting.take())
}

/// Switches straight to the window the switcher would have opened on
fn quick_switch(backward: bool) {
    recency::note_foreground();
    if let Some(target) = window_list::quick_switch_window(backward) {
        activate(target);
    }
}

/// Gives the window rounded corners and the blurred Windows backdrop
fn apply_backdrop(window: HWND) -> Result<()> {
    let whole_window = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: `whole_window` outlives the call, and `window` is live
    unsafe { DwmExtendFrameIntoClientArea(window, &whole_window)? };

    let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
    let corners: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    set_window_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop)?;
    set_window_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corners)
}

/// Sets one DWM attribute on the window
fn set_window_attribute<T>(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) -> Result<()> {
    // SAFETY: `value` outlives the call, and the size matches its type
    unsafe {
        DwmSetWindowAttribute(
            window,
            attribute,
            value as *const T as *const c_void,
            size_of::<T>() as u32,
        )
    }
}

/// Shows the window centered on the monitor the mouse pointer is on, with the window a quick
/// switch would go to selected
fn show(window: HWND, backward: bool) {
    let Some(monitor) = pointer_monitor() else {
        return;
    };
    recency::note_foreground();
    let (apps, quick_switch) = window_list::windows_by_app(backward).unwrap_or_default();
    STATE.with_borrow_mut(|state| state.monitor = Some(monitor));
    lay_out(window, monitor, &apps, |arrangement| {
        if let Some(window) = quick_switch {
            arrangement.select_window(window);
        }
    });
    STATE.with_borrow_mut(|state| {
        state.peek_follows_pointer = false;
        state.resting_pointer = pointer_in_window(window);
    });
    bring_to_front(window);
}

/// Lays the open windows out again after some have closed, keeping the selection on its window,
/// or on the one that took its place if it closed
fn reflow(window: HWND) {
    let shown = STATE.with_borrow(|state| {
        let arrangement = state.arrangement.as_ref()?;
        let selected = arrangement.selected_tile()?.window;
        Some((state.monitor?, selected, arrangement.selected))
    });
    let Some((monitor, selected, index)) = shown else {
        return;
    };
    let (apps, _) = window_list::windows_by_app(false).unwrap_or_default();
    if apps.is_empty() {
        return hide(window);
    }
    lay_out(window, monitor, &apps, |arrangement| {
        arrangement.select(index.min(arrangement.tiles.len().saturating_sub(1)));
        arrangement.select_window(selected);
    });
    // The pointer has not moved, but another tile may now be under it
    set_pointed(window, pointer_in_window(window), false);
}

/// Lays the switcher out again after the displays changed, since the monitor it was laid out
/// for may have changed or gone. A game leaving full screen as the switcher opens does this
fn refit(window: HWND) {
    // SAFETY: this call takes only a window handle
    if !unsafe { IsWindowVisible(window) }.as_bool() {
        return;
    }
    let Some(monitor) = pointer_monitor() else {
        return hide(window);
    };
    STATE.with_borrow_mut(|state| state.monitor = Some(monitor));
    reflow(window);
}

/// Arranges the apps' windows for a monitor, given as its usable area and DPI, then sizes the
/// switcher to fit and shows it with their thumbnails
fn lay_out(
    window: HWND,
    (work_area, dpi): (RECT, f32),
    apps: &[App],
    select: impl FnOnce(&mut Arrangement),
) {
    let theme = Theme::apps();
    let dark_mode = BOOL::from(theme == Theme::Dark);
    let _ = set_window_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode);

    let scale = dpi / DEFAULT_DPI;
    let (max_width, max_height) = available_space(work_area, scale);
    let desktops = desktop_moves::destinations();
    let mut arrangement = arrange::arrange(apps, &desktops, max_width, max_height, theme, dpi);
    select(&mut arrangement);
    let area = centered_rect(
        work_area,
        (arrangement.width * scale).ceil() as i32,
        (arrangement.height * scale).ceil() as i32,
    );
    let thumbnails = show_thumbnails(window, &arrangement.tiles, scale);
    let pulses = arrangement
        .tiles
        .iter()
        .any(|tile| tile.state.wants_attention);
    // SAFETY: these calls take no pointers, and `window` is live
    unsafe {
        if pulses {
            SetTimer(Some(window), PULSE_TIMER, PULSE_FRAME_MS, None);
        } else {
            let _ = KillTimer(Some(window), PULSE_TIMER);
        }
    }
    let was_dragging = STATE.with_borrow_mut(|state| {
        // A blink already under way carries on in step
        state.pulsing_since = pulses.then(|| state.pulsing_since.unwrap_or_else(Instant::now));
        state.thumbnails = thumbnails;
        state.arrangement = Some(arrangement);
        state.press = None;
        state.dragged.take().is_some()
    });
    if was_dragging {
        // SAFETY: this call takes no arguments
        let _ = unsafe { ReleaseCapture() };
    }
    // SAFETY: `window` is live, and these calls take no pointers
    unsafe {
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            SWP_SHOWWINDOW,
        );
        // The window keeps its last drawing when its size is unchanged
        let _ = InvalidateRect(Some(window), None, true);
        // Drawn now, not when Windows next gets around to it, which is several milliseconds on
        let _ = UpdateWindow(window);
    }
    STATE.with_borrow_mut(|state| {
        if let (Some(overlay), Some(arrangement)) = (&mut state.overlay, &state.arrangement) {
            overlay.show(area, |canvas| painter::paint_overlay(canvas, arrangement));
        }
    });
    follow_selection(window);
}

/// Shows the window now selected or pointed at full size if another was being shown, and
/// otherwise starts the wait before showing it
fn follow_selection(window: HWND) {
    if STATE.with_borrow(|state| state.peeking) {
        show_peek(window);
    } else {
        // SAFETY: this call takes no pointers, and `window` is live
        unsafe { SetTimer(Some(window), PEEK_TIMER, PEEK_DELAY_MS, None) };
    }
}

/// Starts showing a window full size, now that the selection or the pointer has stayed on it
fn start_peeking(window: HWND) {
    // SAFETY: this call takes only a window handle, and fails harmlessly with no timer running
    let _ = unsafe { KillTimer(Some(window), PEEK_TIMER) };
    STATE.with_borrow_mut(|state| state.peeking = true);
    show_peek(window);
}

/// Shows the window under the pointer full size behind the switcher if the pointer was used
/// last and is over one, and the selected window otherwise
fn show_peek(window: HWND) {
    let taken = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_ref()?;
        let pointed = arrangement.hovered.filter(|_| state.peek_follows_pointer);
        let tile = pointed.unwrap_or(arrangement.selected);
        let target = arrangement.tiles.get(tile)?.window;
        Some((state.peek.take()?, target))
    });
    let Some((mut peek, target)) = taken else {
        return;
    };
    // Asking Windows which desktop a window is on lets other messages in, and handling those
    // needs the state, so the peek is taken out of it while it works
    peek.show(target, window);
    STATE.with_borrow_mut(|state| {
        // The switcher may have closed in the meantime
        if !state.peeking {
            peek.hide();
        }
        state.peek = Some(peek);
    });
}

/// Asks a window to close, then watches for it to go
fn close_window(window: HWND, target: HWND) {
    STATE.with_borrow_mut(|state| {
        state.closing.push(target);
        state.closing_until = Some(Instant::now() + LONGEST_CLOSE);
    });
    closing::close(target);
    // SAFETY: this call takes no pointers, and `window` is live
    unsafe { SetTimer(Some(window), REFLOW_TIMER, REFLOW_CHECK_MS, None) };
}

/// Returns the pointer's position in the switcher's own pixels
fn pointer_in_window(window: HWND) -> Option<(i32, i32)> {
    let mut pointer = POINT::default();
    // SAFETY: `pointer` outlives the calls, and `window` is live
    unsafe {
        GetCursorPos(&mut pointer).ok()?;
        ScreenToClient(window, &mut pointer).ok().ok()?;
    }
    Some((pointer.x, pointer.y))
}

/// Returns the tile whose close button is at a position given in the monitor's pixels
fn close_button_under(arrangement: &Arrangement, position: (i32, i32)) -> Option<usize> {
    let tile = tile_under(arrangement, position)?;
    let button = painter::close_button_area(arrangement.tiles.get(tile)?)?;
    let scale = arrangement.dpi / DEFAULT_DPI;
    let (x, y) = (position.0 as f32 / scale, position.1 as f32 / scale);
    button.contains_point(x, y).then_some(tile)
}

/// Lays the windows out again once any that were asked to close have gone
fn watch_closing(window: HWND) {
    let (any_closed, done) = STATE.with_borrow_mut(|state| {
        let watched = state.closing.len();
        state.closing.retain(|&window| !closing::has_closed(window));
        let overdue = state.closing_until.is_none_or(|end| Instant::now() > end);
        let done = state.closing.is_empty() || overdue;
        (state.closing.len() < watched, done)
    });
    if done {
        stop_watching_closing(window);
    }
    if any_closed {
        reflow(window);
    }
}

/// Forgets the windows that were asked to close
fn stop_watching_closing(window: HWND) {
    // SAFETY: this call takes only a window handle, and fails harmlessly with no timer running
    let _ = unsafe { KillTimer(Some(window), REFLOW_TIMER) };
    STATE.with_borrow_mut(|state| {
        state.closing.clear();
        state.closing_until = None;
    });
}

/// Redraws the switcher with the wants-attention outline at its strength for this moment
fn pulse(window: HWND) {
    STATE.with_borrow_mut(|state| {
        if let (Some(since), Some(arrangement)) = (state.pulsing_since, &mut state.arrangement) {
            arrangement.attention_strength = attention::pulse_strength(since.elapsed());
        }
    });
    // SAFETY: this call takes only a window handle
    let _ = unsafe { InvalidateRect(Some(window), None, false) };
}

/// Gives a window the keyboard focus
fn bring_to_front(window: HWND) {
    // Windows lets an app take the focus only if the last input came from it, and the keys that
    // drive the switcher never reach it, so an input that does nothing is sent first
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    // SAFETY: the input outlives the call, the size matches it, and a stale handle simply fails
    unsafe {
        SendInput(&[nothing], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(window);
    }
}

/// Returns the largest size the switcher may take on a monitor, in device-independent pixels
fn available_space(work_area: RECT, scale: f32) -> (f32, f32) {
    let width = (work_area.right - work_area.left) as f32 / scale;
    let height = (work_area.bottom - work_area.top) as f32 / scale;
    (width * MAX_WIDTH_SHARE, height * MAX_HEIGHT_SHARE)
}

/// Shows a live thumbnail of each window in its tile
fn show_thumbnails(window: HWND, tiles: &[Tile], scale: f32) -> Vec<Option<Thumbnail>> {
    tiles
        .iter()
        .map(|tile| {
            let area = to_pixels(shelves::thumbnail_area(tile.area), scale);
            Thumbnail::show(window, tile.window, area, thumbnail_opacity(tile)).ok()
        })
        .collect()
}

/// Returns how solid a tile's thumbnail is, out of 255
fn thumbnail_opacity(tile: &Tile) -> u8 {
    if tile.state.minimized {
        MINIMIZED_OPACITY
    } else {
        u8::MAX
    }
}

/// Acts on a key pressed while the switcher is open
fn handle_key(window: HWND, key: VIRTUAL_KEY) {
    // SAFETY: this call takes no pointers
    let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
    match key {
        VK_ESCAPE => hide(window),
        _ if is_dragging() => {}
        VK_RETURN => switch_to_selected(window),
        VK_UP | VK_DOWN if shift => move_selected_to_desktop(window, key == VK_DOWN),
        _ => move_selection(window, key, shift),
    }
}

/// Moves the selected window to the desktop listed below its own, or above it
fn move_selected_to_desktop(window: HWND, below: bool) {
    let selected = STATE.with_borrow(|state| {
        let arrangement = state.arrangement.as_ref()?;
        Some(arrangement.selected_tile()?.window)
    });
    if selected.is_some_and(|selected| desktop_moves::move_to_neighbor(selected, below)) {
        reflow(window);
    }
}

/// Moves the selection if the key is one that moves it
fn move_selection(window: HWND, key: VIRTUAL_KEY, shift: bool) {
    let moved = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let target = navigation::target(&arrangement.tiles, arrangement.selected, key, shift)?;
        arrangement.select(target);
        Some(())
    });
    if moved.is_some() {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { InvalidateRect(Some(window), None, true) };
        STATE.with_borrow_mut(|state| state.peek_follows_pointer = false);
        follow_selection(window);
    }
}

/// Highlights the tile under the pointer, differently while the button is held
fn point(window: HWND, position: (i32, i32), pressed: bool) {
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    // Windows sends WM_MOUSELEAVE only once for each request
    // SAFETY: `tracking` outlives the call
    let _ = unsafe { TrackMouseEvent(&mut tracking) };
    set_pointed(window, Some(position), pressed);
}

/// Records the tile under a position in the monitor's pixels, or none when the pointer has
/// left, then shrinks the pressed tile's thumbnail and redraws if the highlight changed
fn set_pointed(window: HWND, position: Option<(i32, i32)>, pressed: bool) {
    let (changed, pointed_elsewhere) = STATE.with_borrow_mut(|state| {
        let Some(arrangement) = state.arrangement.as_mut() else {
            return (false, false);
        };
        if position != state.resting_pointer {
            state.resting_pointer = None;
        }
        let tile = position.and_then(|position| tile_under(arrangement, position));
        let pointed_elsewhere = tile != arrangement.hovered && state.resting_pointer.is_none();
        if pointed_elsewhere {
            state.peek_follows_pointer = true;
        }
        let on_close = position.is_some_and(|at| close_button_under(arrangement, at).is_some());
        let released = arrangement.pressed_tile();
        // A press on the close button is not a press on the tile
        let moved = arrangement.point_at(tile, pressed && !on_close);
        let strip = position.and_then(|position| strip_under(arrangement, position));
        let moved = arrangement.point_at_strip(strip) || moved;
        let changed = arrangement.point_at_close(on_close) || moved;
        let held = arrangement.pressed_tile();
        if released != held {
            for (tile, factor) in [(released, 1.0), (held, PRESSED_SCALE)] {
                let thumbnail = tile.and_then(|tile| state.thumbnails.get(tile)?.as_ref());
                if let Some(thumbnail) = thumbnail {
                    thumbnail.scale(factor);
                }
            }
        }
        if changed
            && let (Some(overlay), Some(arrangement)) = (&mut state.overlay, &state.arrangement)
        {
            overlay.redraw(|canvas| painter::paint_overlay(canvas, arrangement));
        }
        (changed, pointed_elsewhere)
    });
    if changed {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { InvalidateRect(Some(window), None, true) };
    }
    if pointed_elsewhere {
        follow_selection(window);
    }
}

/// Notes a press of the left button, then highlights what is under it
fn press(window: HWND, position: (i32, i32)) {
    STATE.with_borrow_mut(|state| {
        state.press = Some(Press {
            at: position,
            may_drag: true,
        });
    });
    if !point_at_menu(window, position) {
        point(window, position, true);
    }
}

/// Follows the pointer with whichever is under way: a drag, one this movement starts, the
/// menu's highlight or the highlight of the tile under the pointer
fn pointer_moved(window: HWND, position: (i32, i32), pressed: bool) {
    if drag_to(window, position) || point_at_menu(window, position) {
        return;
    }
    let grabbed = pressed.then(|| grabbed_tile(position)).flatten();
    if !grabbed.is_some_and(|tile| start_drag(window, tile, position)) {
        point(window, position, pressed);
    }
}

/// Acts on the left button being released: drops a dragged window, picks from the menu, or
/// clicks what is under the pointer
fn release(window: HWND, position: (i32, i32)) {
    let pressed = STATE.with_borrow_mut(|state| state.press.take()).is_some();
    if !finish_drag(window) && pressed && !click_menu(window, position) {
        click(window, position);
    }
}

/// Returns the tile the button went down on, once the pointer has moved far enough from there
/// for the press to count as a drag
fn grabbed_tile(position: (i32, i32)) -> Option<usize> {
    STATE.with_borrow(|state| {
        let press = state.press.filter(|press| press.may_drag)?;
        let arrangement = state.arrangement.as_ref()?;
        let reach = DRAG_DISTANCE * arrangement.dpi / DEFAULT_DPI;
        let (across, down) = (position.0 - press.at.0, position.1 - press.at.1);
        let far_enough = (across.pow(2) + down.pow(2)) as f32 > reach.powi(2);
        let on_close = close_button_under(arrangement, press.at).is_some();
        (far_enough && !on_close)
            .then(|| tile_under(arrangement, press.at))
            .flatten()
    })
}

/// Returns whether a window is being dragged
fn is_dragging() -> bool {
    STATE.with_borrow(|state| {
        let arrangement = state.arrangement.as_ref();
        arrangement.is_some_and(|arrangement| arrangement.drag.is_some())
    })
}

/// Starts dragging a tile's window with a small copy of its thumbnail under the pointer, and
/// returns whether there is another desktop to drag it to
fn start_drag(window: HWND, tile: usize, position: (i32, i32)) -> bool {
    // Asking Windows for the desktops lets other messages in, so the state is not held here
    let destinations = desktop_moves::destinations();
    let started = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        arrangement.start_drag(tile, destinations);
        let anywhere_to_go = arrangement
            .drag
            .as_ref()
            .is_some_and(|drag| !drag.zones.is_empty());
        if !anywhere_to_go {
            arrangement.drag = None;
            if let Some(press) = &mut state.press {
                press.may_drag = false;
            }
            return None;
        }
        arrangement.select(tile);
        arrangement.point_at(None, false);
        arrangement.point_at_close(false);
        let source = arrangement.tiles.get(tile)?;
        if let Some(thumbnail) = state.thumbnails.get(tile).and_then(Option::as_ref) {
            thumbnail.scale(1.0);
            thumbnail.fade(DRAGGED_OPACITY);
        }
        let scale = arrangement.dpi / DEFAULT_DPI;
        let size = shelves::thumbnail_area(source.area).scaled(DRAGGED_SCALE);
        let copy = Thumbnail::show(window, source.window, to_pixels(size, scale), u8::MAX);
        state.dragged = copy.ok();
        if let Some(peek) = &mut state.peek {
            peek.hide();
        }
        state.peeking = false;
        Some(())
    });
    if started.is_some() {
        // SAFETY: these calls take only a window handle, and the timer may not be running
        unsafe {
            SetCapture(window);
            let _ = KillTimer(Some(window), PEEK_TIMER);
        }
        redraw(window);
        drag_to(window, position);
    }
    started.is_some()
}

/// Moves the dragged window's copy to the pointer and highlights the desktop under it,
/// returning whether a window is being dragged
fn drag_to(window: HWND, position: (i32, i32)) -> bool {
    let target_changed = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        arrangement.drag.as_ref()?;
        if let Some(copy) = &mut state.dragged {
            copy.center_on(position.0, position.1);
        }
        let scale = arrangement.dpi / DEFAULT_DPI;
        Some(arrangement.drag_to(position.0 as f32 / scale, position.1 as f32 / scale))
    });
    if target_changed == Some(true) {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { InvalidateRect(Some(window), None, true) };
    }
    target_changed.is_some()
}

/// Ends a drag by moving the window to the desktop it was dropped on, if it was dropped on
/// one, returning whether a window was being dragged
fn finish_drag(window: HWND) -> bool {
    let target = STATE.with_borrow(|state| state.arrangement.as_ref()?.drop_target());
    if !cancel_drag(window) {
        return false;
    }
    if let Some((moved, desktop)) = target
        && desktop_moves::move_to(moved, desktop)
    {
        reflow(window);
    }
    true
}

/// Gives up a drag, returning whether a window was being dragged
fn cancel_drag(window: HWND) -> bool {
    let dragging = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let drag = arrangement.drag.take()?;
        state.dragged = None;
        let tile = arrangement.tiles.get(drag.tile)?;
        if let Some(thumbnail) = state.thumbnails.get(drag.tile).and_then(Option::as_ref) {
            thumbnail.fade(thumbnail_opacity(tile));
        }
        Some(())
    });
    if dragging.is_some() {
        // SAFETY: this call takes no arguments
        let _ = unsafe { ReleaseCapture() };
        redraw(window);
        set_pointed(window, pointer_in_window(window), false);
    }
    dragging.is_some()
}

/// Opens the menu for the window whose tile is at a position, closing any menu already open
fn open_menu(window: HWND, position: (i32, i32)) {
    if is_dragging() {
        return;
    }
    let tile = STATE.with_borrow(|state| tile_under(state.arrangement.as_ref()?, position));
    let Some(tile) = tile else {
        close_menu(window);
        return;
    };
    // Asking Windows for the desktops lets other messages in, so the state is not held here
    let destinations = desktop_moves::destinations();
    let can_move = !destinations.is_empty();
    let opened = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let scale = arrangement.dpi / DEFAULT_DPI;
        let corner = (position.0 as f32 / scale, position.1 as f32 / scale);
        let space = (arrangement.width, arrangement.height);
        let can_close = !arrangement.tiles.get(tile)?.state.administrator;
        let offered = arrangement.destinations_for(tile, destinations);
        arrangement.menu = Menu::new(tile, corner, space, offered, can_move, can_close);
        arrangement.menu.as_ref()?;
        arrangement.select(tile);
        arrangement.point_at(None, false);
        arrangement.point_at_close(false);
        state.peek_follows_pointer = false;
        Some(())
    });
    redraw(window);
    if opened.is_some() {
        follow_selection(window);
    }
}

/// Highlights the menu item under the pointer, returning whether a menu is open
fn point_at_menu(window: HWND, position: (i32, i32)) -> bool {
    let changed = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let scale = arrangement.dpi / DEFAULT_DPI;
        let menu = arrangement.menu.as_mut()?;
        Some(menu.point_at(position.0 as f32 / scale, position.1 as f32 / scale))
    });
    if changed == Some(true) {
        redraw(window);
    }
    changed.is_some()
}

/// Closes the menu and does what the item at a position says, returning whether a menu was
/// open
fn click_menu(window: HWND, position: (i32, i32)) -> bool {
    let chosen = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        let scale = arrangement.dpi / DEFAULT_DPI;
        let menu = arrangement.menu.take()?;
        let target = arrangement.tiles.get(menu.tile)?.window;
        let action = menu.action_at(position.0 as f32 / scale, position.1 as f32 / scale);
        Some((action, target))
    });
    let Some((action, target)) = chosen else {
        return false;
    };
    redraw(window);
    match action {
        Some(Action::MoveTo(desktop)) => {
            if desktop_moves::move_to(target, desktop) {
                reflow(window);
            }
        }
        Some(Action::MoveToNew) => {
            if desktop_moves::move_to_new(target) {
                reflow(window);
            }
        }
        Some(Action::Close) => close_window(window, target),
        None => {}
    }
    true
}

/// Closes the menu, if one is open
fn close_menu(window: HWND) {
    let closed = STATE.with_borrow_mut(|state| state.arrangement.as_mut()?.menu.take());
    if closed.is_some() {
        redraw(window);
    }
}

/// Draws the switcher again, along with what sits on top of its thumbnails
fn redraw(window: HWND) {
    STATE.with_borrow_mut(|state| {
        if let (Some(overlay), Some(arrangement)) = (&mut state.overlay, &state.arrangement) {
            overlay.redraw(|canvas| painter::paint_overlay(canvas, arrangement));
        }
    });
    // SAFETY: this call takes only a window handle
    let _ = unsafe { InvalidateRect(Some(window), None, true) };
}

/// Closes the window whose close button the button was released on, or else switches to the
/// window whose tile or the desktop whose strip it was released on
fn click(window: HWND, position: (i32, i32)) {
    let strip = STATE.with_borrow(|state| {
        let arrangement = state.arrangement.as_ref()?;
        let strip = arrangement
            .strips
            .get(strip_under(arrangement, position)?)?;
        Some(strip.desktop)
    });
    if let Some(desktop) = strip {
        hide(window);
        // Asking Windows to switch lets other messages in, so the state is not held here
        desktop_moves::switch_to(desktop);
        return;
    }
    let hit = STATE.with_borrow_mut(|state| {
        let arrangement = state.arrangement.as_mut()?;
        if let Some(tile) = close_button_under(arrangement, position) {
            return Some(Some(arrangement.tiles.get(tile)?.window));
        }
        arrangement.select(tile_under(arrangement, position)?);
        Some(None)
    });
    match hit {
        Some(Some(target)) => close_window(window, target),
        Some(None) => switch_to_selected(window),
        None => set_pointed(window, Some(position), false),
    }
}

/// Returns the tile at a position given in the monitor's pixels
fn tile_under(arrangement: &Arrangement, (x, y): (i32, i32)) -> Option<usize> {
    let scale = arrangement.dpi / DEFAULT_DPI;
    arrangement.tile_at(x as f32 / scale, y as f32 / scale)
}

/// Returns the strip at a position given in the monitor's pixels
fn strip_under(arrangement: &Arrangement, (x, y): (i32, i32)) -> Option<usize> {
    let scale = arrangement.dpi / DEFAULT_DPI;
    arrangement.strip_at(x as f32 / scale, y as f32 / scale)
}

/// Reads the pointer position packed into a mouse message's lParam
fn pointer_position(lparam: LPARAM) -> (i32, i32) {
    // Signed because a drag that ends outside the window gives negative coordinates
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (x.into(), y.into())
}

/// Brings the selected window to the front, restoring it if minimized, and closes the switcher
fn switch_to_selected(window: HWND) {
    let selected =
        STATE.with_borrow(|state| Some(state.arrangement.as_ref()?.selected_tile()?.window));
    if let Some(target) = selected {
        activate(target);
    }
    hide(window);
}

/// Brings a window to the front, restoring it if minimized
fn activate(target: HWND) {
    // SAFETY: these calls take only a window handle, and stale handles simply fail
    unsafe {
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
    }
    bring_to_front(target);
}

/// Converts a rectangle from device-independent pixels to the monitor's pixels
fn to_pixels(area: Rect, scale: f32) -> RECT {
    RECT {
        left: (area.x * scale).round() as i32,
        top: (area.y * scale).round() as i32,
        right: (area.right() * scale).round() as i32,
        bottom: (area.bottom() * scale).round() as i32,
    }
}

/// Draws the switcher's contents
fn paint(window: HWND) {
    STATE.with_borrow_mut(|state| {
        let Some(arrangement) = &state.arrangement else {
            return;
        };
        // Drawing fails once the graphics device is lost, as after sleep or a driver update, and
        // works again on a fresh canvas
        for _attempt in 0..2 {
            if state.canvas.is_none() {
                state.canvas = Canvas::new(window).ok();
            }
            let Some(canvas) = &state.canvas else {
                return;
            };
            if painter::paint(canvas, arrangement).is_ok() {
                return;
            }
            state.canvas = None;
        }
    });
    // SAFETY: this call takes only a window handle
    let _ = unsafe { ValidateRect(Some(window), None) };
}

/// Hides the window and its thumbnails
fn hide(window: HWND) {
    // SAFETY: this call takes only a window handle
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    // SAFETY: this call takes only a window handle, and fails harmlessly with no timer running
    let _ = unsafe { KillTimer(Some(window), PULSE_TIMER) };
    // SAFETY: this call takes only a window handle, and fails harmlessly with no timer running
    let _ = unsafe { KillTimer(Some(window), PEEK_TIMER) };
    stop_watching_closing(window);
    STATE.with_borrow_mut(|state| {
        if let Some(peek) = &mut state.peek {
            peek.hide();
        }
        state.peeking = false;
        if let Some(overlay) = &state.overlay {
            overlay.hide();
        }
        state.pulsing_since = None;
        state.thumbnails.clear();
        state.arrangement = None;
        state.press = None;
        state.dragged = None;
    });
    // SAFETY: this call takes no arguments, and does nothing unless a drag was under way
    let _ = unsafe { ReleaseCapture() };
}

/// Returns the usable area and DPI of the monitor the mouse pointer is on
fn pointer_monitor() -> Option<(RECT, f32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = DEFAULT_DPI as u32;
    let mut vertical_dpi = 0;
    let mut pointer = POINT::default();
    // SAFETY: `pointer`, `info` and the DPI values outlive the calls, and `cbSize` is set
    unsafe {
        // If the pointer can't be read it stays at the origin, which is on the primary monitor
        let _ = GetCursorPos(&mut pointer);
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical_dpi);
    }
    Some((info.rcWork, dpi as f32))
}

/// Centers a window of the given size in an area, shrinking it to the area if needed
fn centered_rect(area: RECT, width: i32, height: i32) -> RECT {
    let area_width = area.right - area.left;
    let area_height = area.bottom - area.top;
    let width = width.min(area_width);
    let height = height.min(area_height);
    let left = area.left + (area_width - width) / 2;
    let top = area.top + (area_height - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Handles messages for the switcher window
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCALCSIZE if wparam.0 != 0 => {}
        WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
        WM_PAINT => paint(window),
        COMMAND_MESSAGE => {
            if let Some(&command) = COMMANDS.get(wparam.0) {
                obey(window, command);
            }
        }
        WM_TIMER if wparam.0 == OPEN_TIMER => {
            if let Some(backward) = stop_waiting(window) {
                show(window, backward);
            }
        }
        WM_TIMER if wparam.0 == PULSE_TIMER => pulse(window),
        WM_TIMER if wparam.0 == REFLOW_TIMER => watch_closing(window),
        WM_TIMER if wparam.0 == PEEK_TIMER => start_peeking(window),
        // Keys arrive as system keys while Alt is held
        WM_KEYDOWN | WM_SYSKEYDOWN => handle_key(window, VIRTUAL_KEY(wparam.0 as u16)),
        // Left to Windows, these would open the window menu or beep
        WM_SYSKEYUP | WM_SYSCHAR => {}
        WM_LBUTTONDOWN => press(window, pointer_position(lparam)),
        WM_MOUSEMOVE => {
            let pressed = wparam.0 & LEFT_BUTTON_HELD != 0;
            pointer_moved(window, pointer_position(lparam), pressed);
        }
        WM_MOUSELEAVE => set_pointed(window, None, false),
        WM_LBUTTONUP => release(window, pointer_position(lparam)),
        WM_RBUTTONUP => open_menu(window, pointer_position(lparam)),
        // Another window taking the pointer ends a drag
        WM_CAPTURECHANGED => {
            cancel_drag(window);
        }
        // A switcher left open behind another window would be easy to lose
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => hide(window),
        WM_CLOSE => hide(window),
        WM_DISPLAYCHANGE => refit(window),
        _ if message == attention::report_message() => {
            attention::note(wparam.0 as u32, HWND(lparam.0 as *mut c_void));
        }
        // SAFETY: the arguments are passed through unchanged from Windows
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn centers_on_a_landscape_monitor() {
        let centered = centered_rect(rect(0, 0, 1920, 1040), 1152, 624);
        assert_eq!(centered, rect(384, 208, 1536, 832));
    }

    #[test]
    fn centers_on_a_monitor_left_of_and_above_the_primary() {
        let centered = centered_rect(rect(-2560, -300, 0, 1100), 1536, 840);
        assert_eq!(centered, rect(-2048, -20, -512, 820));
    }

    #[test]
    fn a_window_larger_than_the_monitor_shrinks_to_it() {
        let centered = centered_rect(rect(0, 0, 1440, 2520), 2000, 3000);
        assert_eq!(centered, rect(0, 0, 1440, 2520));
    }

    #[test]
    fn the_switcher_may_take_most_of_the_monitor() {
        let (width, height) = available_space(rect(0, 0, 3000, 1500), 1.5);
        assert_eq!((width, height), (1840.0, 880.0));
    }

    #[test]
    fn a_pointer_position_keeps_its_sign() {
        assert_eq!(pointer_position(LPARAM(0x0064_00C8)), (200, 100));
        assert_eq!(pointer_position(LPARAM(0xFFFE_FFFB)), (-5, -2));
    }

    #[test]
    fn pixels_scale_with_the_monitor() {
        let area = Rect::new(10.0, 20.0, 101.0, 50.0);
        assert_eq!(to_pixels(area, 1.5), rect(15, 30, 167, 105));
    }
}

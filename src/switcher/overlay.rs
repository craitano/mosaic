//! A see-through window that sits over the switcher, for drawing on top of the thumbnails

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_TOPMOST, RegisterClassW, SW_HIDE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Result, w};

use crate::drawing::canvas::Canvas;

pub struct Overlay {
    window: HWND,
    canvas: Option<Canvas>,
    // The part of the screen it was last shown over
    area: RECT,
}

impl Overlay {
    /// Creates the hidden overlay, which Windows keeps in front of `owner`
    pub fn create(owner: HWND) -> Result<Self> {
        // SAFETY: `class` and the strings outlive their calls, and `owner` is live
        let window = unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class_name = w!("MosaicOverlay");
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class_name,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread());
            }
            // The pointer and the keyboard focus pass through to the switcher underneath
            let pass_through = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | pass_through,
                class_name,
                w!("Mosaic Overlay"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                Some(instance),
                None,
            )?
        };
        Ok(Self {
            window,
            // Made now because the first canvas takes long enough to hold up the first open
            canvas: Canvas::for_bitmap().ok(),
            area: RECT::default(),
        })
    }

    /// Shows the overlay over an area of the screen, with whatever `paint` draws on it
    pub fn show(&mut self, area: RECT, paint: impl FnOnce(&Canvas) -> Result<()>) {
        self.area = area;
        if self.draw(area, paint).is_err() {
            // Dropping the canvas makes the next attempt start with a fresh one
            self.canvas = None;
            self.hide();
        }
    }

    /// Draws the overlay again where it was last shown
    pub fn redraw(&mut self, paint: impl FnOnce(&Canvas) -> Result<()>) {
        self.show(self.area, paint);
    }

    /// Hides the overlay
    pub fn hide(&self) {
        // SAFETY: this call takes only a window handle
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    /// Draws into a bitmap the size of the area and hands it to the window
    fn draw(&mut self, area: RECT, paint: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        let size = SIZE {
            cx: area.right - area.left,
            cy: area.bottom - area.top,
        };
        let pixels = Pixels::new(size)?;
        if self.canvas.is_none() {
            self.canvas = Some(Canvas::for_bitmap()?);
        }
        let Some(canvas) = &self.canvas else {
            return Ok(());
        };
        canvas.bind(pixels.context, size)?;
        paint(canvas)?;

        let position = POINT {
            x: area.left,
            y: area.top,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: u8::MAX,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: the structs outlive the calls, and the window and the bitmap are live
        unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                Some(&position),
                Some(&size),
                Some(pixels.context),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            let unmoved = SWP_NOMOVE | SWP_NOSIZE;
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                unmoved | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }
}

/// Leaves every message to Windows
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments are passed through unchanged from Windows
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// A see-through bitmap and the drawing context it is selected into
struct Pixels {
    context: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Pixels {
    /// Creates a bitmap of this size, in pixels
    fn new(size: SIZE) -> Result<Self> {
        let format = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                // A negative height puts the first row at the top
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `format` and `bits` outlive the calls, and the context is deleted if the
        // bitmap cannot be made
        unsafe {
            let context = CreateCompatibleDC(None);
            let bitmap =
                CreateDIBSection(Some(context), &format, DIB_RGB_COLORS, &mut bits, None, 0);
            let Ok(bitmap) = bitmap else {
                let _ = DeleteDC(context);
                return Err(windows::core::Error::from_thread());
            };
            let previous = SelectObject(context, bitmap.into());
            Ok(Self {
                context,
                bitmap,
                previous,
            })
        }
    }
}

impl Drop for Pixels {
    fn drop(&mut self) {
        // SAFETY: the context and bitmap were created in `new` and are released once
        unsafe {
            SelectObject(self.context, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.context);
        }
    }
}

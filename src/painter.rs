//! Draws the switcher's contents with Direct2D

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Factory,
    ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::Result;

use crate::palette::{Color, Palette};
use crate::shelves::Rect;

const GROUP_RADIUS: f32 = 8.0;
const THUMBNAIL_RADIUS: f32 = 4.0;
const MAX_COLOR_PART: f32 = 255.0;
const TRANSPARENT: Color = Color(0x00000000);

pub struct Scene {
    pub palette: Palette,
    pub dpi: f32,
    pub groups: Vec<Rect>,
    pub thumbnails: Vec<Rect>,
}

pub struct Painter {
    target: ID2D1HwndRenderTarget,
}

impl Painter {
    /// Creates a painter for `window` that leaves undrawn areas see-through for the backdrop
    pub fn new(window: HWND) -> Result<Self> {
        let properties = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let window_properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: window,
            ..Default::default()
        };
        // SAFETY: both property structs outlive the call, and `window` is live
        let target = unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            factory.CreateHwndRenderTarget(&properties, &window_properties)?
        };
        Ok(Self { target })
    }

    /// Draws the scene, failing if the graphics device was lost and a new painter is needed
    pub fn paint(&self, scene: &Scene) -> Result<()> {
        let palette = scene.palette;
        self.match_window_size()?;
        // SAFETY: the target is live, and the color outlives the call
        unsafe {
            self.target.SetDpi(scene.dpi, scene.dpi);
            self.target.BeginDraw();
            self.target.Clear(Some(&direct2d_color(TRANSPARENT)));
        }
        let filled = self
            .fill(&scene.groups, GROUP_RADIUS, palette.group_background)
            .and_then(|()| {
                self.fill(
                    &scene.thumbnails,
                    THUMBNAIL_RADIUS,
                    palette.thumbnail_backing,
                )
            });
        // SAFETY: the target is live and BeginDraw was called above
        let drawn = unsafe { self.target.EndDraw(None, None) };
        filled.and(drawn)
    }

    /// Resizes the drawing surface when the window's size has changed
    fn match_window_size(&self) -> Result<()> {
        let mut client = RECT::default();
        // SAFETY: `client` and `size` outlive their calls, and the target is live
        unsafe {
            GetClientRect(self.target.GetHwnd(), &mut client)?;
            let size = D2D_SIZE_U {
                width: client.right as u32,
                height: client.bottom as u32,
            };
            if self.target.GetPixelSize() != size {
                self.target.Resize(&size)?;
            }
        }
        Ok(())
    }

    /// Fills rounded rectangles with one color
    fn fill(&self, areas: &[Rect], radius: f32, color: Color) -> Result<()> {
        // SAFETY: the target is live, and the color and shapes outlive their calls
        unsafe {
            let brush = self
                .target
                .CreateSolidColorBrush(&direct2d_color(color), None)?;
            for area in areas {
                let shape = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: area.x,
                        top: area.y,
                        right: area.right(),
                        bottom: area.bottom(),
                    },
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.FillRoundedRectangle(&shape, &brush);
            }
        }
        Ok(())
    }
}

/// Converts a palette color to the fractions Direct2D draws with
fn direct2d_color(color: Color) -> D2D1_COLOR_F {
    let [red, green, blue, opacity] = color.parts().map(|part| f32::from(part) / MAX_COLOR_PART);
    D2D1_COLOR_F {
        r: red,
        g: green,
        b: blue,
        a: opacity,
    }
}

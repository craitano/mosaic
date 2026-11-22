//! Draws the switcher's contents with Direct2D

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Result, w};

use crate::app_info::AppIcon;
use crate::palette::{Color, Palette};
use crate::shelves::Rect;

const GROUP_RADIUS: f32 = 8.0;
const THUMBNAIL_RADIUS: f32 = 4.0;
const MAX_COLOR_PART: f32 = 255.0;
const TRANSPARENT: Color = Color(0x00000000);
const GROUP_NAME_SIZE: f32 = 12.0;
const SMALL_TEXT_SIZE: f32 = 11.0;
const GROUP_NUMBER_TEXT_SIZE: f32 = 10.0;
const RING_WIDTH: f32 = 1.0;

pub struct Scene {
    pub palette: Palette,
    pub dpi: f32,
    pub groups: Vec<Rect>,
    pub thumbnails: Vec<Rect>,
    pub labels: Vec<Label>,
    pub icons: Vec<Icon>,
}

pub struct Icon {
    pub image: AppIcon,
    pub area: Rect,
}

pub struct Label {
    pub text: String,
    pub area: Rect,
    pub style: TextStyle,
}

#[derive(Clone, Copy)]
pub enum TextStyle {
    GroupName,
    GroupNumber,
    Title,
}

pub struct Painter {
    target: ID2D1HwndRenderTarget,
    group_name_format: IDWriteTextFormat,
    small_format: IDWriteTextFormat,
    number_format: IDWriteTextFormat,
    images: IWICImagingFactory,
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
        // SAFETY: both property structs outlive the call, `window` is live, and COM is
        // initialized on this thread before the image factory is created
        let (target, text_factory, images) = unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateHwndRenderTarget(&properties, &window_properties)?;
            // Colored subpixel smoothing leaves fringes on a see-through window
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let text_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let images = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            (target, text_factory, images)
        };
        Ok(Self {
            target,
            group_name_format: text_format(
                &text_factory,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                GROUP_NAME_SIZE,
            )?,
            small_format: text_format(&text_factory, DWRITE_FONT_WEIGHT_NORMAL, SMALL_TEXT_SIZE)?,
            number_format: centered_text_format(&text_factory)?,
            images,
        })
    }

    /// Draws the scene, failing if the graphics device was lost and a new painter is needed
    pub fn paint(&self, scene: &Scene) -> Result<()> {
        self.match_window_size()?;
        // SAFETY: the target is live, and the color outlives the call
        unsafe {
            self.target.SetDpi(scene.dpi, scene.dpi);
            self.target.BeginDraw();
            self.target.Clear(Some(&direct2d_color(TRANSPARENT)));
        }
        let contents = self.draw_contents(scene);
        // SAFETY: the target is live and BeginDraw was called above
        let drawn = unsafe { self.target.EndDraw(None, None) };
        contents.and(drawn)
    }

    /// Draws the group backgrounds, thumbnail backings, text and icons of a scene
    fn draw_contents(&self, scene: &Scene) -> Result<()> {
        let palette = scene.palette;
        self.fill(&scene.groups, GROUP_RADIUS, palette.group_background)?;
        self.fill(
            &scene.thumbnails,
            THUMBNAIL_RADIUS,
            palette.thumbnail_backing,
        )?;
        self.write(&scene.labels, palette)?;
        self.draw_icons(&scene.icons)
    }

    /// Draws each app icon scaled to its area, skipping any that Windows cannot convert
    fn draw_icons(&self, icons: &[Icon]) -> Result<()> {
        for icon in icons {
            // SAFETY: the icon handle is live while the scene holds it, the pixel format is a
            // constant, and the area outlives the call
            unsafe {
                let Ok(image) = self.images.CreateBitmapFromHICON(icon.image.handle()) else {
                    continue;
                };
                let converter = self.images.CreateFormatConverter()?;
                converter.Initialize(
                    &image,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )?;
                let bitmap = self.target.CreateBitmapFromWicBitmap(&converter, None)?;
                self.target.DrawBitmap(
                    &bitmap,
                    Some(&direct2d_rect(icon.area)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
        Ok(())
    }

    /// Draws each label on one line inside its area
    fn write(&self, labels: &[Label], palette: Palette) -> Result<()> {
        // SAFETY: the target is live, and the colors, text and areas outlive their calls
        unsafe {
            let primary = self
                .target
                .CreateSolidColorBrush(&direct2d_color(palette.text), None)?;
            let secondary = self
                .target
                .CreateSolidColorBrush(&direct2d_color(palette.secondary_text), None)?;
            for label in labels {
                let (format, brush) = match label.style {
                    TextStyle::GroupName => (&self.group_name_format, &primary),
                    TextStyle::Title => (&self.small_format, &secondary),
                    TextStyle::GroupNumber => {
                        self.draw_ring(label.area, &secondary);
                        (&self.number_format, &secondary)
                    }
                };
                let text: Vec<u16> = label.text.encode_utf16().collect();
                self.target.DrawText(
                    &text,
                    format,
                    &direct2d_rect(label.area),
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        Ok(())
    }

    /// Outlines the circle that fits inside a square area
    fn draw_ring(&self, area: Rect, brush: &ID2D1SolidColorBrush) {
        // The line is centered on the shape's edge, so the shape is inset by half its width
        let inset = RING_WIDTH / 2.0;
        let radius = area.width / 2.0 - inset;
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: area.x + inset,
                top: area.y + inset,
                right: area.right() - inset,
                bottom: area.bottom() - inset,
            },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: the target is live, and the shape outlives the call
        unsafe {
            self.target
                .DrawRoundedRectangle(&shape, brush, RING_WIDTH, None);
        }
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
                    rect: direct2d_rect(*area),
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.FillRoundedRectangle(&shape, &brush);
            }
        }
        Ok(())
    }
}

/// Creates a format for one line of text that ends with an ellipsis when it is too long
fn text_format(
    factory: &IDWriteFactory,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
) -> Result<IDWriteTextFormat> {
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        ..Default::default()
    };
    // SAFETY: the strings are constants, and `trimming` outlives the call
    unsafe {
        let format = factory.CreateTextFormat(
            w!("Segoe UI Variable Text"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!(""),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let ellipsis = factory.CreateEllipsisTrimmingSign(&format)?;
        format.SetTrimming(&trimming, &ellipsis)?;
        Ok(format)
    }
}

/// Creates the format for a group's number, centered in its ring
fn centered_text_format(factory: &IDWriteFactory) -> Result<IDWriteTextFormat> {
    let format = text_format(factory, DWRITE_FONT_WEIGHT_NORMAL, GROUP_NUMBER_TEXT_SIZE)?;
    // SAFETY: the format is live, and the call takes no pointers
    unsafe { format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)? };
    Ok(format)
}

/// Converts a layout rectangle to the edges Direct2D draws with
fn direct2d_rect(area: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: area.x,
        top: area.y,
        right: area.right(),
        bottom: area.bottom(),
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

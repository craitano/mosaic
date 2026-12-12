//! A Direct2D drawing surface for the switcher window

use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_ALTERNATE, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, PCWSTR, Result, w};
use windows_numerics::Vector2;

use crate::desktop::app_info::AppIcon;
use crate::drawing::palette::Color;
use crate::layout::shelves::Rect;

const MAX_COLOR_PART: f32 = 255.0;
const TEXT: PCWSTR = w!("Segoe UI Variable Text");
const SYMBOLS: PCWSTR = w!("Segoe Fluent Icons");
// Has solid shapes that the icon font only has as outlines
const SOLID_SYMBOLS: PCWSTR = w!("Segoe UI Symbol");
const TRANSPARENT: Color = Color(0x00000000);
// Undrawn areas stay see-through, for the backdrop or for whatever is underneath
const SEE_THROUGH: D2D1_RENDER_TARGET_PROPERTIES = D2D1_RENDER_TARGET_PROPERTIES {
    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
    pixelFormat: D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    },
    dpiX: 0.0,
    dpiY: 0.0,
    usage: D2D1_RENDER_TARGET_USAGE_NONE,
    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
};
const GROUP_NAME_SIZE: f32 = 12.0;
const CAPTION_SIZE: f32 = 11.0;
const BADGE_SIZE: f32 = 10.0;
const BAR_TITLE_SIZE: f32 = 13.0;
const SYMBOL_SIZE: f32 = 12.0;

#[derive(Clone, Copy)]
pub enum Font {
    GroupName,
    Caption,
    Badge,
    BarTitle,
    Symbol,
    SolidSymbol,
    MenuItem,
}

/// What a canvas draws on
enum Surface {
    Window(ID2D1HwndRenderTarget),
    Bitmap(ID2D1DCRenderTarget),
}

pub struct Canvas {
    factory: ID2D1Factory,
    surface: Surface,
    // The surface, as the type the drawing calls are made on
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    text_factory: IDWriteFactory,
    images: IWICImagingFactory,
    // One format for each `Font`, in the order they are declared
    formats: [IDWriteTextFormat; 7],
}

impl Canvas {
    /// Creates a canvas for `window` that leaves undrawn areas see-through for the backdrop
    pub fn new(window: HWND) -> Result<Self> {
        let window_properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: window,
            ..Default::default()
        };
        // SAFETY: the property structs outlive the call, and `window` is live
        unsafe {
            let factory = new_factory()?;
            let target = factory.CreateHwndRenderTarget(&SEE_THROUGH, &window_properties)?;
            Self::on(factory, Surface::Window(target))
        }
    }

    /// Creates a canvas that draws on see-through bitmaps, one `bind` at a time
    pub fn for_bitmap() -> Result<Self> {
        // SAFETY: the property struct outlives the call
        unsafe {
            let factory = new_factory()?;
            let target = factory.CreateDCRenderTarget(&SEE_THROUGH)?;
            Self::on(factory, Surface::Bitmap(target))
        }
    }

    /// Points a bitmap canvas at the bitmap selected into a drawing context
    pub fn bind(&self, context: HDC, size: SIZE) -> Result<()> {
        let Surface::Bitmap(target) = &self.surface else {
            return Ok(());
        };
        let area = RECT {
            right: size.cx,
            bottom: size.cy,
            ..Default::default()
        };
        // SAFETY: `area` outlives the call, and the caller keeps the context alive while drawing
        unsafe { target.BindDC(context, &area) }
    }

    /// Creates a canvas that draws on a surface
    fn on(factory: ID2D1Factory, surface: Surface) -> Result<Self> {
        let target: ID2D1RenderTarget = match &surface {
            Surface::Window(target) => target.cast()?,
            Surface::Bitmap(target) => target.cast()?,
        };
        // SAFETY: the color outlives its call, and COM is initialized on this thread before the
        // image factory is created
        let (brush, text_factory, images) = unsafe {
            // Colored subpixel smoothing leaves fringes on a see-through window
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&direct2d_color(TRANSPARENT), None)?;
            let text_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let images = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            (brush, text_factory, images)
        };

        let normal = DWRITE_FONT_WEIGHT_NORMAL;
        let formats = [
            text_format(
                &text_factory,
                TEXT,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                GROUP_NAME_SIZE,
            )?,
            text_format(&text_factory, TEXT, normal, CAPTION_SIZE)?,
            text_format(&text_factory, TEXT, normal, BADGE_SIZE)?,
            text_format(&text_factory, TEXT, normal, BAR_TITLE_SIZE)?,
            text_format(&text_factory, SYMBOLS, normal, SYMBOL_SIZE)?,
            text_format(&text_factory, SOLID_SYMBOLS, normal, SYMBOL_SIZE)?,
            text_format(&text_factory, TEXT, normal, BAR_TITLE_SIZE)?,
        ];
        // SAFETY: the formats are live, and these calls take no pointers
        unsafe {
            formats[Font::Badge as usize].SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            formats[Font::Symbol as usize].SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            formats[Font::SolidSymbol as usize].SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            formats[Font::BarTitle as usize].SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
        }
        Ok(Self {
            factory,
            surface,
            target,
            brush,
            text_factory,
            images,
            formats,
        })
    }

    /// Clears the surface and lets `contents` draw on it, failing if the graphics device was
    /// lost and a new canvas is needed
    pub fn draw(&self, dpi: f32, contents: impl FnOnce() -> Result<()>) -> Result<()> {
        if let Surface::Window(target) = &self.surface {
            match_window_size(target)?;
        }
        // SAFETY: the target is live, and the color outlives the call
        unsafe {
            self.target.SetDpi(dpi, dpi);
            self.target.BeginDraw();
            self.target.Clear(Some(&direct2d_color(TRANSPARENT)));
        }
        let contents = contents();
        // SAFETY: the target is live and BeginDraw was called above
        let drawn = unsafe { self.target.EndDraw(None, None) };
        contents.and(drawn)
    }

    /// Fills a rounded rectangle
    pub fn fill(&self, area: Rect, radius: f32, color: Color) {
        let shape = rounded(area, radius);
        // SAFETY: the target is live, and the shape outlives the call
        unsafe { self.target.FillRoundedRectangle(&shape, self.brush(color)) };
    }

    /// Fills a rounded rectangle, leaving a rounded hole in it
    pub fn frame(
        &self,
        area: Rect,
        radius: f32,
        hole: Rect,
        hole_radius: f32,
        color: Color,
    ) -> Result<()> {
        // SAFETY: the factory and target are live, and the shapes outlive their calls
        unsafe {
            let outside = self
                .factory
                .CreateRoundedRectangleGeometry(&rounded(area, radius))?;
            let inside = self
                .factory
                .CreateRoundedRectangleGeometry(&rounded(hole, hole_radius))?;
            // Where the two shapes overlap, alternate filling leaves a gap
            let shape = self.factory.CreateGeometryGroup(
                D2D1_FILL_MODE_ALTERNATE,
                &[Some(outside.into()), Some(inside.into())],
            )?;
            self.target.FillGeometry(&shape, self.brush(color), None);
        }
        Ok(())
    }

    /// Draws a rounded outline whose line lies just inside the area's edges
    pub fn outline(&self, area: Rect, radius: f32, line_width: f32, color: Color) {
        // Direct2D centers the line on the shape's edge
        let inset = line_width / 2.0;
        let shape = rounded(area.grown(-inset), radius - inset);
        // SAFETY: the target is live, and the shape outlives the call
        unsafe {
            self.target
                .DrawRoundedRectangle(&shape, self.brush(color), line_width, None);
        }
    }

    /// Draws a shield that fills an area
    pub fn shield(&self, area: Rect, fill: Color, outline: Color) -> Result<()> {
        // Points are given as fractions of the area
        let point = |x: f32, y: f32| Vector2 {
            X: area.x + x * area.width,
            Y: area.y + y * area.height,
        };
        let curve = |point1, point2, point3| D2D1_BEZIER_SEGMENT {
            point1,
            point2,
            point3,
        };
        // SAFETY: the factory and target are live, and the curves outlive their calls
        unsafe {
            let shape = self.factory.CreatePathGeometry()?;
            let sink = shape.Open()?;
            sink.BeginFigure(point(0.5, 0.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(point(1.0, 0.16));
            sink.AddLine(point(1.0, 0.5));
            sink.AddBezier(&curve(point(1.0, 0.78), point(0.72, 0.93), point(0.5, 1.0)));
            sink.AddBezier(&curve(point(0.28, 0.93), point(0.0, 0.78), point(0.0, 0.5)));
            sink.AddLine(point(0.0, 0.16));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            self.target.FillGeometry(&shape, self.brush(fill), None);
            self.target
                .DrawGeometry(&shape, self.brush(outline), 1.0, None);
        }
        Ok(())
    }

    /// Draws text inside an area, cutting off whatever does not fit
    pub fn text(&self, text: &str, font: Font, area: Rect, color: Color) {
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the target is live, and the text and area outlive the call
        unsafe {
            self.target.DrawText(
                &text,
                self.format(font),
                &direct2d_rect(area),
                self.brush(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Returns the width one line of text takes in a font
    pub fn text_width(&self, text: &str, font: Font) -> Result<f32> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the text and `metrics` outlive their calls
        unsafe {
            let layout =
                self.text_factory
                    .CreateTextLayout(&text, self.format(font), f32::MAX, 0.0)?;
            layout.GetMetrics(&mut metrics)?;
        }
        Ok(metrics.width)
    }

    /// Draws an app icon scaled to an area, or nothing if Windows cannot convert the icon
    pub fn icon(&self, icon: &AppIcon, area: Rect) -> Result<()> {
        // SAFETY: the icon handle is live while `icon` is, the pixel format is a constant, and
        // the area outlives the call
        unsafe {
            let Ok(image) = self.images.CreateBitmapFromHICON(icon.handle()) else {
                return Ok(());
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
                Some(&direct2d_rect(area)),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        Ok(())
    }

    /// Returns the canvas's one brush, set to a color
    fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: the brush is live, and the color outlives the call
        unsafe { self.brush.SetColor(&direct2d_color(color)) };
        &self.brush
    }

    /// Returns the text format for a font
    fn format(&self, font: Font) -> &IDWriteTextFormat {
        &self.formats[font as usize]
    }
}

/// Resizes a window's drawing surface to match the window
fn match_window_size(target: &ID2D1HwndRenderTarget) -> Result<()> {
    let mut client = RECT::default();
    // SAFETY: `client` and `size` outlive their calls, and the target is live
    unsafe {
        GetClientRect(target.GetHwnd(), &mut client)?;
        let size = D2D_SIZE_U {
            width: client.right as u32,
            height: client.bottom as u32,
        };
        if target.GetPixelSize() != size {
            target.Resize(&size)?;
        }
    }
    Ok(())
}

/// Creates the factory that makes Direct2D surfaces and shapes
fn new_factory() -> Result<ID2D1Factory> {
    // SAFETY: this call takes no pointers
    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
}

/// Creates a format for one line of text that ends with an ellipsis when it is too long
fn text_format(
    factory: &IDWriteFactory,
    family: PCWSTR,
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
            family,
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

/// Converts a layout rectangle to a Direct2D shape with rounded corners
fn rounded(area: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: direct2d_rect(area),
        radiusX: radius,
        radiusY: radius,
    }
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

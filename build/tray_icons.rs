//! Generates the tray icons and the resource script that embeds them

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use tiny_skia::{Color, FillRule, Paint, Path as TilePath, PathBuilder, Pixmap, Transform};

// Covers Windows display scales from 100% to 300%
const SIZES: [u32; 8] = [16, 20, 24, 28, 32, 36, 40, 48];
const LIT_TILE: usize = 1;

struct Theme {
    file_name: &'static str,
    // These match the IDs in src/system/tray_icon.rs
    resource_id: u32,
    plain: [u8; 3],
    lit: [u8; 3],
}

const THEMES: [Theme; 2] = [
    Theme {
        file_name: "tray-dark.ico",
        resource_id: 101,
        plain: [0xFF, 0xFF, 0xFF],
        lit: [0x60, 0xCD, 0xFF],
    },
    Theme {
        file_name: "tray-light.ico",
        resource_id: 102,
        plain: [0x1B, 0x1B, 0x1B],
        lit: [0x00, 0x67, 0xC0],
    },
];

/// Writes every icon and returns the path of the resource script that lists them
pub fn write_resources(directory: &Path) -> io::Result<PathBuf> {
    let mut script = String::new();
    for theme in &THEMES {
        let path = directory.join(theme.file_name);
        write_icon(&path, theme)?;
        let escaped = path.display().to_string().replace('\\', "\\\\");
        script.push_str(&format!("{} ICON \"{escaped}\"\n", theme.resource_id));
    }

    let script_path = directory.join("mosaic.rc");
    fs::write(&script_path, script)?;
    Ok(script_path)
}

/// Writes an .ico file holding one image per size
fn write_icon(path: &Path, theme: &Theme) -> io::Result<()> {
    let mut icon = IconDir::new(ResourceType::Icon);
    for size in SIZES {
        let image = IconImage::from_rgba_data(size, size, draw(size, theme));
        // BMP encoding would drop fully opaque sizes to a low color depth
        icon.add_entry(IconDirEntry::encode_as_png(&image)?);
    }
    icon.write(File::create(path)?)
}

/// Draws the icon and returns its pixels as straight RGBA
fn draw(size: u32, theme: &Theme) -> Vec<u8> {
    let mut canvas = Pixmap::new(size, size).expect("icon size should be valid");
    for (index, tile) in tiles(size).into_iter().enumerate() {
        let [red, green, blue] = if index == LIT_TILE {
            theme.lit
        } else {
            theme.plain
        };
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(red, green, blue, 0xFF));
        canvas.fill_path(
            &tile,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    canvas
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect()
}

/// Lays out a wide and a narrow tile on the top row, and the reverse below
fn tiles(size: u32) -> [TilePath; 4] {
    let margin = size / 10;
    let gap = (size / 12).max(1);
    let available = size - margin * 2 - gap;

    let top = available.div_ceil(2);
    let bottom = available - top;
    let bottom_y = margin + top + gap;
    let wide = (available * 4 + 3) / 6;
    let narrow = (available * 2 + 3) / 6;
    let radius = corner_radius(size);

    [
        (margin, margin, wide, top),
        (margin + wide + gap, margin, available - wide, top),
        (margin, bottom_y, narrow, bottom),
        (margin + narrow + gap, bottom_y, available - narrow, bottom),
    ]
    .map(|(x, y, width, height)| rounded_tile(x, y, width, height, radius))
}

/// Picks a corner radius, keeping the smallest icons square so they stay crisp
fn corner_radius(size: u32) -> u32 {
    match size {
        40.. => 3,
        32.. => 2,
        20.. => 1,
        _ => 0,
    }
}

/// Builds the outline of a tile with rounded corners
fn rounded_tile(x: u32, y: u32, width: u32, height: u32, radius: u32) -> TilePath {
    let radius = radius.min(width.min(height) / 3) as f32;
    let left = x as f32;
    let top = y as f32;
    let right = (x + width) as f32;
    let bottom = (y + height) as f32;

    let mut path = PathBuilder::new();
    path.move_to(left + radius, top);
    path.line_to(right - radius, top);
    path.quad_to(right, top, right, top + radius);
    path.line_to(right, bottom - radius);
    path.quad_to(right, bottom, right - radius, bottom);
    path.line_to(left + radius, bottom);
    path.quad_to(left, bottom, left, bottom - radius);
    path.line_to(left, top + radius);
    path.quad_to(left, top, left + radius, top);
    path.close();
    path.finish().expect("tile outline should be valid")
}

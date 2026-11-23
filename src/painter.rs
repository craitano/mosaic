//! Draws an arrangement of windows on a canvas

use windows::core::Result;

use crate::arrange::{Arrangement, Label, PRESSED_SCALE, TextStyle, Tile};
use crate::canvas::{Canvas, Font};
use crate::palette::Palette;
use crate::shelves::{self, Rect};

const GROUP_RADIUS: f32 = 8.0;
const THUMBNAIL_RADIUS: f32 = 4.0;
const RING_WIDTH: f32 = 1.0;
const TILE_RADIUS: f32 = 6.0;
const SELECTION_WIDTH: f32 = 2.0;
const CAPTION_TIME_GAP: f32 = 6.0;
const TIME_PILL_HEIGHT: f32 = 16.0;
const TIME_PILL_PADDING: f32 = 6.0;

/// Draws the arrangement, failing if the graphics device was lost and a new canvas is needed
pub fn paint(canvas: &Canvas, arrangement: &Arrangement) -> Result<()> {
    canvas.draw(arrangement.dpi, || draw_contents(canvas, arrangement))
}

/// Draws everything in an arrangement, back to front
fn draw_contents(canvas: &Canvas, arrangement: &Arrangement) -> Result<()> {
    let palette = arrangement.palette;
    for &group in &arrangement.groups {
        canvas.fill(group, GROUP_RADIUS, palette.group_background);
    }
    for label in &arrangement.labels {
        write(canvas, label, palette);
    }
    for icon in &arrangement.icons {
        canvas.icon(&icon.image, icon.area)?;
    }
    let hovered = arrangement
        .hovered
        .and_then(|tile| arrangement.tiles.get(tile));
    if let Some(tile) = hovered {
        let color = if arrangement.pressed {
            palette.pressed
        } else {
            palette.hover
        };
        let area = arrangement.pointer_area(tile);
        let radius = if area == tile.area {
            TILE_RADIUS
        } else {
            GROUP_RADIUS
        };
        canvas.fill(area, radius, color);
    }
    for (index, tile) in arrangement.tiles.iter().enumerate() {
        let mut thumbnail = shelves::thumbnail_area(tile.area);
        if arrangement.pressed_tile() == Some(index) {
            thumbnail = thumbnail.scaled(PRESSED_SCALE);
        }
        canvas.fill(thumbnail, THUMBNAIL_RADIUS, palette.thumbnail_backing);
        if let Some(area) = shelves::caption_area(tile.area) {
            write_caption(canvas, tile, area, palette)?;
        }
    }
    if let Some(tile) = arrangement.selected_tile() {
        canvas.outline(tile.area, TILE_RADIUS, SELECTION_WIDTH, palette.selection);
    }
    if let Some(bar) = arrangement.bar() {
        canvas.fill(bar.divider, 0.0, palette.divider);
        write(canvas, &bar.title, palette);
        if let Some(icon) = &bar.icon {
            canvas.icon(&icon.image, icon.area)?;
        }
    }
    Ok(())
}

/// Draws a label in its style, with a ring around a group's number
fn write(canvas: &Canvas, label: &Label, palette: Palette) {
    let (font, color) = match label.style {
        TextStyle::GroupName => (Font::GroupName, palette.text),
        TextStyle::BarTitle => (Font::BarTitle, palette.text),
        TextStyle::GroupNumber => {
            let radius = label.area.width / 2.0;
            canvas.outline(label.area, radius, RING_WIDTH, palette.secondary_text);
            (Font::Badge, palette.secondary_text)
        }
    };
    canvas.text(&label.text, font, label.area, color);
}

/// Draws a window's title, with its last-active time in a pill at the right where there is room
fn write_caption(canvas: &Canvas, tile: &Tile, area: Rect, palette: Palette) -> Result<()> {
    let mut title_area = area;
    if let Some(time) = &tile.last_active {
        let width = canvas.text_width(time, Font::Badge)? + TIME_PILL_PADDING * 2.0;
        // A pill that would take more than half the caption is left off
        if width + CAPTION_TIME_GAP <= area.width / 2.0 {
            title_area.width -= width + CAPTION_TIME_GAP;
            let height = TIME_PILL_HEIGHT.min(area.height);
            let top = area.y + (area.height - height) / 2.0;
            let pill = Rect::new(area.right() - width, top, width, height);
            canvas.fill(pill, height / 2.0, palette.thumbnail_backing);
            canvas.text(time, Font::Badge, pill, palette.text);
        }
    }
    canvas.text(
        &tile.title,
        Font::Caption,
        title_area,
        palette.secondary_text,
    );
    Ok(())
}

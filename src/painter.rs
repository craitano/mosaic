//! Draws an arrangement of windows on a canvas

use windows::core::Result;

use crate::arrange::{self, Arrangement, Label, PRESSED_SCALE, SPEAKER_GLYPH, TextStyle, Tile};
use crate::canvas::{Canvas, Font};
use crate::monitors::MonitorIcon;
use crate::palette::Palette;
use crate::shelves::{self, Rect};

const GROUP_RADIUS: f32 = 8.0;
const THUMBNAIL_RADIUS: f32 = 4.0;
const RING_WIDTH: f32 = 1.0;
const TILE_RADIUS: f32 = 6.0;
const SELECTION_WIDTH: f32 = 2.0;
const CAPTION_GAP: f32 = 6.0;
const TIME_PILL_HEIGHT: f32 = 16.0;
const TIME_PILL_PADDING: f32 = 6.0;
const MONITOR_RADIUS: f32 = 1.0;
const MARKER_WIDTH: f32 = 14.0;
const SHIELD_WIDTH: f32 = 10.0;
const SHIELD_HEIGHT: f32 = 12.0;
const BAR_STATE_GAP: f32 = 16.0;
// How much of the wants-attention background stays while its outline is hidden
const DIMMED_ATTENTION: f32 = 0.4;
// A glyph in the Segoe Fluent Icons font
const WARNING_GLYPH: &str = "\u{E7BA}";

/// Draws the arrangement, or fails if the graphics device was lost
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
        if tile.state.wants_attention {
            let strength = arrangement.attention_strength;
            let background = palette
                .attention
                .faded(DIMMED_ATTENTION + (1.0 - DIMMED_ATTENTION) * strength);
            // The thumbnail is left out so that a see-through one is not tinted
            canvas.frame(
                tile.area,
                TILE_RADIUS,
                thumbnail,
                THUMBNAIL_RADIUS,
                background,
            )?;
            let outline = palette.attention_outline.faded(strength);
            canvas.outline(tile.area, TILE_RADIUS, SELECTION_WIDTH, outline);
        }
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
    if let Some(mut bar) = arrangement.bar() {
        canvas.fill(bar.divider, 0.0, palette.divider);
        if let Some(state) = &bar.state {
            let width = canvas.text_width(state, Font::GroupName)?;
            let area = arrange::take_right(&mut bar.title.area, width, BAR_STATE_GAP);
            canvas.text(state, Font::GroupName, area, palette.secondary_text);
        }
        write(canvas, &bar.title, palette);
        if let Some(icon) = &bar.icon {
            canvas.icon(&icon.image, icon.area)?;
        }
    }
    Ok(())
}

/// Draws a label, with a ring around group numbers
fn write(canvas: &Canvas, label: &Label, palette: Palette) {
    let (font, color) = match label.style {
        TextStyle::GroupName => (Font::GroupName, palette.text),
        TextStyle::Symbol => (Font::Symbol, palette.secondary_text),
        TextStyle::BarTitle => (Font::BarTitle, palette.text),
        TextStyle::GroupNumber => {
            let radius = label.area.width / 2.0;
            canvas.outline(label.area, radius, RING_WIDTH, palette.secondary_text);
            (Font::Badge, palette.secondary_text)
        }
    };
    canvas.text(&label.text, font, label.area, color);
}

/// Draws a tile's caption: monitor icon, state markers, title and last-active time
fn write_caption(canvas: &Canvas, tile: &Tile, area: Rect, palette: Palette) -> Result<()> {
    let mut title_area = area;
    // Anything that would leave the title less than half the caption is skipped
    let mut spare = area.width / 2.0;
    let mut fits = |width: f32| {
        let fits = width + CAPTION_GAP <= spare;
        if fits {
            spare -= width + CAPTION_GAP;
        }
        fits
    };
    if let Some(time) = &tile.last_active {
        let width = canvas.text_width(time, Font::Badge)? + TIME_PILL_PADDING * 2.0;
        if fits(width) {
            let slot = arrange::take_right(&mut title_area, width, CAPTION_GAP);
            let pill = centered(slot, TIME_PILL_HEIGHT.min(slot.height));
            canvas.fill(pill, pill.height / 2.0, palette.thumbnail_backing);
            canvas.text(time, Font::Badge, pill, palette.text);
        }
    }
    if let Some(icon) = &tile.monitor
        && fits(icon.width)
    {
        let slot = arrange::take_left(&mut title_area, icon.width, CAPTION_GAP);
        draw_monitor_icon(canvas, icon, centered(slot, icon.height), palette);
    }
    if tile.state.not_responding && fits(MARKER_WIDTH) {
        let slot = arrange::take_left(&mut title_area, MARKER_WIDTH, CAPTION_GAP);
        canvas.text(WARNING_GLYPH, Font::Symbol, slot, palette.warning);
    }
    if tile.state.playing_audio && fits(MARKER_WIDTH) {
        let slot = arrange::take_left(&mut title_area, MARKER_WIDTH, CAPTION_GAP);
        canvas.text(SPEAKER_GLYPH, Font::Symbol, slot, palette.secondary_text);
    }
    if tile.state.administrator && fits(SHIELD_WIDTH) {
        let slot = arrange::take_left(&mut title_area, SHIELD_WIDTH, CAPTION_GAP);
        let area = centered(slot, SHIELD_HEIGHT);
        canvas.shield(area, palette.shield, palette.secondary_text)?;
    }
    canvas.text(
        &tile.title,
        Font::Caption,
        title_area,
        palette.secondary_text,
    );
    Ok(())
}

/// Draws the monitor layout with the window's monitor highlighted
fn draw_monitor_icon(canvas: &Canvas, icon: &MonitorIcon, area: Rect, palette: Palette) {
    // Snap to whole pixels so the tiny shapes stay sharp
    let (left, top) = (area.x.round(), area.y.round());
    for (index, monitor) in icon.monitors.iter().enumerate() {
        let color = if index == icon.current {
            palette.text
        } else {
            palette.other_monitor
        };
        canvas.fill(monitor.offset(left, top), MONITOR_RADIUS, color);
    }
}

/// Returns a slot shrunk to this height and centered vertically
fn centered(slot: Rect, height: f32) -> Rect {
    Rect {
        y: slot.y + (slot.height - height) / 2.0,
        height,
        ..slot
    }
}

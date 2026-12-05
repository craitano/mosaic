//! Draws an arrangement of windows on a canvas

use windows::core::Result;

use crate::arrange::{self, Arrangement, Label, PRESSED_SCALE, TextStyle, Tile};
use crate::canvas::{Canvas, Font};
use crate::monitors::MonitorIcon;
use crate::palette::{Color, Palette};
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
const BADGE_MARGIN: f32 = 6.0;
const BADGE_PADDING: f32 = 5.0;
const BADGE_HEIGHT: f32 = 24.0;
const BADGE_GAP: f32 = 6.0;
const BADGE_RADIUS: f32 = 4.0;
// Dark in both color modes, since it sits on a screenshot of any color
const BADGE_BACKING: Color = Color(0x000000B8);
const MARKER_WIDTH: f32 = 14.0;
const SHIELD_WIDTH: f32 = 10.0;
const SHIELD_HEIGHT: f32 = 12.0;
const BAR_STATE_GAP: f32 = 16.0;
const SECTION_LINE_GAP: f32 = 10.0;
// How much of the wants-attention background stays while its outline is hidden
const DIMMED_ATTENTION: f32 = 0.4;
// A glyph in the Segoe Fluent Icons font
const WARNING_GLYPH: &str = "\u{E7BA}";
const CLOSE_GLYPH: &str = "\u{E8BB}";
// The red of a title bar's close button under the pointer
const CLOSE_HOVERED: Color = Color(0xC42B1CFF);
// A glyph in the Segoe UI Symbol font
const SPEAKER_GLYPH: &str = "\u{1F50A}";

/// Draws the arrangement, or fails if the graphics device was lost
pub fn paint(canvas: &Canvas, arrangement: &Arrangement) -> Result<()> {
    canvas.draw(arrangement.dpi, || draw_contents(canvas, arrangement))
}

/// Draws what sits on top of the thumbnails, or fails if the graphics device was lost
pub fn paint_overlay(canvas: &Canvas, arrangement: &Arrangement) -> Result<()> {
    canvas.draw(arrangement.dpi, || {
        for tile in &arrangement.tiles {
            let thumbnail = shelves::thumbnail_area(tile.area);
            // Badges that would cover much of a small thumbnail are left out
            if thumbnail.height < BADGE_HEIGHT * 2.0 {
                continue;
            }
            draw_state_badge(canvas, tile, thumbnail)?;
            if let Some(icon) = &tile.monitor {
                draw_monitor_badge(canvas, icon, thumbnail);
            }
        }
        draw_close_button(canvas, arrangement);
        Ok(())
    })
}

/// Returns where a tile's close button goes, in the top right corner of its thumbnail, or
/// nothing if the window cannot be closed or the thumbnail is too small to hold one
pub fn close_button_area(tile: &Tile) -> Option<Rect> {
    let thumbnail = shelves::thumbnail_area(tile.area);
    let fits = thumbnail.width.min(thumbnail.height) >= BADGE_HEIGHT * 2.0;
    // Windows stops a normal app from closing one that runs as administrator
    (fits && !tile.state.administrator).then(|| {
        Rect::new(
            thumbnail.right() - BADGE_MARGIN - BADGE_HEIGHT,
            thumbnail.y + BADGE_MARGIN,
            BADGE_HEIGHT,
            BADGE_HEIGHT,
        )
    })
}

/// Draws the close button of the tile under the pointer, red while the pointer is on it
fn draw_close_button(canvas: &Canvas, arrangement: &Arrangement) {
    let hovered = arrangement
        .hovered
        .and_then(|tile| arrangement.tiles.get(tile));
    if let Some(area) = hovered.and_then(close_button_area) {
        let backing = if arrangement.close_hovered {
            CLOSE_HOVERED
        } else {
            BADGE_BACKING
        };
        canvas.fill(area, BADGE_RADIUS, backing);
        canvas.text(CLOSE_GLYPH, Font::Symbol, area, Palette::DARK.text);
    }
}

/// Draws the window's states on a dark badge in the thumbnail's bottom left corner
fn draw_state_badge(canvas: &Canvas, tile: &Tile, thumbnail: Rect) -> Result<()> {
    let state = tile.state;
    let mut width = BADGE_PADDING * 2.0 - BADGE_GAP;
    if state.not_responding {
        width += MARKER_WIDTH + BADGE_GAP;
    }
    if state.administrator {
        width += SHIELD_WIDTH + BADGE_GAP;
    }
    let is_empty = !state.not_responding && !state.administrator;
    if is_empty || width > thumbnail.width / 2.0 {
        return Ok(());
    }
    let badge = Rect::new(
        thumbnail.x + BADGE_MARGIN,
        thumbnail.bottom() - BADGE_MARGIN - BADGE_HEIGHT,
        width,
        BADGE_HEIGHT,
    );
    canvas.fill(badge, BADGE_RADIUS, BADGE_BACKING);
    let palette = Palette::DARK;
    let mut content = Rect {
        x: badge.x + BADGE_PADDING,
        ..badge
    };
    if state.not_responding {
        let slot = arrange::take_left(&mut content, MARKER_WIDTH, BADGE_GAP);
        canvas.text(WARNING_GLYPH, Font::Symbol, slot, palette.warning);
    }
    if state.administrator {
        let slot = arrange::take_left(&mut content, SHIELD_WIDTH, BADGE_GAP);
        let area = centered(slot, SHIELD_HEIGHT);
        canvas.shield(area, palette.shield, palette.secondary_text)?;
    }
    Ok(())
}

/// Draws the monitor icon on a dark badge in the thumbnail's bottom right corner
fn draw_monitor_badge(canvas: &Canvas, icon: &MonitorIcon, thumbnail: Rect) {
    let width = icon.width + BADGE_PADDING * 2.0;
    if width > thumbnail.width / 2.0 {
        return;
    }
    let badge = Rect::new(
        thumbnail.right() - BADGE_MARGIN - width,
        thumbnail.bottom() - BADGE_MARGIN - BADGE_HEIGHT,
        width,
        BADGE_HEIGHT,
    );
    canvas.fill(badge, BADGE_RADIUS, BADGE_BACKING);
    let slot = Rect {
        x: badge.x + BADGE_PADDING,
        width: icon.width,
        ..badge
    };
    draw_monitor_icon(canvas, icon, centered(slot, icon.height), Palette::DARK);
}

/// Draws everything in an arrangement, back to front
fn draw_contents(canvas: &Canvas, arrangement: &Arrangement) -> Result<()> {
    let palette = arrangement.palette;
    for &group in &arrangement.groups {
        canvas.fill(group, GROUP_RADIUS, palette.group_background);
    }
    for label in &arrangement.labels {
        write(canvas, label, palette)?;
    }
    for icon in &arrangement.icons {
        canvas.icon(&icon.image, icon.area)?;
    }
    for &speaker in &arrangement.speakers {
        canvas.text(SPEAKER_GLYPH, Font::SolidSymbol, speaker, palette.sound);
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
        write(canvas, &bar.title, palette)?;
        if let Some(icon) = &bar.icon {
            canvas.icon(&icon.image, icon.area)?;
        }
    }
    Ok(())
}

/// Draws a label, with a ring around group numbers and a line running on from section names
fn write(canvas: &Canvas, label: &Label, palette: Palette) -> Result<()> {
    let (font, color) = match label.style {
        TextStyle::Section => {
            let mut line = label.area;
            let width = canvas.text_width(&label.text, Font::GroupName)?;
            arrange::take_left(&mut line, width, SECTION_LINE_GAP);
            canvas.fill(centered(line, 1.0), 0.0, palette.divider);
            (Font::GroupName, palette.secondary_text)
        }
        TextStyle::GroupName => (Font::GroupName, palette.text),
        TextStyle::BarTitle => (Font::BarTitle, palette.text),
        TextStyle::GroupNumber => {
            let radius = label.area.width / 2.0;
            canvas.outline(label.area, radius, RING_WIDTH, palette.secondary_text);
            (Font::Badge, palette.secondary_text)
        }
    };
    canvas.text(&label.text, font, label.area, color);
    Ok(())
}

/// Draws a tile's caption: its title, then its last-active time where there is room
fn write_caption(canvas: &Canvas, tile: &Tile, area: Rect, palette: Palette) -> Result<()> {
    let mut title_area = area;
    if let Some(time) = &tile.last_active {
        let width = canvas.text_width(time, Font::Badge)? + TIME_PILL_PADDING * 2.0;
        // The title keeps at least half the caption
        if width + CAPTION_GAP <= area.width / 2.0 {
            let slot = arrange::take_right(&mut title_area, width, CAPTION_GAP);
            let pill = centered(slot, TIME_PILL_HEIGHT.min(slot.height));
            canvas.fill(pill, pill.height / 2.0, palette.thumbnail_backing);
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

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HWND;

    use super::*;
    use crate::window_state::WindowState;

    fn tile(width: f32, height: f32, administrator: bool) -> Tile {
        Tile {
            window: HWND::default(),
            group: 0,
            area: Rect::new(0.0, 0.0, width, height),
            title: String::new(),
            last_active: None,
            icon: None,
            monitor: None,
            state: WindowState {
                administrator,
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_close_button_sits_inside_the_thumbnail() {
        let tile = tile(300.0, 200.0, false);
        let thumbnail = shelves::thumbnail_area(tile.area);
        let button = close_button_area(&tile).unwrap();
        assert!(button.x >= thumbnail.x && button.right() <= thumbnail.right());
        assert!(button.y >= thumbnail.y && button.bottom() <= thumbnail.bottom());
    }

    #[test]
    fn administrator_windows_and_small_thumbnails_get_no_close_button() {
        assert!(close_button_area(&tile(300.0, 200.0, true)).is_none());
        assert!(close_button_area(&tile(40.0, 40.0, false)).is_none());
    }
}

//! Lays out the open apps' windows as tiles and describes what to draw around them

use std::rc::Rc;

use windows::Win32::Foundation::HWND;

use crate::app_info::AppIcon;
use crate::palette::Palette;
use crate::recency;
use crate::shelves::{self, Layout, Rect};
use crate::theme::{self, Theme};
use crate::window_list::{self, App};

const PADDING: f32 = 20.0;
// The space below the groups, holding the bar that describes the selected window
const BOTTOM_BAR_HEIGHT: f32 = 54.0;
const BAR_GAP: f32 = 10.0;
const BAR_PADDING: f32 = 6.0;
const BAR_ICON_SIZE: f32 = 24.0;
const BAR_ICON_GAP: f32 = 10.0;
const HEADER_GAP: f32 = 6.0;
const ICON_SIZE: f32 = 16.0;
const GROUP_NUMBER_SIZE: f32 = 16.0;
// Number keys can only reach the first nine groups
const NUMBERED_GROUPS: usize = 9;

pub struct Tile {
    pub window: HWND,
    pub group: usize,
    pub area: Rect,
    pub title: String,
    pub last_active: Option<String>,
    pub icon: Option<Rc<AppIcon>>,
}

pub struct Icon {
    pub image: Rc<AppIcon>,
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
    BarTitle,
}

pub struct Bar {
    pub divider: Rect,
    pub icon: Option<Icon>,
    pub title: Label,
}

pub struct Arrangement {
    pub width: f32,
    pub height: f32,
    pub palette: Palette,
    pub dpi: f32,
    pub groups: Vec<Rect>,
    pub labels: Vec<Label>,
    pub icons: Vec<Icon>,
    pub tiles: Vec<Tile>,
    pub selected: usize,
    bar_area: Rect,
}

impl Arrangement {
    /// Moves the selection to a tile, if there is one at that index
    pub fn select(&mut self, index: usize) {
        if index < self.tiles.len() {
            self.selected = index;
        }
    }

    /// Returns the selected tile, or nothing if there are no windows
    pub fn selected_tile(&self) -> Option<&Tile> {
        self.tiles.get(self.selected)
    }

    /// Lays out the bar under the groups for the selected window: a dividing line, then the
    /// app's icon and the full title
    pub fn bar(&self) -> Option<Bar> {
        let tile = self.selected_tile()?;
        let area = self.bar_area;
        let mut content = Rect {
            y: area.y + BAR_PADDING,
            height: area.height - BAR_PADDING,
            ..area
        };
        let icon = tile.icon.clone().map(|image| Icon {
            image,
            area: centered_square(take_left(&mut content, BAR_ICON_SIZE, BAR_ICON_GAP)),
        });
        Some(Bar {
            divider: Rect {
                height: 1.0,
                ..area
            },
            icon,
            title: Label {
                text: tile.title.clone(),
                area: content,
                style: TextStyle::BarTitle,
            },
        })
    }
}

/// Arranges the apps' windows to fit in a space, in device-independent pixels, with the first
/// window selected
pub fn arrange(
    apps: &[App],
    max_width: f32,
    max_height: f32,
    theme: Theme,
    dpi: f32,
) -> Arrangement {
    let window_counts: Vec<usize> = apps.iter().map(|app| app.windows.len()).collect();
    let layout = shelves::layout(
        &window_counts,
        max_width - PADDING * 2.0,
        max_height - PADDING * 2.0 - BOTTOM_BAR_HEIGHT,
    );
    let mut palette = Palette::default_for(theme);
    if let Some(accent) = theme::accent_color() {
        palette.selection = accent;
    }
    let (labels, icons) = headers(&layout, apps);
    let bar_top = PADDING + layout.height + BAR_GAP;
    Arrangement {
        width: layout.width + PADDING * 2.0,
        height: layout.height + PADDING * 2.0 + BOTTOM_BAR_HEIGHT,
        palette,
        dpi,
        groups: layout
            .groups
            .iter()
            .map(|group| place(group.area))
            .collect(),
        labels,
        icons,
        tiles: tiles(&layout, apps),
        selected: 0,
        bar_area: Rect::new(PADDING, bar_top, layout.width, BOTTOM_BAR_HEIGHT - BAR_GAP),
    }
}

/// Lists every window's tile in the order the selection steps through them
fn tiles(layout: &Layout, apps: &[App]) -> Vec<Tile> {
    let mut tiles = Vec::new();
    for (index, (group, app)) in layout.groups.iter().zip(apps).enumerate() {
        for (&area, &window) in group.tiles.iter().zip(&app.windows) {
            tiles.push(Tile {
                window,
                group: index,
                area: place(area),
                title: window_list::window_title(window),
                last_active: recency::last_active(window)
                    .map(|time| recency::describe(time.elapsed())),
                icon: app.icon.clone(),
            });
        }
    }
    tiles
}

/// Describes each group's header: its number at the right, then its icon and app name
fn headers(layout: &Layout, apps: &[App]) -> (Vec<Label>, Vec<Icon>) {
    let (mut labels, mut icons) = (Vec::new(), Vec::new());
    for (index, (group, app)) in layout.groups.iter().zip(apps).enumerate() {
        let mut header = place(group.header);
        if index < NUMBERED_GROUPS {
            labels.push(Label {
                text: (index + 1).to_string(),
                area: centered_square(take_right(&mut header, GROUP_NUMBER_SIZE, HEADER_GAP)),
                style: TextStyle::GroupNumber,
            });
        }
        if let Some(image) = app.icon.clone() {
            let area = centered_square(take_left(&mut header, ICON_SIZE, HEADER_GAP));
            icons.push(Icon { image, area });
        }
        labels.push(Label {
            text: app.name.clone(),
            area: header,
            style: TextStyle::GroupName,
        });
    }
    (labels, icons)
}

/// Splits `width` off the left of an area, returning that part and shrinking the rest
fn take_left(area: &mut Rect, width: f32, gap: f32) -> Rect {
    let taken = Rect { width, ..*area };
    area.x += width + gap;
    area.width -= width + gap;
    taken
}

/// Splits `width` off the right of an area, returning that part and shrinking the rest
fn take_right(area: &mut Rect, width: f32, gap: f32) -> Rect {
    area.width -= width + gap;
    Rect {
        x: area.right() + gap,
        width,
        ..*area
    }
}

/// Returns the square as wide as a slot, centered in its height
fn centered_square(slot: Rect) -> Rect {
    Rect {
        y: slot.y + (slot.height - slot.width) / 2.0,
        height: slot.width,
        ..slot
    }
}

/// Moves a layout rectangle to its place inside the switcher's padding
fn place(area: Rect) -> Rect {
    area.offset(PADDING, PADDING)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(windows: usize) -> App {
        App {
            name: "App".to_string(),
            icon: None,
            windows: vec![HWND::default(); windows],
        }
    }

    #[test]
    fn an_arrangement_fits_its_space_and_selects_the_first_window() {
        let arrangement = arrange(&[app(3), app(1)], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(arrangement.width <= 1200.0 && arrangement.height <= 700.0);
        assert_eq!(arrangement.tiles.len(), 4);
        assert_eq!(arrangement.selected, 0);
        assert!(arrangement.bar().is_some());
    }

    #[test]
    fn no_windows_leave_nothing_selected() {
        let arrangement = arrange(&[], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(arrangement.selected_tile().is_none() && arrangement.bar().is_none());
    }

    #[test]
    fn selecting_a_missing_tile_changes_nothing() {
        let mut arrangement = arrange(&[app(2)], 1200.0, 700.0, Theme::Dark, 96.0);
        arrangement.select(1);
        arrangement.select(5);
        assert_eq!(arrangement.selected, 1);
    }

    #[test]
    fn header_parts_are_taken_from_both_ends() {
        let mut header = Rect::new(10.0, 0.0, 200.0, 22.0);
        let number = take_right(&mut header, 16.0, 6.0);
        let icon = take_left(&mut header, 16.0, 6.0);
        assert_eq!((number.x, number.width), (194.0, 16.0));
        assert_eq!((icon.x, icon.width), (10.0, 16.0));
        assert_eq!((header.x, header.width), (32.0, 156.0));
    }
}

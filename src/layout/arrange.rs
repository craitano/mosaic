//! Lays out the open apps' windows as tiles and describes what to draw around them

use std::rc::Rc;

use windows::Win32::Foundation::HWND;
use windows::core::GUID;

use crate::desktop::app_info::AppIcon;
use crate::desktop::desktops::{Desktop, Destination};
use crate::desktop::monitors::{MonitorIcon, Monitors};
use crate::desktop::recency;
use crate::desktop::window_list::{self, App};
use crate::desktop::window_state::WindowState;
use crate::drawing::palette::Palette;
use crate::drawing::theme::{self, Theme};
use crate::layout::shelves::{self, Group, Rect};
use crate::switcher::menu::Menu;
use crate::system::settings::Settings;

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
// How much of its size a thumbnail keeps while its tile is pressed
pub const PRESSED_SCALE: f32 = 0.96;
// Number keys can only reach the first nine groups
const NUMBERED_GROUPS: usize = 9;
const SPEAKER_SIZE: f32 = 18.0;
const SECTION_LABEL_INSET: f32 = 10.0;
// How far a section reaches above and below its groups when it is highlighted
const SECTION_MARGIN: f32 = 4.0;
// How far a highlighted section stays from the switcher's sides, which is left of its label
const SECTION_SIDE_INSET: f32 = 4.0;
const STRIP_GAP: f32 = 8.0;
const STRIP_HEIGHT: f32 = 32.0;
const STRIP_ROW_GAP: f32 = 10.0;
const SWITCH_TO: &str = "Switch to ";

pub struct Tile {
    pub window: HWND,
    pub group: usize,
    // Which desktop's section it is in, counting from the top
    pub section: usize,
    pub area: Rect,
    pub title: String,
    pub last_active: Option<String>,
    pub icon: Option<Rc<AppIcon>>,
    pub monitor: Option<MonitorIcon>,
    pub state: WindowState,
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
    Section,
    GroupName,
    GroupNumber,
    BarTitle,
}

pub struct Bar {
    pub divider: Rect,
    pub icon: Option<Icon>,
    pub title: Label,
    pub state: Option<String>,
}

/// One desktop's part of the switcher
struct Section {
    area: Rect,
    // Nothing for the current desktop
    desktop: Option<GUID>,
    // Which of the labels names it, if one does
    label: Option<usize>,
}

/// A desktop with no section of its own, shown under the groups as a place to switch to or
/// drop a dragged window on
pub struct Strip {
    pub desktop: GUID,
    pub name: String,
    pub area: Rect,
    /// Whether the desktop is known to have no windows
    pub known_empty: bool,
}

/// Somewhere a dragged window can be dropped to move it to a desktop
pub struct DropZone {
    pub desktop: GUID,
    pub area: Rect,
    /// Which of the labels names it, if one does
    pub label: Option<usize>,
    /// Whether it is a strip, not a section
    pub is_strip: bool,
}

/// A window being dragged to another desktop
pub struct Drag {
    pub tile: usize,
    pub zones: Vec<DropZone>,
    /// The zone under the pointer
    pub target: Option<usize>,
}

pub struct Arrangement {
    pub width: f32,
    pub height: f32,
    pub palette: Palette,
    pub dpi: f32,
    pub groups: Vec<Rect>,
    pub labels: Vec<Label>,
    pub icons: Vec<Icon>,
    // Where a speaker is drawn, for each group whose app is playing audio
    pub speakers: Vec<Rect>,
    pub tiles: Vec<Tile>,
    pub selected: usize,
    pub hovered: Option<usize>,
    pub pressed: bool,
    // Whether the pointer is over the hovered tile's close button
    pub close_hovered: bool,
    pub attention_strength: f32,
    pub drag: Option<Drag>,
    pub menu: Option<Menu>,
    pub strips: Vec<Strip>,
    pub hovered_strip: Option<usize>,
    sections: Vec<Section>,
    bar_area: Rect,
}

impl Arrangement {
    /// Moves the selection to a tile, if there is one at that index
    pub fn select(&mut self, index: usize) {
        if index < self.tiles.len() {
            self.selected = index;
        }
    }

    /// Records which tile the pointer is over and whether its button is held, returning whether
    /// either changed
    pub fn point_at(&mut self, tile: Option<usize>, pressed: bool) -> bool {
        let changed = (self.hovered, self.pressed) != (tile, pressed);
        self.hovered = tile;
        self.pressed = pressed;
        changed
    }

    /// Records whether the pointer is over a close button, returning whether that changed
    pub fn point_at_close(&mut self, on_close: bool) -> bool {
        let changed = self.close_hovered != on_close;
        self.close_hovered = on_close;
        changed
    }

    /// Records which strip the pointer is over, returning whether that changed
    pub fn point_at_strip(&mut self, strip: Option<usize>) -> bool {
        let changed = self.hovered_strip != strip;
        self.hovered_strip = strip;
        changed
    }

    /// Returns the strip at a point
    pub fn strip_at(&self, x: f32, y: f32) -> Option<usize> {
        let mut strips = self.strips.iter();
        strips.position(|strip| strip.area.contains_point(x, y))
    }

    /// Returns the tile the button is being held on
    pub fn pressed_tile(&self) -> Option<usize> {
        self.hovered.filter(|_| self.pressed)
    }

    /// Returns the tile at a point, or nothing if the point is between tiles
    pub fn tile_at(&self, x: f32, y: f32) -> Option<usize> {
        self.tiles
            .iter()
            .position(|tile| self.pointer_area(tile).contains_point(x, y))
    }

    /// Returns the area that reacts to the pointer for a tile: the tile itself, or its whole
    /// group when it is the group's only window
    pub fn pointer_area(&self, tile: &Tile) -> Rect {
        let windows_in_group = self.tiles.iter().filter(|other| other.group == tile.group);
        match self.groups.get(tile.group) {
            Some(&group) if windows_in_group.count() == 1 => group,
            _ => tile.area,
        }
    }

    /// Moves the selection to a window's tile, if it has one
    pub fn select_window(&mut self, window: HWND) {
        if let Some(index) = self.tiles.iter().position(|tile| tile.window == window) {
            self.selected = index;
        }
    }

    /// Returns the selected tile, or nothing if there are no windows
    pub fn selected_tile(&self) -> Option<&Tile> {
        self.tiles.get(self.selected)
    }

    /// Starts dragging a tile's window, which can then be dropped on any of the destinations
    /// but its own desktop
    pub fn start_drag(&mut self, tile: usize, destinations: Vec<Destination>) {
        let Some(own) = self.tiles.get(tile).map(|tile| tile.section) else {
            return;
        };
        let offered = destinations.into_iter().enumerate();
        let zones = offered
            .filter_map(|(index, destination)| {
                let section = self.section_of(index, &destination);
                if section == Some(own) {
                    return None;
                }
                let shown = section.and_then(|section| self.sections.get(section));
                let mut strips = self.strips.iter();
                let strip = strips.find(|strip| strip.desktop == destination.id);
                Some(DropZone {
                    desktop: destination.id,
                    area: shown
                        .map(|section| section.area)
                        .or(strip.map(|strip| strip.area))?,
                    label: shown.and_then(|section| section.label),
                    is_strip: shown.is_none(),
                })
            })
            .collect();
        self.hovered_strip = None;
        self.drag = Some(Drag {
            tile,
            zones,
            target: None,
        });
    }

    /// Records which drop zone the pointer is over while dragging, returning whether that
    /// changed
    pub fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let mut zones = drag.zones.iter();
        let target = zones.position(|zone| zone.area.contains_point(x, y));
        let changed = drag.target != target;
        drag.target = target;
        changed
    }

    /// Returns the window being dragged and the desktop it is over, if it is over one
    pub fn drop_target(&self) -> Option<(HWND, GUID)> {
        let drag = self.drag.as_ref()?;
        let zone = drag.zones.get(drag.target?)?;
        Some((self.tiles.get(drag.tile)?.window, zone.desktop))
    }

    /// Returns the destinations a tile's window could be moved to, which leaves out the desktop
    /// it is on
    pub fn destinations_for(
        &self,
        tile: usize,
        destinations: Vec<Destination>,
    ) -> Vec<Destination> {
        let Some(own) = self.tiles.get(tile).map(|tile| tile.section) else {
            return Vec::new();
        };
        let offered = destinations.into_iter().enumerate();
        offered
            .filter(|(index, destination)| self.section_of(*index, destination) != Some(own))
            .map(|(_, destination)| destination)
            .collect()
    }

    /// Returns the section showing a destination's windows, given the destination's place in
    /// the list, or nothing if it has no windows
    fn section_of(&self, index: usize, destination: &Destination) -> Option<usize> {
        // The list starts with the current desktop, whose section records no desktop
        let desktop = (index > 0).then_some(destination.id);
        self.sections
            .iter()
            .position(|section| section.desktop == desktop)
    }

    /// Lays out the bar under the groups for the selected window: a dividing line, then the
    /// app's icon and the full title. While the pointer is on a strip, the bar says what
    /// clicking it does
    pub fn bar(&self) -> Option<Bar> {
        let tile = self.selected_tile()?;
        let area = self.bar_area;
        let mut content = Rect {
            y: area.y + BAR_PADDING,
            height: area.height - BAR_PADDING,
            ..area
        };
        let divider = Rect {
            height: 1.0,
            ..area
        };
        let strip = self.hovered_strip.and_then(|strip| self.strips.get(strip));
        if let Some(strip) = strip {
            return Some(Bar {
                divider,
                icon: None,
                title: Label {
                    text: format!("{SWITCH_TO}{}", strip.name),
                    area: content,
                    style: TextStyle::BarTitle,
                },
                state: None,
            });
        }
        let icon = tile.icon.clone().map(|image| Icon {
            image,
            area: centered_square(take_left(&mut content, BAR_ICON_SIZE, BAR_ICON_GAP)),
        });
        Some(Bar {
            divider,
            icon,
            title: Label {
                text: tile.title.clone(),
                area: content,
                style: TextStyle::BarTitle,
            },
            state: tile.state.description(),
        })
    }
}

/// Arranges the apps' windows to fit in a space, in device-independent pixels, with the first
/// window selected. The desktops are the ones windows can be moved to, current one first, and
/// those with no windows shown get a strip
pub fn arrange(
    apps: &[App],
    desktops: &[Destination],
    max_width: f32,
    max_height: f32,
    theme: Theme,
    dpi: f32,
) -> Arrangement {
    let sections = sections(apps);
    let settings = Settings::load();
    let without_section = without_section(desktops, &sections);
    let strip_row = if without_section.is_empty() {
        0.0
    } else {
        STRIP_HEIGHT + STRIP_ROW_GAP
    };
    let window_counts: Vec<Vec<usize>> = sections
        .iter()
        .map(|section| section.iter().map(|app| app.windows.len()).collect())
        .collect();
    let layout = shelves::layout(
        &window_counts,
        max_width - PADDING * 2.0,
        max_height - PADDING * 2.0 - strip_row - BOTTOM_BAR_HEIGHT,
    );
    let mut palette = Palette::default_for(theme);
    if let Some(accent) = settings.accent.or_else(theme::accent_color) {
        palette.selection = accent;
    }
    let mut groups: Vec<(&Group, &App)> = layout.groups.iter().zip(apps).collect();
    // Numbers and Tab follow the groups as they read on screen, which is not always the order
    // they were last used in
    groups.sort_by(|(a, _), (b, _)| {
        let rows = a.area.y.total_cmp(&b.area.y);
        rows.then(a.area.x.total_cmp(&b.area.x))
    });
    let (mut labels, icons, speakers) = headers(&groups);
    let mut placed_sections = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let desktop = section.first().and_then(|app| app.desktop.as_ref());
        // The first section is the current desktop, which needs no label
        let label_area = index
            .checked_sub(1)
            .and_then(|label| layout.labels.get(label));
        if let Some(&area) = label_area {
            labels.push(Label {
                text: desktop
                    .map(|desktop| desktop.name.clone())
                    .unwrap_or_default(),
                area: Rect {
                    x: area.x + SECTION_LABEL_INSET,
                    width: area.width - SECTION_LABEL_INSET,
                    ..place(area)
                },
                style: TextStyle::Section,
            });
        }
        let members = groups
            .iter()
            .filter(|(_, app)| app.desktop.as_ref() == desktop);
        let bottom = members
            .map(|(group, _)| group.area.bottom())
            .fold(0.0, f32::max);
        let top = label_area.map_or(0.0, |area| area.y);
        placed_sections.push(Section {
            area: Rect::new(
                SECTION_SIDE_INSET,
                PADDING + top - SECTION_MARGIN,
                layout.width + (PADDING - SECTION_SIDE_INSET) * 2.0,
                bottom - top + SECTION_MARGIN * 2.0,
            ),
            desktop: desktop.map(Desktop::id),
            label: label_area.map(|_| labels.len() - 1),
        });
    }
    let strips_top = PADDING + layout.height + STRIP_ROW_GAP;
    let strip_row_area = Rect::new(PADDING, strips_top, layout.width, STRIP_HEIGHT);
    let bar_top = PADDING + layout.height + strip_row + BAR_GAP;
    Arrangement {
        width: layout.width + PADDING * 2.0,
        height: layout.height + PADDING * 2.0 + strip_row + BOTTOM_BAR_HEIGHT,
        palette,
        dpi,
        groups: groups.iter().map(|(group, _)| place(group.area)).collect(),
        labels,
        icons,
        speakers,
        tiles: tiles(&groups, &sections),
        selected: 0,
        hovered: None,
        pressed: false,
        close_hovered: false,
        attention_strength: 1.0,
        drag: None,
        menu: None,
        // Other desktops' windows may be left out, so their desktops are not known to be empty
        strips: strips(
            &without_section,
            strip_row_area,
            !settings.current_desktop_only,
        ),
        hovered_strip: None,
        sections: placed_sections,
        bar_area: Rect::new(PADDING, bar_top, layout.width, BOTTOM_BAR_HEIGHT - BAR_GAP),
    }
}

/// Splits apps into runs that share a desktop, which are the sections of the switcher
fn sections(apps: &[App]) -> Vec<&[App]> {
    apps.chunk_by(|a, b| a.desktop == b.desktop).collect()
}

/// Returns the desktops that none of the sections show, given the desktops with the current
/// one first
fn without_section<'a>(desktops: &'a [Destination], sections: &[&[App]]) -> Vec<&'a Destination> {
    let shown: Vec<Option<GUID>> = sections
        .iter()
        .map(|section| {
            let desktop = section.first().and_then(|app| app.desktop.as_ref());
            desktop.map(Desktop::id)
        })
        .collect();
    let listed = desktops.iter().enumerate();
    listed
        // The current desktop's section records no desktop
        .filter(|(index, desktop)| !shown.contains(&(*index > 0).then_some(desktop.id)))
        .map(|(_, desktop)| desktop)
        .collect()
}

/// Lays out a strip for each desktop, sharing a row equally
fn strips(desktops: &[&Destination], row: Rect, known_empty: bool) -> Vec<Strip> {
    let count = desktops.len() as f32;
    let width = (row.width - STRIP_GAP * (count - 1.0)) / count;
    let placed = desktops.iter().enumerate();
    placed
        .map(|(place, desktop)| Strip {
            desktop: desktop.id,
            name: desktop.name.clone(),
            area: Rect {
                x: row.x + place as f32 * (width + STRIP_GAP),
                width,
                ..row
            },
            known_empty,
        })
        .collect()
}

/// Lists every window's tile in the order the selection steps through them
fn tiles(groups: &[(&Group, &App)], sections: &[&[App]]) -> Vec<Tile> {
    let monitors = Monitors::connected();
    let mut tiles = Vec::new();
    for (index, (group, app)) in groups.iter().enumerate() {
        let sharing_desktop = |section: &&[App]| {
            let first = section.first();
            first.is_some_and(|first| first.desktop == app.desktop)
        };
        let section = sections.iter().position(sharing_desktop).unwrap_or(0);
        for (&area, &window) in group.tiles.iter().zip(&app.windows) {
            tiles.push(Tile {
                window,
                group: index,
                section,
                area: place(area),
                title: window_list::window_title(window),
                last_active: recency::last_active(window)
                    .map(|time| recency::describe(time.elapsed())),
                icon: app.icon.clone(),
                monitor: monitors.icon(window),
                state: WindowState::of(window),
            });
        }
    }
    tiles
}

/// Describes each group's header: its number and speaker at the right, then its icon and
/// app name
fn headers(groups: &[(&Group, &App)]) -> (Vec<Label>, Vec<Icon>, Vec<Rect>) {
    let (mut labels, mut icons, mut speakers) = (Vec::new(), Vec::new(), Vec::new());
    for (index, (group, app)) in groups.iter().enumerate() {
        let mut header = place(group.header);
        if index < NUMBERED_GROUPS {
            labels.push(Label {
                text: (index + 1).to_string(),
                area: centered_square(take_right(&mut header, GROUP_NUMBER_SIZE, HEADER_GAP)),
                style: TextStyle::GroupNumber,
            });
        }
        // Windows reports sound for each app, not each window, so the speaker goes on the group
        if app.playing_audio {
            let slot = take_right(&mut header, SPEAKER_SIZE, HEADER_GAP);
            speakers.push(slot);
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
    (labels, icons, speakers)
}

/// Splits `width` off the left of an area, returning that part and shrinking the rest
pub fn take_left(area: &mut Rect, width: f32, gap: f32) -> Rect {
    let taken = Rect { width, ..*area };
    area.x += width + gap;
    area.width -= width + gap;
    taken
}

/// Splits `width` off the right of an area, returning that part and shrinking the rest
pub fn take_right(area: &mut Rect, width: f32, gap: f32) -> Rect {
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
            playing_audio: false,
            desktop: None,
        }
    }

    #[test]
    fn sound_is_marked_on_the_group_however_many_windows_it_has() {
        let playing = |windows| App {
            playing_audio: true,
            ..app(windows)
        };
        let apps = [playing(1), playing(3), app(2)];
        let arrangement = arrange(&apps, &[], 1200.0, 700.0, Theme::Dark, 96.0);
        assert_eq!(arrangement.speakers.len(), 2);
    }

    #[test]
    fn an_arrangement_fits_its_space_and_selects_the_first_window() {
        let arrangement = arrange(&[app(3), app(1)], &[], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(arrangement.width <= 1200.0 && arrangement.height <= 700.0);
        assert_eq!(arrangement.tiles.len(), 4);
        assert_eq!(arrangement.selected, 0);
        assert!(arrangement.bar().is_some());
    }

    #[test]
    fn no_windows_leave_nothing_selected() {
        let arrangement = arrange(&[], &[], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(arrangement.selected_tile().is_none() && arrangement.bar().is_none());
    }

    #[test]
    fn a_point_finds_the_tile_under_it() {
        let arrangement = arrange(&[app(2), app(1)], &[], 1200.0, 700.0, Theme::Dark, 96.0);
        let second = arrangement.tiles[1].area;
        let inside = (second.x + second.width / 2.0, second.bottom() - 1.0);
        assert_eq!(arrangement.tile_at(inside.0, inside.1), Some(1));
        assert_eq!(arrangement.tile_at(second.x - 1.0, inside.1), None);
        assert_eq!(arrangement.tile_at(1.0, 1.0), None);

        let alone = arrangement.groups[1];
        assert_eq!(arrangement.tile_at(alone.x + 1.0, alone.y + 1.0), Some(2));
        let shared = arrangement.groups[0];
        assert_eq!(arrangement.tile_at(shared.x + 1.0, shared.y + 1.0), None);
    }

    #[test]
    fn pointing_reports_only_real_changes() {
        let mut arrangement = arrange(&[app(2)], &[], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(arrangement.point_at(Some(1), false));
        assert!(!arrangement.point_at(Some(1), false));
        assert_eq!(arrangement.pressed_tile(), None);
        assert!(arrangement.point_at(Some(1), true));
        assert_eq!(arrangement.pressed_tile(), Some(1));
        assert!(arrangement.point_at(None, false));
    }

    #[test]
    fn a_window_is_selected_wherever_its_tile_is() {
        let handle = |number: usize| HWND(number as *mut _);
        let mut apps = [app(2), app(1)];
        apps[0].windows = vec![handle(1), handle(2)];
        apps[1].windows = vec![handle(3)];
        let mut arrangement = arrange(&apps, &[], 1200.0, 700.0, Theme::Dark, 96.0);
        arrangement.select_window(handle(3));
        assert_eq!(arrangement.selected, 2);
        arrangement.select_window(handle(9));
        assert_eq!(arrangement.selected, 2);
    }

    #[test]
    fn groups_are_numbered_as_they_read_on_screen() {
        let handle = |number: usize| HWND(number as *mut _);
        let mut apps = [app(1), app(1), app(4), app(1)];
        for (index, app) in apps.iter_mut().enumerate() {
            app.windows = vec![handle(index); app.windows.len()];
        }
        let arrangement = arrange(&apps, &[], 1400.0, 1100.0, Theme::Dark, 96.0);
        let reads_in_order = arrangement
            .groups
            .windows(2)
            .all(|pair| pair[0].y < pair[1].y || (pair[0].y == pair[1].y && pair[0].x < pair[1].x));
        assert!(reads_in_order);
        let apps_in_order: Vec<usize> = arrangement
            .tiles
            .iter()
            .map(|tile| tile.window.0 as usize)
            .collect();
        assert_eq!(apps_in_order, [0, 1, 3, 2, 2, 2, 2]);
    }

    #[test]
    fn a_dragged_window_can_be_dropped_on_any_desktop_but_its_own() {
        let listed = |number: u128| Destination {
            id: GUID::from_u128(number),
            name: format!("Desktop {number}"),
        };
        let desktops = vec![listed(1), listed(2), listed(3)];
        let mut arrangement = arrange(&[app(2)], &desktops, 1200.0, 700.0, Theme::Dark, 96.0);
        arrangement.start_drag(0, desktops);
        let zones = &arrangement.drag.as_ref().unwrap().zones;
        let offered: Vec<GUID> = zones.iter().map(|zone| zone.desktop).collect();
        assert_eq!(offered, [2, 3].map(GUID::from_u128));
        // Neither has windows, so they are strips that share a row without overlapping
        assert!(zones.iter().all(|zone| zone.is_strip));
        assert!(zones[0].area.right() < zones[1].area.x);
        assert!(zones[1].area.right() <= arrangement.width);

        let second = zones[1].area;
        assert_eq!(arrangement.drop_target(), None);
        assert!(arrangement.drag_to(second.x + 1.0, second.y + 1.0));
        assert!(!arrangement.drag_to(second.x + 2.0, second.y + 1.0));
        let dropped = arrangement.drop_target().map(|(_, desktop)| desktop);
        assert_eq!(dropped, Some(GUID::from_u128(3)));
        assert!(arrangement.drag_to(1.0, 1.0));
        assert_eq!(arrangement.drop_target(), None);
    }

    #[test]
    fn desktops_without_windows_get_strips_between_the_groups_and_the_bar() {
        let listed = |number: u128| Destination {
            id: GUID::from_u128(number),
            name: format!("Desktop {number}"),
        };
        let plain = arrange(&[app(2)], &[listed(1)], 1200.0, 700.0, Theme::Dark, 96.0);
        assert!(plain.strips.is_empty());

        let desktops = [listed(1), listed(2), listed(3)];
        let mut arrangement = arrange(&[app(2)], &desktops, 1200.0, 700.0, Theme::Dark, 96.0);
        let shown: Vec<GUID> = arrangement
            .strips
            .iter()
            .map(|strip| strip.desktop)
            .collect();
        assert_eq!(shown, [2, 3].map(GUID::from_u128));
        assert!(arrangement.height > plain.height && arrangement.height <= 700.0);
        let strip = arrangement.strips[1].area;
        assert!(
            arrangement
                .groups
                .iter()
                .all(|group| group.bottom() < strip.y)
        );
        assert!(strip.bottom() < arrangement.bar().unwrap().divider.y);

        assert_eq!(arrangement.strip_at(strip.x + 1.0, strip.y + 1.0), Some(1));
        assert_eq!(arrangement.strip_at(1.0, 1.0), None);
        assert!(arrangement.point_at_strip(Some(1)));
        assert!(!arrangement.point_at_strip(Some(1)));
        assert_eq!(arrangement.bar().unwrap().title.text, "Switch to Desktop 3");
    }

    #[test]
    fn a_window_is_not_offered_the_desktop_it_is_on() {
        let listed = |number: u128| Destination {
            id: GUID::from_u128(number),
            name: String::new(),
        };
        let arrangement = arrange(&[app(1)], &[], 1200.0, 700.0, Theme::Dark, 96.0);
        let offered = arrangement.destinations_for(0, vec![listed(1), listed(2)]);
        assert_eq!(offered, [listed(2)]);
        assert!(arrangement.destinations_for(5, vec![listed(1)]).is_empty());
    }

    #[test]
    fn selecting_a_missing_tile_changes_nothing() {
        let mut arrangement = arrange(&[app(2)], &[], 1200.0, 700.0, Theme::Dark, 96.0);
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

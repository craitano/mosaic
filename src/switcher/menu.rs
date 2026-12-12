//! Lays out the menu that opens when a window's tile is right-clicked

use windows::core::GUID;

use crate::desktop::desktops::Destination;
use crate::layout::shelves::Rect;

const WIDTH: f32 = 200.0;
const PADDING: f32 = 4.0;
const HEADING_HEIGHT: f32 = 24.0;
const ITEM_HEIGHT: f32 = 32.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
pub const HEADING: &str = "Move to";
const NEW_DESKTOP: &str = "New desktop";
const CLOSE: &str = "Close window";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    MoveTo(GUID),
    MoveToNew,
    Close,
}

pub struct Item {
    pub label: String,
    pub area: Rect,
    pub action: Action,
}

pub struct Menu {
    /// The tile whose window the menu acts on
    pub tile: usize,
    pub area: Rect,
    /// Where the heading over the desktops goes, if the window can be moved
    pub heading: Option<Rect>,
    pub items: Vec<Item>,
    /// Where the line between moving and closing goes, if the window can be both
    pub separator: Option<Rect>,
    pub hovered: Option<usize>,
}

impl Menu {
    /// Lays out a menu for a tile with its corner at a point, moved as needed to stay inside a
    /// space of the given size, or returns nothing if there would be nothing in it
    pub fn new(
        tile: usize,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
        destinations: Vec<Destination>,
        can_move: bool,
        can_close: bool,
    ) -> Option<Self> {
        if !can_move && !can_close {
            return None;
        }
        // A window that can be moved can always go to a new desktop
        let destinations = if can_move { destinations } else { Vec::new() };
        let mut content = PADDING * 2.0;
        if can_move {
            content += HEADING_HEIGHT + (destinations.len() + 1) as f32 * ITEM_HEIGHT;
        }
        if can_close {
            content += ITEM_HEIGHT;
        }
        if can_move && can_close {
            content += SEPARATOR_HEIGHT;
        }
        let area = Rect::new(
            x.min(width - WIDTH).max(0.0),
            y.min(height - content).max(0.0),
            WIDTH,
            content,
        );

        let mut row = Rect::new(
            area.x + PADDING,
            area.y + PADDING,
            WIDTH - PADDING * 2.0,
            0.0,
        );
        let mut take = |height: f32| {
            let taken = Rect { height, ..row };
            row.y += height;
            taken
        };
        let heading = can_move.then(|| take(HEADING_HEIGHT));
        let mut items: Vec<Item> = destinations
            .into_iter()
            .map(|destination| Item {
                label: destination.name,
                area: take(ITEM_HEIGHT),
                action: Action::MoveTo(destination.id),
            })
            .collect();
        if can_move {
            items.push(Item {
                label: NEW_DESKTOP.to_string(),
                area: take(ITEM_HEIGHT),
                action: Action::MoveToNew,
            });
        }
        let separator = (can_move && can_close).then(|| take(SEPARATOR_HEIGHT));
        if can_close {
            items.push(Item {
                label: CLOSE.to_string(),
                area: take(ITEM_HEIGHT),
                action: Action::Close,
            });
        }
        Some(Self {
            tile,
            area,
            heading,
            items,
            separator,
            hovered: None,
        })
    }

    /// Returns what the item at a point does, or nothing if the point is not on an item
    pub fn action_at(&self, x: f32, y: f32) -> Option<Action> {
        self.item_at(x, y).map(|item| self.items[item].action)
    }

    /// Records which item the pointer is over, returning whether that changed
    pub fn point_at(&mut self, x: f32, y: f32) -> bool {
        let item = self.item_at(x, y);
        let changed = self.hovered != item;
        self.hovered = item;
        changed
    }

    /// Returns the item at a point
    fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        self.items
            .iter()
            .position(|item| item.area.contains_point(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destinations(count: u128) -> Vec<Destination> {
        (1..=count)
            .map(|number| Destination {
                id: GUID::from_u128(number),
                name: format!("Desktop {number}"),
            })
            .collect()
    }

    #[test]
    fn desktops_come_first_and_closing_last() {
        let menu = Menu::new(0, (10.0, 10.0), (800.0, 600.0), destinations(2), true, true).unwrap();
        let actions: Vec<Action> = menu.items.iter().map(|item| item.action).collect();
        let [first, second] = [1, 2].map(|number| Action::MoveTo(GUID::from_u128(number)));
        assert_eq!(actions, [first, second, Action::MoveToNew, Action::Close]);
        assert!(menu.heading.is_some() && menu.separator.is_some());
        let last = menu.items.last().unwrap().area;
        assert!(last.bottom() <= menu.area.bottom());
    }

    #[test]
    fn a_menu_stays_inside_its_space() {
        let menu = Menu::new(
            0,
            (790.0, 590.0),
            (800.0, 600.0),
            destinations(3),
            true,
            true,
        )
        .unwrap();
        assert!(menu.area.right() <= 800.0 && menu.area.bottom() <= 600.0);
        assert!(menu.area.x >= 0.0 && menu.area.y >= 0.0);
    }

    #[test]
    fn a_window_that_can_only_be_closed_gets_no_heading_or_line() {
        let menu = Menu::new(0, (0.0, 0.0), (800.0, 600.0), Vec::new(), false, true).unwrap();
        assert!(menu.heading.is_none() && menu.separator.is_none());
        assert_eq!(menu.items.len(), 1);
    }

    #[test]
    fn a_window_alone_on_the_only_desktop_can_still_go_to_a_new_one() {
        let menu = Menu::new(0, (0.0, 0.0), (800.0, 600.0), Vec::new(), true, false).unwrap();
        let actions: Vec<Action> = menu.items.iter().map(|item| item.action).collect();
        assert_eq!(actions, [Action::MoveToNew]);
        assert!(menu.heading.is_some() && menu.separator.is_none());
    }

    #[test]
    fn a_window_that_can_be_neither_moved_nor_closed_gets_no_menu() {
        assert!(Menu::new(0, (0.0, 0.0), (800.0, 600.0), Vec::new(), false, false).is_none());
    }

    #[test]
    fn pointing_finds_the_item_and_reports_changes() {
        let mut menu =
            Menu::new(0, (0.0, 0.0), (800.0, 600.0), destinations(1), true, true).unwrap();
        let close = menu.items[2].area;
        let inside = (close.x + 5.0, close.y + 5.0);
        assert_eq!(menu.action_at(inside.0, inside.1), Some(Action::Close));
        assert!(menu.point_at(inside.0, inside.1));
        assert!(!menu.point_at(inside.0, inside.1));
        assert_eq!(menu.action_at(700.0, 500.0), None);
    }
}

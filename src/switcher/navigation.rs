//! Decides which tile a key moves the selection to

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_1, VK_9, VK_DOWN, VK_LEFT, VK_Q, VK_RIGHT, VK_TAB, VK_UP,
};

use crate::layout::arrange::Tile;
use crate::layout::shelves::Rect;

// How much being off to the side counts against a tile when an arrow key picks the next one
const SIDEWAYS_WEIGHT: f32 = 3.0;

#[derive(Clone, Copy)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Returns the tile a key moves the selection to, or nothing if the key leaves it where it is
pub fn target(tiles: &[Tile], selected: usize, key: VIRTUAL_KEY, shift: bool) -> Option<usize> {
    match key {
        VK_TAB => step(tiles.len(), selected, shift),
        VK_Q => next_group_start(tiles, selected),
        VK_LEFT => neighbor(tiles, selected, Direction::Left),
        VK_RIGHT => neighbor(tiles, selected, Direction::Right),
        VK_UP => neighbor(tiles, selected, Direction::Up),
        VK_DOWN => neighbor(tiles, selected, Direction::Down),
        VIRTUAL_KEY(digit) if (VK_1.0..=VK_9.0).contains(&digit) => {
            group_start(tiles, usize::from(digit - VK_1.0))
        }
        _ => None,
    }
}

/// Returns the tile after the selected one, or before it when going backward, wrapping around
pub fn step(count: usize, selected: usize, backward: bool) -> Option<usize> {
    let step = if backward { count.checked_sub(1)? } else { 1 };
    (count > 0).then(|| (selected + step) % count)
}

/// Returns the first tile of a group
fn group_start(tiles: &[Tile], group: usize) -> Option<usize> {
    tiles.iter().position(|tile| tile.group == group)
}

/// Returns the first tile of the group after the selected one, wrapping to the first group
fn next_group_start(tiles: &[Tile], selected: usize) -> Option<usize> {
    let group = tiles.get(selected)?.group;
    group_start(tiles, group + 1).or_else(|| group_start(tiles, 0))
}

/// Returns the nearest tile in a direction, favoring tiles in line with the selected one
fn neighbor(tiles: &[Tile], selected: usize, direction: Direction) -> Option<usize> {
    let (from_x, from_y) = center(tiles.get(selected)?.area);
    let candidates = tiles.iter().enumerate().filter_map(|(index, tile)| {
        let (x, y) = center(tile.area);
        let (ahead, sideways) = match direction {
            Direction::Left => (from_x - x, y - from_y),
            Direction::Right => (x - from_x, y - from_y),
            Direction::Up => (from_y - y, x - from_x),
            Direction::Down => (y - from_y, x - from_x),
        };
        (ahead > 0.5).then(|| (index, ahead + sideways.abs() * SIDEWAYS_WEIGHT))
    });
    candidates
        .min_by(|(_, nearer), (_, farther)| nearer.total_cmp(farther))
        .map(|(index, _)| index)
}

/// Returns the middle point of a rectangle
fn center(area: Rect) -> (f32, f32) {
    (area.x + area.width / 2.0, area.y + area.height / 2.0)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_3, VK_6, VK_A};

    use super::*;

    fn tile(group: usize, x: f32, y: f32) -> Tile {
        Tile {
            window: HWND::default(),
            group,
            section: 0,
            area: Rect::new(x, y, 100.0, 80.0),
            title: String::new(),
            last_active: None,
            icon: None,
            monitor: None,
            state: Default::default(),
        }
    }

    // Two windows side by side in group 0, one below them in group 1, one to the right in group 2
    fn sample_tiles() -> Vec<Tile> {
        vec![
            tile(0, 0.0, 0.0),
            tile(0, 110.0, 0.0),
            tile(1, 0.0, 120.0),
            tile(2, 240.0, 0.0),
        ]
    }

    #[test]
    fn stepping_wraps_around_at_both_ends() {
        assert_eq!(step(4, 3, false), Some(0));
        assert_eq!(step(4, 0, true), Some(3));
        assert_eq!(step(4, 1, false), Some(2));
        assert_eq!(step(0, 0, false), None);
        assert_eq!(step(0, 0, true), None);
    }

    #[test]
    fn the_next_group_starts_at_its_first_tile_and_wraps() {
        let tiles = sample_tiles();
        assert_eq!(next_group_start(&tiles, 1), Some(2));
        assert_eq!(next_group_start(&tiles, 3), Some(0));
    }

    #[test]
    fn a_number_jumps_to_its_group_only_if_the_group_exists() {
        let tiles = sample_tiles();
        assert_eq!(target(&tiles, 0, VK_3, false), Some(3));
        assert_eq!(target(&tiles, 0, VK_6, false), None);
    }

    #[test]
    fn keys_map_to_their_moves() {
        let tiles = sample_tiles();
        assert_eq!(target(&tiles, 0, VK_TAB, false), Some(1));
        assert_eq!(target(&tiles, 0, VK_TAB, true), Some(3));
        assert_eq!(target(&tiles, 0, VK_Q, false), Some(2));
        assert_eq!(target(&tiles, 0, VK_DOWN, false), Some(2));
        assert_eq!(target(&tiles, 0, VK_A, false), None);
    }

    #[test]
    fn arrows_move_to_the_nearest_tile_in_line() {
        let tiles = sample_tiles();
        assert_eq!(neighbor(&tiles, 0, Direction::Right), Some(1));
        assert_eq!(neighbor(&tiles, 1, Direction::Right), Some(3));
        assert_eq!(neighbor(&tiles, 3, Direction::Left), Some(1));
        assert_eq!(neighbor(&tiles, 0, Direction::Down), Some(2));
        assert_eq!(neighbor(&tiles, 2, Direction::Up), Some(0));
    }

    #[test]
    fn arrows_stop_at_the_edges() {
        let tiles = sample_tiles();
        assert_eq!(neighbor(&tiles, 0, Direction::Left), None);
        assert_eq!(neighbor(&tiles, 0, Direction::Up), None);
        assert_eq!(neighbor(&tiles, 3, Direction::Right), None);
    }
}

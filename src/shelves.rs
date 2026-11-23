//! Arranges app groups as Shelves: rectangles side by side in rows, sized to fit on one screen
//!
//! Short groups stack beside tall ones, and the arrangement that wastes the least space in a
//! landscape block wins
//!
//! Sizes are in device-independent pixels, so the caller scales them for the monitor

use std::ops::ControlFlow;

const TILE_GAP: f32 = 2.0;
// The space between a tile's edge and its thumbnail, where the hover color shows
const TILE_PADDING: f32 = 6.0;
const GROUP_PADDING: f32 = 4.0;
const HEADER_HEIGHT: f32 = 22.0;
const GROUP_GAP: f32 = 8.0;
const MIN_TILE_WIDTH: u16 = 84;
const MAX_TILE_WIDTH: u16 = 400;
const TILE_WIDTH_STEP: usize = 2;
const MAX_ROWS_PER_GROUP: usize = 6;
const THUMBNAIL_ASPECT: f32 = 1.6;
// The whole arrangement aims for this width-to-height shape
const PREFERRED_ASPECT: f32 = 16.0 / 9.0;
// How much a poor shape counts against a layout compared with empty space
const SHAPE_WEIGHT: f32 = 0.25;
// How much strip-shaped groups count against a layout
const GROUP_SHAPE_WEIGHT: f32 = 0.2;
const MAX_STACKED_GROUPS: usize = 4;
// Larger gaps are left alone so a short group is not stretched into a tall empty box
const MAX_STRETCH: f32 = 80.0;
const WIDE_CAPTION_MIN_WIDTH: f32 = 130.0;
const WIDE_CAPTION_HEIGHT: f32 = 24.0;
const NARROW_CAPTION_HEIGHT: f32 = 16.0;

/// A rectangle positioned relative to the top-left corner of the layout
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the x coordinate of the right edge
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Returns the y coordinate of the bottom edge
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Returns whether a point is inside the rectangle
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    /// Returns the rectangle resized to a fraction of its size around the same center
    pub fn scaled(self, factor: f32) -> Self {
        let (width, height) = (self.width * factor, self.height * factor);
        Self::new(
            self.x + (self.width - width) / 2.0,
            self.y + (self.height - height) / 2.0,
            width,
            height,
        )
    }

    /// Returns the rectangle with every edge moved outward by `amount`, or inward if negative
    pub fn grown(self, amount: f32) -> Self {
        let grown = amount * 2.0;
        Self::new(
            self.x - amount,
            self.y - amount,
            self.width + grown,
            self.height + grown,
        )
    }

    /// Returns the rectangle moved right by `x` and down by `y`
    pub fn offset(self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            ..self
        }
    }
}

/// Where one app group and its windows go
#[derive(Debug, PartialEq)]
pub struct Group {
    pub area: Rect,
    pub header: Rect,
    pub tiles: Vec<Rect>,
}

/// The placement of every group, with the overall size it needs
#[derive(Debug, PartialEq)]
pub struct Layout {
    pub groups: Vec<Group>,
    pub width: f32,
    pub height: f32,
    pub tile_width: f32,
    /// Whether even the smallest tiles were too tall for the space
    pub overflows: bool,
}

/// One way of folding groups into rows and wrapping them into stacks and shelves
#[derive(Clone, Copy)]
struct Wrapping {
    rows: usize,
    shelf_width: f32,
    stack_height: f32,
}

/// The room a layout may take, and how far groups may fold
#[derive(Clone, Copy)]
struct Space {
    max_width: f32,
    max_height: f32,
    max_rows: usize,
}

/// Places groups with these window counts, using the largest tiles that fit in the space
pub fn layout(window_counts: &[usize], max_width: f32, max_height: f32) -> Layout {
    let tile_widths: Vec<f32> = (MIN_TILE_WIDTH..=MAX_TILE_WIDTH)
        .step_by(TILE_WIDTH_STEP)
        .map(f32::from)
        .collect();
    let space = Space {
        max_width,
        max_height,
        max_rows: MAX_ROWS_PER_GROUP,
    };
    // Assumes smaller tiles fit wherever larger ones do, so a binary search finds the largest
    let fitting = tile_widths.partition_point(|&tile_width| fits(window_counts, tile_width, space));
    if let Some(layout) = fitting
        .checked_sub(1)
        .and_then(|largest| arrange(window_counts, tile_widths[largest], space))
    {
        return layout;
    }

    // Too many windows for the space, so the smallest tiles run taller than it
    let unlimited = Space {
        max_width,
        max_height: f32::INFINITY,
        max_rows: window_counts.iter().copied().max().unwrap_or(1),
    };
    let fallback = arrange(window_counts, f32::from(MIN_TILE_WIDTH), unlimited);
    Layout {
        overflows: true,
        ..fallback.unwrap_or(Layout {
            groups: Vec::new(),
            width: 0.0,
            height: 0.0,
            tile_width: f32::from(MIN_TILE_WIDTH),
            overflows: true,
        })
    }
}

/// Returns whether any wrapping fits the space at one tile size
fn fits(window_counts: &[usize], tile_width: f32, space: Space) -> bool {
    for_each_fit(window_counts, tile_width, space, |_, _, _| {
        ControlFlow::Break(())
    })
    .is_break()
}

/// Places the groups using the best-rated wrapping that fits at one tile size
fn arrange(window_counts: &[usize], tile_width: f32, space: Space) -> Option<Layout> {
    // Sizes are compared first so tiles are only placed for the layout that wins
    let mut best: Option<(f32, Wrapping, (f32, f32))> = None;
    let _ = for_each_fit(window_counts, tile_width, space, |wrapping, size, sizes| {
        let rating = rating(size, sizes);
        if best.is_none_or(|(lowest, _, _)| rating < lowest) {
            best = Some((rating, wrapping, size));
        }
        ControlFlow::Continue(())
    });
    let (_, wrapping, (width, height)) = best?;

    let sizes = group_sizes(window_counts, wrapping.rows, tile_width);
    let mut areas = Vec::with_capacity(window_counts.len());
    walk_shelves(&sizes, wrapping, &mut Vec::new(), |area, shelf_top| {
        areas.push((area, shelf_top));
    });
    align_bottoms(&mut areas);
    let groups = areas
        .iter()
        .zip(window_counts)
        .map(|(&(area, _), &count)| {
            let columns = count.div_ceil(wrapping.rows).max(1);
            place_group(count, columns, area, tile_width)
        })
        .collect();
    Some(Layout {
        groups,
        width,
        height,
        tile_width,
        overflows: false,
    })
}

/// Stretches the last group of each stack down to the bottom of its shelf when the gap is
/// small, so neighboring groups end on the same line
fn align_bottoms(areas: &mut [(Rect, f32)]) {
    for index in 0..areas.len() {
        let (area, shelf_top) = areas[index];
        let shelf = areas.iter().filter(|(_, top)| *top == shelf_top);
        let ends_stack = !shelf
            .clone()
            .any(|(other, _)| other.x == area.x && other.y > area.y);
        if !ends_stack {
            continue;
        }
        let shelf_bottom = shelf.map(|(area, _)| area.bottom()).fold(0.0, f32::max);
        let gap = shelf_bottom - area.bottom();
        if gap <= MAX_STRETCH {
            areas[index].0.height += gap;
        }
    }
}

/// Rates a layout, where lower is better: less empty space, an overall shape closer to the
/// preferred one, and groups that are blocks rather than strips
fn rating((width, height): (f32, f32), group_sizes: &[(f32, f32)]) -> f32 {
    let used_area: f32 = group_sizes
        .iter()
        .map(|(width, height)| width * height)
        .sum();
    let empty_share = 1.0 - used_area / (width * height);
    let shape_distance = (width / height / PREFERRED_ASPECT).ln().abs();
    let group_stretch: f32 = group_sizes
        .iter()
        .map(|(width, height)| (width / height).ln().abs())
        .sum();
    let average_group_stretch = group_stretch / group_sizes.len().max(1) as f32;
    empty_share + SHAPE_WEIGHT * shape_distance + GROUP_SHAPE_WEIGHT * average_group_stretch
}

/// Calls `visit` with each wrapping that fits the space at one tile size, along with the size
/// it takes and the sizes of its groups, until `visit` asks to stop
fn for_each_fit(
    window_counts: &[usize],
    tile_width: f32,
    space: Space,
    mut visit: impl FnMut(Wrapping, (f32, f32), &[(f32, f32)]) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let largest_group = window_counts.iter().copied().max().unwrap_or(1);
    let mut stacks = Vec::new();
    // More rows than the largest group has windows would repeat the same layouts
    for rows in 1..=space.max_rows.min(largest_group).max(1) {
        let sizes = group_sizes(window_counts, rows, tile_width);
        for shelf_width in shelf_widths(&sizes, space.max_width) {
            for stack_height in stack_heights(&sizes) {
                let wrapping = Wrapping {
                    rows,
                    shelf_width,
                    stack_height,
                };
                match walk_shelves(&sizes, wrapping, &mut stacks, |_, _| {}) {
                    Some(size) if size.1 <= space.max_height => {
                        visit(wrapping, size, &sizes)?;
                    }
                    _ => {}
                }
            }
        }
    }
    ControlFlow::Continue(())
}

/// Returns each group's width and height when groups fold into at most `rows` rows
fn group_sizes(window_counts: &[usize], rows: usize, tile_width: f32) -> Vec<(f32, f32)> {
    window_counts
        .iter()
        .map(|&count| group_size(count, count.div_ceil(rows).max(1), tile_width))
        .collect()
}

/// Returns the shelf widths worth trying: the full space, and each width that ends the first
/// shelf exactly after one of the groups
fn shelf_widths(group_sizes: &[(f32, f32)], max_width: f32) -> Vec<f32> {
    let mut widths = vec![max_width];
    let mut right = -GROUP_GAP;
    for (width, _) in group_sizes {
        right += GROUP_GAP + width;
        if right >= max_width {
            break;
        }
        widths.push(right);
    }
    widths
}

/// Returns the stack heights worth trying: no stacking, the tallest group, and a few of the
/// shortest groups on top of each other
fn stack_heights(group_sizes: &[(f32, f32)]) -> Vec<f32> {
    let heights = group_sizes.iter().map(|size| size.1);
    let tallest = heights.clone().fold(0.0, f32::max);
    let shortest = heights.fold(f32::INFINITY, f32::min);
    let mut limits = vec![0.0, tallest];
    limits.extend((2..=MAX_STACKED_GROUPS).map(|count| spread(count, shortest, GROUP_GAP)));
    limits
}

/// A column of groups on a shelf, one above the other
struct Stack {
    left: f32,
    width: f32,
    height: f32,
}

/// Visits each group's rectangle in order, along with the top of its shelf, and returns the
/// size the groups take together, or nothing if a group is wider than a shelf
///
/// A group goes under the first stack on the shelf with room for it, then into a new stack to
/// the right, then onto a new shelf below. `stacks` is working space, passed in so that trying
/// many wrappings reuses one list
fn walk_shelves(
    group_sizes: &[(f32, f32)],
    wrapping: Wrapping,
    stacks: &mut Vec<Stack>,
    mut visit: impl FnMut(Rect, f32),
) -> Option<(f32, f32)> {
    stacks.clear();
    let (mut shelf_top, mut shelf_height, mut total_width) = (0.0, 0.0_f32, 0.0_f32);
    for &(width, height) in group_sizes {
        if width > wrapping.shelf_width {
            return None;
        }

        // Only the last stack may widen, because widening another would push its neighbors
        let last = stacks.len().saturating_sub(1);
        let open = stacks.iter().enumerate().position(|(index, stack)| {
            let fits_width = width <= stack.width
                || (index == last && stack.left + width <= wrapping.shelf_width);
            fits_width && stack.height + GROUP_GAP + height <= wrapping.stack_height
        });
        let index = open.unwrap_or_else(|| {
            let mut left = stacks
                .last()
                .map_or(0.0, |stack| stack.left + stack.width + GROUP_GAP);
            if left > 0.0 && left + width > wrapping.shelf_width {
                shelf_top += shelf_height + GROUP_GAP;
                shelf_height = 0.0;
                stacks.clear();
                left = 0.0;
            }
            stacks.push(Stack {
                left,
                width: 0.0,
                height: 0.0,
            });
            stacks.len() - 1
        });

        let stack = &mut stacks[index];
        let top_in_shelf = if stack.height > 0.0 {
            stack.height + GROUP_GAP
        } else {
            0.0
        };
        let area = Rect::new(stack.left, shelf_top + top_in_shelf, width, height);
        visit(area, shelf_top);
        stack.width = stack.width.max(width);
        stack.height = top_in_shelf + height;
        shelf_height = shelf_height.max(stack.height);
        total_width = total_width.max(area.right());
    }
    Some((total_width, shelf_top + shelf_height))
}

/// Returns the width and height of a group with `count` windows in `columns` columns
fn group_size(count: usize, columns: usize, tile_width: f32) -> (f32, f32) {
    let rows = count.div_ceil(columns).max(1);
    let width = GROUP_PADDING * 2.0 + spread(columns, tile_width, TILE_GAP);
    let height =
        GROUP_PADDING * 2.0 + HEADER_HEIGHT + spread(rows, tile_height(tile_width), TILE_GAP);
    (width, height)
}

/// Returns the length of `count` items of one size separated by gaps
fn spread(count: usize, size: f32, gap: f32) -> f32 {
    count as f32 * size + (count as f32 - 1.0) * gap
}

/// Places one group's header and tiles inside its rectangle, spreading the rows of tiles
/// apart if the rectangle was stretched taller than the group needs
fn place_group(count: usize, columns: usize, area: Rect, tile_width: f32) -> Group {
    let tile_height = tile_height(tile_width);
    let rows = count.div_ceil(columns).max(1);
    let spare_height = area.height - group_size(count, columns, tile_width).1;
    let row_gap = TILE_GAP + spare_height / (rows as f32 - 1.0).max(1.0);
    let (left, top) = (area.x + GROUP_PADDING, area.y + GROUP_PADDING);
    let tiles = (0..count)
        .map(|index| {
            let x = left + (index % columns) as f32 * (tile_width + TILE_GAP);
            let y = top + HEADER_HEIGHT + (index / columns) as f32 * (tile_height + row_gap);
            Rect::new(x, y, tile_width, tile_height)
        })
        .collect();
    // The header lines up with the captions and thumbnails inside the tiles
    let header_width = area.width - (GROUP_PADDING + TILE_PADDING) * 2.0;
    Group {
        area,
        header: Rect::new(left + TILE_PADDING, top, header_width, HEADER_HEIGHT),
        tiles,
    }
}

/// Returns the part of a tile below its caption and inside its padding, where the thumbnail goes
pub fn thumbnail_area(tile: Rect) -> Rect {
    let caption = caption_height(tile.width);
    Rect::new(
        tile.x + TILE_PADDING,
        tile.y + caption,
        tile.width - TILE_PADDING * 2.0,
        tile.height - caption - TILE_PADDING,
    )
}

/// Returns the strip above a tile's thumbnail, or nothing if the tile is too narrow for text
pub fn caption_area(tile: Rect) -> Option<Rect> {
    (tile.width >= WIDE_CAPTION_MIN_WIDTH)
        .then(|| Rect {
            height: caption_height(tile.width),
            ..thumbnail_area(tile)
        })
        .map(|caption| Rect {
            y: tile.y,
            ..caption
        })
}

/// Returns the height of a tile: its caption, a landscape thumbnail and the padding below it
fn tile_height(tile_width: f32) -> f32 {
    let thumbnail_height = ((tile_width - TILE_PADDING * 2.0) / THUMBNAIL_ASPECT).round();
    caption_height(tile_width) + thumbnail_height + TILE_PADDING
}

/// Returns the height of the caption above a thumbnail, which is taller on roomy tiles
fn caption_height(tile_width: f32) -> f32 {
    if tile_width >= WIDE_CAPTION_MIN_WIDTH {
        WIDE_CAPTION_HEIGHT
    } else {
        NARROW_CAPTION_HEIGHT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Work areas from the mock-ups, in device-independent pixels
    const MONITORS: [(&str, f32, f32); 6] = [
        ("laptop", 1440.0, 852.0),
        ("ultrawide", 3440.0, 1392.0),
        ("4K at 150%", 2560.0, 1392.0),
        ("portrait", 1440.0, 2512.0),
        ("narrow portrait", 1080.0, 1872.0),
        ("small laptop", 1366.0, 720.0),
    ];

    /// Returns the space the mock-ups leave for groups on a monitor
    fn space(work_width: f32, work_height: f32) -> (f32, f32) {
        (
            (work_width * 0.92).floor() - 20.0,
            (work_height * 0.88).floor() - 74.0,
        )
    }

    /// Splits windows among apps the way a busy desktop might
    fn window_counts(windows: usize) -> Vec<usize> {
        let pattern = [3, 1, 2, 1, 4, 1, 1, 2, 6, 1];
        let mut counts = Vec::new();
        let mut left = windows;
        for &size in pattern.iter().cycle() {
            if left == 0 {
                break;
            }
            let size = size.min(left);
            counts.push(size);
            left -= size;
        }
        counts
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    fn contains(outer: &Rect, inner: &Rect) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom()
    }

    #[test]
    fn a_caption_sits_above_the_thumbnail_on_roomy_tiles_only() {
        let roomy = Rect::new(10.0, 20.0, 200.0, 145.0);
        let (caption, thumbnail) = (caption_area(roomy).unwrap(), thumbnail_area(roomy));
        assert_eq!(caption.bottom(), thumbnail.y);
        assert_eq!((caption.x, caption.width), (thumbnail.x, thumbnail.width));
        assert!(contains(&roomy, &caption) && contains(&roomy, &thumbnail));
        assert!(thumbnail.x > roomy.x && thumbnail.bottom() < roomy.bottom());

        let narrow = Rect {
            width: 100.0,
            ..roomy
        };
        assert_eq!(caption_area(narrow), None);
    }

    #[test]
    fn no_windows_make_an_empty_layout() {
        let layout = layout(&[], 1000.0, 600.0);
        assert!(layout.groups.is_empty());
        assert_eq!((layout.width, layout.height), (0.0, 0.0));
    }

    #[test]
    fn a_single_window_gets_the_largest_tile() {
        let layout = layout(&[1], 1000.0, 600.0);
        assert_eq!(layout.tile_width, f32::from(MAX_TILE_WIDTH));
        assert_eq!(layout.groups[0].tiles.len(), 1);
    }

    #[test]
    fn a_large_group_wraps_into_rows_inside_its_rectangle() {
        let layout = layout(&[12], 1000.0, 600.0);
        let group = &layout.groups[0];
        let rows = group.tiles.iter().map(|tile| tile.y.to_bits());
        assert!(rows.collect::<std::collections::HashSet<_>>().len() > 1);
        assert!(group.tiles.iter().all(|tile| contains(&group.area, tile)));
    }

    #[test]
    fn short_groups_stack_beside_a_tall_one_instead_of_leaving_gaps() {
        let layout = layout(&[4, 1, 1, 1, 1], 3145.0, 1150.0);
        let used: f32 = layout
            .groups
            .iter()
            .map(|group| group.area.width * group.area.height)
            .sum();
        assert_eq!(layout.tile_width, f32::from(MAX_TILE_WIDTH));
        assert!(layout.width > layout.height);
        assert!(used / (layout.width * layout.height) > 0.9);
        assert_eq!(layout.groups[1].area.x, layout.groups[2].area.x);
        assert!(layout.groups[2].area.y > layout.groups[1].area.y);
    }

    #[test]
    fn a_two_row_group_lines_up_with_the_groups_stacked_beside_it() {
        let layout = layout(&[4, 1, 1, 1, 1], 3145.0, 1150.0);
        let (folded, lower) = (&layout.groups[0], &layout.groups[2]);
        assert_eq!(folded.area.bottom(), lower.area.bottom());
        assert_eq!(folded.tiles[2].y, lower.tiles[0].y);
    }

    #[test]
    fn a_much_shorter_group_is_not_stretched() {
        let layout = layout(&[9, 1], 3145.0, 1150.0);
        let (tall, short) = (&layout.groups[0], &layout.groups[1]);
        assert_eq!(tall.area.y, short.area.y);
        assert!(short.area.height < tall.area.height / 2.0);
    }

    #[test]
    fn the_same_groups_take_the_same_space_in_any_order() {
        let orders = [
            [4, 1, 1, 1, 1],
            [1, 4, 1, 1, 1],
            [1, 1, 4, 1, 1],
            [1, 1, 1, 4, 1],
            [1, 1, 1, 1, 4],
        ];
        for (max_width, max_height) in [(3124.0, 1173.0), (1726.0, 856.0)] {
            let first = layout(&orders[0], max_width, max_height);
            for order in &orders[1..] {
                let other = layout(order, max_width, max_height);
                assert_eq!(other.tile_width, first.tile_width, "{order:?}");
                assert_eq!(
                    (other.width, other.height),
                    (first.width, first.height),
                    "{order:?}"
                );
            }
        }
    }

    #[test]
    fn a_short_group_fills_the_gap_beside_an_earlier_one() {
        let layout = layout(&[1, 4, 1], 3124.0, 1173.0);
        let (first, tall, last) = (&layout.groups[0], &layout.groups[1], &layout.groups[2]);
        assert_eq!(last.area.x, first.area.x);
        assert!(last.area.y > first.area.y);
        assert!(tall.area.x > first.area.x);
    }

    #[test]
    fn more_space_never_shrinks_tiles() {
        let counts = window_counts(18);
        let small = layout(&counts, 1200.0, 700.0);
        let large = layout(&counts, 2400.0, 1400.0);
        assert!(large.tile_width >= small.tile_width);
    }

    #[test]
    fn every_window_count_fits_each_monitor_without_overlaps() {
        for (name, work_width, work_height) in MONITORS {
            let (max_width, max_height) = space(work_width, work_height);
            for windows in 1..=42 {
                let counts = window_counts(windows);
                let layout = layout(&counts, max_width, max_height);
                let context = format!("{windows} windows on the {name}");

                assert!(!layout.overflows, "{context} overflowed");
                assert!(layout.width <= max_width, "{context} is too wide");
                assert!(layout.height <= max_height, "{context} is too tall");
                assert_eq!(layout.groups.len(), counts.len(), "{context}");

                for (group, &count) in layout.groups.iter().zip(&counts) {
                    assert_eq!(group.tiles.len(), count, "{context}");
                    assert!(contains(&group.area, &group.header), "{context}");
                    for tile in &group.tiles {
                        assert!(contains(&group.area, tile), "{context}");
                        assert!(!overlaps(&group.header, tile), "{context}");
                    }
                    for (index, tile) in group.tiles.iter().enumerate() {
                        for other in &group.tiles[index + 1..] {
                            assert!(!overlaps(tile, other), "{context}");
                        }
                    }
                }
                for (index, group) in layout.groups.iter().enumerate() {
                    for other in &layout.groups[index + 1..] {
                        assert!(!overlaps(&group.area, &other.area), "{context}");
                    }
                }
            }
        }
    }

    #[test]
    fn too_many_windows_overflow_at_the_smallest_tiles() {
        let layout = layout(&[60, 60, 60], 600.0, 300.0);
        assert!(layout.overflows);
        assert_eq!(layout.tile_width, f32::from(MIN_TILE_WIDTH));
        assert!(
            layout
                .groups
                .iter()
                .all(|group| group.area.right() <= 600.0)
        );
    }
}

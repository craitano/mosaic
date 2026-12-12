//! Arranges app groups as Shelves: each group is a block of tiles on a shared grid, and groups
//! fill the grid left to right, then top to bottom
//!
//! Sizes are in device-independent pixels, so the caller scales them for the monitor

// The space between a tile's edge and its thumbnail, where the hover color shows
const TILE_PADDING: f32 = 6.0;
const GROUP_PADDING: f32 = 4.0;
const HEADER_HEIGHT: f32 = 22.0;
const GROUP_GAP: f32 = 8.0;
const SECTION_GAP: f32 = 10.0;
const SECTION_LABEL_HEIGHT: f32 = 24.0;
const MIN_TILE_WIDTH: u16 = 84;
const MAX_TILE_WIDTH: u16 = 400;
const TILE_WIDTH_STEP: usize = 2;
const THUMBNAIL_ASPECT: f32 = 1.6;
// The whole arrangement aims for this width-to-height shape
const PREFERRED_ASPECT: f32 = 16.0 / 9.0;
// How much a poor shape counts against a layout compared with empty space
const SHAPE_WEIGHT: f32 = 0.25;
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
    /// Where the label of each section after the first goes
    pub labels: Vec<Rect>,
    pub width: f32,
    pub height: f32,
    pub tile_width: f32,
    /// Whether even the smallest tiles were too tall for the space
    pub overflows: bool,
}

/// A group's place on the grid, in cells that each hold one tile
#[derive(Clone, Copy)]
struct Block {
    column: usize,
    row: usize,
    columns: usize,
    rows: usize,
}

/// Places sections of groups with these window counts one under another, using the largest
/// tiles that fit in the space
pub fn layout(sections: &[Vec<usize>], max_width: f32, max_height: f32) -> Layout {
    let tile_widths: Vec<f32> = (MIN_TILE_WIDTH..=MAX_TILE_WIDTH)
        .step_by(TILE_WIDTH_STEP)
        .map(f32::from)
        .collect();
    // Assumes smaller tiles fit wherever larger ones do, so a binary search finds the largest
    let fitting = tile_widths.partition_point(|&tile_width| {
        let packing = pack_sections(sections, grid_columns(tile_width, max_width));
        size(&packing, tile_width).1 <= max_height
    });
    if let Some(largest) = fitting.checked_sub(1) {
        let tile_width = tile_widths[largest];
        let packing = best_packing(sections, tile_width, max_width, max_height);
        return place(sections, &packing, tile_width);
    }

    // Too many windows for the space, so the smallest tiles run taller than it
    let tile_width = f32::from(MIN_TILE_WIDTH);
    let packing = pack_sections(sections, grid_columns(tile_width, max_width));
    Layout {
        overflows: true,
        ..place(sections, &packing, tile_width)
    }
}

/// Returns how many columns of tiles fit across a width, which is always at least one
fn grid_columns(tile_width: f32, max_width: f32) -> usize {
    let (cell_width, _) = cell_size(tile_width);
    (((max_width + GROUP_GAP) / (cell_width + GROUP_GAP)) as usize).max(1)
}

/// Packs the sections into the grid width that fits the height and rates best
fn best_packing(
    sections: &[Vec<usize>],
    tile_width: f32,
    max_width: f32,
    max_height: f32,
) -> Vec<Vec<Block>> {
    let widest = grid_columns(tile_width, max_width);
    let packings = (1..=widest).map(|columns| pack_sections(sections, columns));
    let fitting = packings.filter(|packing| size(packing, tile_width).1 <= max_height);
    fitting
        .min_by(|a, b| rating(a, tile_width).total_cmp(&rating(b, tile_width)))
        .unwrap_or_default()
}

/// Rates a packing, where lower is better: fewer empty cells and an overall shape closer to
/// the preferred one
fn rating(packing: &[Vec<Block>], tile_width: f32) -> f32 {
    let (columns, rows) = grid_extent(packing);
    let (width, height) = size(packing, tile_width);
    let blocks = packing.iter().flatten();
    let used: usize = blocks.map(|block| block.columns * block.rows).sum();
    let empty_share = 1.0 - used as f32 / (columns * rows).max(1) as f32;
    let shape_distance = (width / height / PREFERRED_ASPECT).ln().abs();
    empty_share + SHAPE_WEIGHT * shape_distance
}

/// Packs each section's groups on its own grid, all this many columns wide
fn pack_sections(sections: &[Vec<usize>], grid_columns: usize) -> Vec<Vec<Block>> {
    let sections = sections.iter();
    sections.map(|counts| pack(counts, grid_columns)).collect()
}

/// Gives each group, in order, the first free place on a grid this many columns wide, looking
/// left to right along each row from the top
fn pack(window_counts: &[usize], grid_columns: usize) -> Vec<Block> {
    // One entry for each cell, row after row
    let mut taken: Vec<bool> = Vec::new();
    let is_taken = |taken: &[bool], block: Block| {
        cells(block, grid_columns).any(|cell| taken.get(cell).copied().unwrap_or(false))
    };
    let mut blocks = Vec::with_capacity(window_counts.len());
    for &count in window_counts {
        let (columns, rows) = shape(count, grid_columns);
        let mut block = Block {
            column: 0,
            row: 0,
            columns,
            rows,
        };
        while is_taken(&taken, block) {
            block.column += 1;
            if block.column + columns > grid_columns {
                block.column = 0;
                block.row += 1;
            }
        }
        taken.resize(taken.len().max((block.row + rows) * grid_columns), false);
        for cell in cells(block, grid_columns) {
            taken[cell] = true;
        }
        blocks.push(block);
    }
    blocks
}

/// Returns the position of each cell a block covers, counting cells row after row
fn cells(block: Block, grid_columns: usize) -> impl Iterator<Item = usize> {
    let rows = block.row..block.row + block.rows;
    rows.flat_map(move |row| {
        (block.column..block.column + block.columns).map(move |column| row * grid_columns + column)
    })
}

/// Returns how many columns and rows a group with `count` windows takes: as close to a square
/// as its windows allow, and never wider than the grid
fn shape(count: usize, grid_columns: usize) -> (usize, usize) {
    let columns = ((count as f32).sqrt().ceil() as usize).clamp(1, grid_columns);
    (columns, count.div_ceil(columns).max(1))
}

/// Returns how many columns and rows of the grid the blocks reach
fn extent(blocks: &[Block]) -> (usize, usize) {
    let columns = blocks.iter().map(|block| block.column + block.columns);
    let rows = blocks.iter().map(|block| block.row + block.rows);
    (columns.max().unwrap_or(0), rows.max().unwrap_or(0))
}

/// Returns how many columns the widest section reaches, and how many rows the sections reach
/// together
fn grid_extent(packing: &[Vec<Block>]) -> (usize, usize) {
    let extents = packing.iter().map(|blocks| extent(blocks));
    extents.fold(
        (0, 0),
        |(columns, rows), (section_columns, section_rows)| {
            (columns.max(section_columns), rows + section_rows)
        },
    )
}

/// Returns the width and height the sections take together, with the labels between them
fn size(packing: &[Vec<Block>], tile_width: f32) -> (f32, f32) {
    let (cell_width, cell_height) = cell_size(tile_width);
    let (columns, _) = grid_extent(packing);
    let heights = packing
        .iter()
        .map(|blocks| span(extent(blocks).1, cell_height));
    let labels = packing.len().saturating_sub(1) as f32 * (SECTION_GAP + SECTION_LABEL_HEIGHT);
    (span(columns, cell_width), heights.sum::<f32>() + labels)
}

/// Returns the width and height of a grid cell: a group holding one tile
fn cell_size(tile_width: f32) -> (f32, f32) {
    let width = GROUP_PADDING * 2.0 + tile_width;
    let height = GROUP_PADDING * 2.0 + HEADER_HEIGHT + tile_height(tile_width);
    (width, height)
}

/// Returns the length of a run of cells of one size with the gaps between them
fn span(cells: usize, size: f32) -> f32 {
    cells as f32 * size + cells.saturating_sub(1) as f32 * GROUP_GAP
}

/// Turns the sections' places into rectangles for each group, header, tile and section label
fn place(sections: &[Vec<usize>], packing: &[Vec<Block>], tile_width: f32) -> Layout {
    let (width, height) = size(packing, tile_width);
    let (_, cell_height) = cell_size(tile_width);
    let (mut groups, mut labels) = (Vec::new(), Vec::new());
    let mut top = 0.0;
    for (index, (counts, blocks)) in sections.iter().zip(packing).enumerate() {
        if index > 0 {
            top += SECTION_GAP;
            labels.push(Rect::new(0.0, top, width, SECTION_LABEL_HEIGHT));
            top += SECTION_LABEL_HEIGHT;
        }
        groups.extend(place_section(counts, blocks, tile_width, top));
        top += span(extent(blocks).1, cell_height);
    }
    Layout {
        groups,
        labels,
        width,
        height,
        tile_width,
        overflows: false,
    }
}

/// Turns one section's places on its grid into rectangles for each group, header and tile,
/// starting `top` below the top of the layout
///
/// Every tile sits on the shared grid, so tiles line up across neighboring groups
fn place_section(
    window_counts: &[usize],
    blocks: &[Block],
    tile_width: f32,
    top: f32,
) -> Vec<Group> {
    let (cell_width, cell_height) = cell_size(tile_width);
    let (column_step, row_step) = (cell_width + GROUP_GAP, cell_height + GROUP_GAP);
    let tile_height = tile_height(tile_width);
    let groups = blocks.iter().zip(window_counts).map(|(block, &count)| {
        let area = Rect::new(
            block.column as f32 * column_step,
            top + block.row as f32 * row_step,
            span(block.columns, cell_width),
            span(block.rows, cell_height),
        );
        let (left, top) = (area.x + GROUP_PADDING, area.y + GROUP_PADDING);
        let tiles = (0..count).map(|index| {
            let x = left + (index % block.columns) as f32 * column_step;
            let y = top + HEADER_HEIGHT + (index / block.columns) as f32 * row_step;
            Rect::new(x, y, tile_width, tile_height)
        });
        // The header lines up with the captions and thumbnails inside the tiles
        let header_width = area.width - (GROUP_PADDING + TILE_PADDING) * 2.0;
        Group {
            area,
            header: Rect::new(left + TILE_PADDING, top, header_width, HEADER_HEIGHT),
            tiles: tiles.collect(),
        }
    });
    groups.collect()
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

    /// Lays out groups that are all on one desktop
    fn layout(window_counts: &[usize], max_width: f32, max_height: f32) -> Layout {
        super::layout(&[window_counts.to_vec()], max_width, max_height)
    }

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
    fn a_group_is_as_square_as_its_windows_allow() {
        let shapes = [1, 2, 3, 4, 5, 6, 7, 9, 10].map(|count| shape(count, 9));
        let expected = [
            (1, 1),
            (2, 1),
            (2, 2),
            (2, 2),
            (3, 2),
            (3, 2),
            (3, 3),
            (3, 3),
            (4, 3),
        ];
        assert_eq!(shapes, expected);
        assert_eq!(shape(9, 2), (2, 5));
    }

    #[test]
    fn groups_fill_a_row_left_to_right_before_starting_the_next() {
        let layout = layout(&[4, 1, 1, 1, 1], 3145.0, 1150.0);
        let areas: Vec<Rect> = layout.groups.iter().map(|group| group.area).collect();
        assert_eq!(layout.tile_width, f32::from(MAX_TILE_WIDTH));
        assert_eq!((areas[1].y, areas[2].y), (areas[0].y, areas[0].y));
        assert!(areas[1].x > areas[0].x && areas[2].x > areas[1].x);
        assert_eq!((areas[3].x, areas[4].x), (areas[1].x, areas[2].x));
        assert!(areas[3].y > areas[1].y && areas[3].y == areas[4].y);
    }

    #[test]
    fn tiles_line_up_across_neighboring_groups() {
        let layout = layout(&[4, 1, 1, 1, 1], 3145.0, 1150.0);
        let (square, lower) = (&layout.groups[0], &layout.groups[3]);
        assert_eq!(square.area.bottom(), lower.area.bottom());
        assert_eq!(square.tiles[2].y, lower.tiles[0].y);
    }

    #[test]
    fn a_small_group_takes_the_first_free_place_even_above_an_earlier_group() {
        let blocks = pack(&[1, 1, 4, 1], 3);
        let places: Vec<(usize, usize)> = blocks
            .iter()
            .map(|block| (block.column, block.row))
            .collect();
        assert_eq!(places, [(0, 0), (1, 0), (0, 1), (2, 0)]);
    }

    #[test]
    fn a_much_smaller_group_keeps_its_own_size() {
        let layout = layout(&[9, 1], 3145.0, 1150.0);
        let (tall, short) = (&layout.groups[0], &layout.groups[1]);
        assert_eq!(tall.area.y, short.area.y);
        assert!(short.area.height < tall.area.height / 2.0);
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

    #[test]
    fn sections_stack_with_a_label_above_each_after_the_first() {
        let sections = [vec![2, 1], vec![1], vec![3]];
        let layout = super::layout(&sections, 1200.0, 900.0);
        assert_eq!(layout.groups.len(), 4);
        assert_eq!(layout.labels.len(), 2);
        let first_bottom = layout.groups[..2].iter().map(|group| group.area.bottom());
        let first_bottom = first_bottom.fold(0.0, f32::max);
        assert!(layout.labels[0].y >= first_bottom);
        assert!(layout.groups[2].area.y >= layout.labels[0].bottom());
        assert!(layout.labels[1].y >= layout.groups[2].area.bottom());
        assert!(layout.groups[3].area.y >= layout.labels[1].bottom());
        assert!(layout.groups[3].area.bottom() <= layout.height);
        assert!(layout.height <= 900.0);
    }

    #[test]
    fn sections_share_one_tile_size() {
        let layout = super::layout(&[vec![1], vec![6, 2]], 1200.0, 700.0);
        let widths = layout.groups.iter().flat_map(|group| &group.tiles);
        assert!(
            widths
                .into_iter()
                .all(|tile| tile.width == layout.tile_width)
        );
    }
}

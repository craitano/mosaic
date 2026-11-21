//! Live previews of other windows, drawn by DWM inside the switcher

use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::core::Result;

// Most windows are landscape, so cells are sized for this shape
const CELL_WIDTH_RATIO: i64 = 16;
const CELL_HEIGHT_RATIO: i64 = 9;

/// A live preview of one window, removed when dropped
pub struct Thumbnail(isize);

impl Thumbnail {
    /// Shows a live preview of `source` inside `cell` of `destination`, keeping its shape
    pub fn show(destination: HWND, source: HWND, cell: RECT) -> Result<Self> {
        // SAFETY: both handles are windows, and stale handles simply fail
        let thumbnail = Self(unsafe { DwmRegisterThumbnail(destination, source)? });
        // SAFETY: the thumbnail stays registered until it is dropped
        let size = unsafe { DwmQueryThumbnailSourceSize(thumbnail.0)? };
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: fit(size, cell),
            opacity: u8::MAX,
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: `properties` outlives the call, and the thumbnail is registered
        unsafe { DwmUpdateThumbnailProperties(thumbnail.0, &properties)? };
        Ok(thumbnail)
    }
}

impl Drop for Thumbnail {
    /// Removes the preview from the switcher
    fn drop(&mut self) {
        // SAFETY: the thumbnail is registered until this point
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}

/// Splits an area into equal cells in rows, choosing the column count that makes them largest
pub fn grid(count: usize, area: RECT, gap: i32) -> Vec<RECT> {
    let Some(columns) = (1..=count).max_by_key(|&columns| {
        let (width, height) = cell_size(count, columns, area, gap);
        // Rates each layout by the largest landscape preview its cells can hold
        (width as i64 * CELL_HEIGHT_RATIO).min(height as i64 * CELL_WIDTH_RATIO)
    }) else {
        return Vec::new();
    };

    let (width, height) = cell_size(count, columns, area, gap);
    (0..count)
        .map(|index| {
            let left = area.left + (index % columns) as i32 * (width + gap);
            let top = area.top + (index / columns) as i32 * (height + gap);
            RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            }
        })
        .collect()
}

/// Returns the width and height of each cell when `count` cells fill `columns` columns
fn cell_size(count: usize, columns: usize, area: RECT, gap: i32) -> (i32, i32) {
    let columns = columns as i32;
    let rows = count.div_ceil(columns as usize) as i32;
    let width = (area.right - area.left - gap * (columns - 1)) / columns;
    let height = (area.bottom - area.top - gap * (rows - 1)) / rows;
    (width.max(0), height.max(0))
}

/// Scales a window's size to fit centered in a cell without enlarging it
fn fit(size: SIZE, cell: RECT) -> RECT {
    let cell_width = (cell.right - cell.left) as i64;
    let cell_height = (cell.bottom - cell.top) as i64;
    let (source_width, source_height) = (size.cx as i64, size.cy as i64);
    if source_width <= 0 || source_height <= 0 {
        return cell;
    }

    let (width, height) = if cell_width * source_height <= cell_height * source_width {
        (cell_width, cell_width * source_height / source_width)
    } else {
        (cell_height * source_width / source_height, cell_height)
    };
    let width = width.min(source_width) as i32;
    let height = height.min(source_height) as i32;
    let left = cell.left + (cell.right - cell.left - width) / 2;
    let top = cell.top + (cell.bottom - cell.top - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn size(cx: i32, cy: i32) -> SIZE {
        SIZE { cx, cy }
    }

    #[test]
    fn no_windows_make_no_cells() {
        assert!(grid(0, rect(0, 0, 1600, 900), 10).is_empty());
    }

    #[test]
    fn one_window_fills_the_area() {
        assert_eq!(grid(1, rect(0, 0, 1600, 900), 10), [rect(0, 0, 1600, 900)]);
    }

    #[test]
    fn four_windows_make_two_rows_on_a_landscape_area() {
        let cells = grid(4, rect(0, 0, 1610, 910), 10);
        assert_eq!(
            cells,
            [
                rect(0, 0, 800, 450),
                rect(810, 0, 1610, 450),
                rect(0, 460, 800, 910),
                rect(810, 460, 1610, 910),
            ]
        );
    }

    #[test]
    fn three_windows_make_one_row_on_an_ultrawide_area() {
        let cells = grid(3, rect(0, 0, 3000, 600), 12);
        assert_eq!(cells.len(), 3);
        assert!(cells.iter().all(|cell| cell.top == 0));
    }

    #[test]
    fn many_windows_stay_inside_the_area() {
        let area = rect(24, 24, 840, 1488);
        for count in 1..=42 {
            for cell in grid(count, area, 16) {
                assert!(cell.left >= area.left && cell.right <= area.right);
                assert!(cell.top >= area.top && cell.bottom <= area.bottom);
            }
        }
    }

    #[test]
    fn a_wide_window_fits_the_cell_width() {
        let fitted = fit(size(2000, 1000), rect(0, 0, 400, 400));
        assert_eq!(fitted, rect(0, 100, 400, 300));
    }

    #[test]
    fn a_tall_window_fits_the_cell_height() {
        let fitted = fit(size(1000, 2000), rect(0, 0, 400, 400));
        assert_eq!(fitted, rect(100, 0, 300, 400));
    }

    #[test]
    fn a_small_window_is_not_enlarged() {
        let fitted = fit(size(160, 30), rect(0, 0, 400, 400));
        assert_eq!(fitted, rect(120, 185, 280, 215));
    }
}

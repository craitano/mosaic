//! Live previews of other windows, drawn by DWM inside the switcher

use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::core::Result;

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

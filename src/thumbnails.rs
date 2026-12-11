//! Live previews of other windows, drawn by DWM inside the switcher

use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::core::Result;

/// A live preview of one window, removed when dropped
pub struct Thumbnail {
    handle: isize,
    area: RECT,
}

impl Thumbnail {
    /// Shows a live preview of `source` inside `cell` of `destination`, keeping its shape
    pub fn show(destination: HWND, source: HWND, cell: RECT, opacity: u8) -> Result<Self> {
        let mut thumbnail = Self::attach(destination, source)?;
        thumbnail.place(fit(thumbnail.source_size(), cell), opacity)?;
        Ok(thumbnail)
    }

    /// Readies a live preview of `source` in `destination`, unseen until it is placed
    pub fn attach(destination: HWND, source: HWND) -> Result<Self> {
        // SAFETY: both handles are windows, and stale handles simply fail
        let handle = unsafe { DwmRegisterThumbnail(destination, source)? };
        let area = RECT::default();
        Ok(Self { handle, area })
    }

    /// Returns the size of the window being previewed, or an empty size if it cannot be read
    pub fn source_size(&self) -> SIZE {
        // SAFETY: the thumbnail stays registered until it is dropped
        unsafe { DwmQueryThumbnailSourceSize(self.handle) }.unwrap_or_default()
    }

    /// Shows the preview stretched over an area of its window
    pub fn place(&mut self, area: RECT, opacity: u8) -> Result<()> {
        self.area = area;
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: area,
            opacity,
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: `properties` outlives the call, and the thumbnail is registered
        unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) }
    }

    /// Shows one part of the previewed window stretched over an area of its window
    pub fn place_part(&mut self, part: RECT, area: RECT) -> Result<()> {
        self.area = area;
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE,
            rcDestination: area,
            rcSource: part,
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: `properties` outlives the call, and the thumbnail is registered
        unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) }
    }

    /// Changes how solid the preview is, out of 255
    pub fn fade(&self, opacity: u8) {
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_OPACITY,
            opacity,
            ..Default::default()
        };
        // SAFETY: `properties` outlives the call, and the thumbnail is registered
        let _ = unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) };
    }

    /// Moves the preview so that its middle is at a point, keeping its size
    pub fn center_on(&mut self, x: i32, y: i32) {
        let (width, height) = (
            self.area.right - self.area.left,
            self.area.bottom - self.area.top,
        );
        let (left, top) = (x - width / 2, y - height / 2);
        self.area = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        self.scale(1.0);
    }

    /// Shows the preview at a fraction of its size, around the same center
    pub fn scale(&self, factor: f32) {
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION,
            rcDestination: scaled(self.area, factor),
            ..Default::default()
        };
        // SAFETY: `properties` outlives the call, and the thumbnail is registered
        let _ = unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) };
    }
}

impl Drop for Thumbnail {
    /// Removes the preview from the switcher
    fn drop(&mut self) {
        // SAFETY: the thumbnail is registered until this point
        let _ = unsafe { DwmUnregisterThumbnail(self.handle) };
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

/// Resizes a rectangle to a fraction of its size around the same center
fn scaled(area: RECT, factor: f32) -> RECT {
    let inset = |length: i32| (length as f32 * (1.0 - factor) / 2.0).round() as i32;
    let (inset_x, inset_y) = (inset(area.right - area.left), inset(area.bottom - area.top));
    RECT {
        left: area.left + inset_x,
        top: area.top + inset_y,
        right: area.right - inset_x,
        bottom: area.bottom - inset_y,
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
    fn scaling_keeps_the_center() {
        assert_eq!(
            scaled(rect(100, 50, 500, 250), 0.9),
            rect(120, 60, 480, 240)
        );
        assert_eq!(
            scaled(rect(100, 50, 500, 250), 1.0),
            rect(100, 50, 500, 250)
        );
    }

    #[test]
    fn a_small_window_is_not_enlarged() {
        let fitted = fit(size(160, 30), rect(0, 0, 400, 400));
        assert_eq!(fitted, rect(120, 185, 280, 215));
    }
}

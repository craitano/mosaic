//! The colors the switcher is drawn with

use crate::theme::Theme;

// Written as 0xRRGGBBAA, like a CSS hex color with opacity
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    /// Returns the red, green, blue and opacity parts, each between 0 and 255
    pub const fn parts(self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub group_background: Color,
    pub thumbnail_backing: Color,
    pub text: Color,
    pub secondary_text: Color,
    pub selection: Color,
    pub hover: Color,
    pub pressed: Color,
    pub divider: Color,
    pub other_monitor: Color,
    pub warning: Color,
    pub shield: Color,
}

impl Palette {
    pub const DARK: Self = Self {
        group_background: Color(0xFFFFFF11),
        thumbnail_backing: Color(0x00000047),
        text: Color(0xF3F4F6FF),
        secondary_text: Color(0xB9BDC7FF),
        selection: Color(0x60CDFFFF),
        hover: Color(0xFFFFFF1C),
        pressed: Color(0xFFFFFF0F),
        divider: Color(0xFFFFFF1F),
        other_monitor: Color(0xFFFFFF4D),
        warning: Color(0xFCE100FF),
        shield: Color(0x7CC7F5FF),
    };

    pub const LIGHT: Self = Self {
        group_background: Color(0x0000000D),
        thumbnail_backing: Color(0x00000014),
        text: Color(0x1B1D23FF),
        secondary_text: Color(0x565C69FF),
        selection: Color(0x005FB8FF),
        hover: Color(0x00000014),
        pressed: Color(0x0000000A),
        divider: Color(0x0000001F),
        other_monitor: Color(0x00000040),
        warning: Color(0x9D5D00FF),
        shield: Color(0x8CCBF2FF),
    };

    /// Returns the default palette for a Windows color mode
    pub fn default_for(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::DARK,
            Theme::Light => Self::LIGHT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hex_color_splits_into_red_green_blue_and_opacity() {
        assert_eq!(Color(0x60CDFF80).parts(), [0x60, 0xCD, 0xFF, 0x80]);
    }
}

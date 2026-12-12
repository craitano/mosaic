//! The colors the switcher is drawn with

use crate::drawing::theme::Theme;

// Written as 0xRRGGBBAA, like a CSS hex color with opacity
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    /// Returns the red, green, blue and opacity parts, each between 0 and 255
    pub const fn parts(self) -> [u8; 4] {
        self.0.to_be_bytes()
    }

    /// Returns the color with its opacity multiplied by a strength between 0 and 1
    pub fn faded(self, strength: f32) -> Self {
        let [red, green, blue, opacity] = self.parts();
        let opacity = (f32::from(opacity) * strength.clamp(0.0, 1.0)).round() as u8;
        Self(u32::from_be_bytes([red, green, blue, opacity]))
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
    pub sound: Color,
    pub attention: Color,
    pub attention_outline: Color,
    pub menu: Color,
    pub close_item: Color,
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
        shield: Color(0x33B8FFFF),
        sound: Color(0x6FDC9AFF),
        attention: Color(0xFF7A1A73),
        attention_outline: Color(0xFF8A30FF),
        menu: Color(0x2C2C2EFF),
        close_item: Color(0xFF9A8FFF),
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
        shield: Color(0x2AA6F2FF),
        sound: Color(0x18794AFF),
        attention: Color(0xE8590C59),
        attention_outline: Color(0xD9500AFF),
        menu: Color(0xFBFBFCFF),
        close_item: Color(0xB3261EFF),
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

    #[test]
    fn fading_a_color_changes_only_its_opacity() {
        assert_eq!(Color(0x60CDFF80).faded(0.5), Color(0x60CDFF40));
        assert_eq!(Color(0x60CDFF80).faded(1.0), Color(0x60CDFF80));
    }
}

//! The user's settings, kept in a text file that is read each time the switcher opens

use std::fs;
use std::path::PathBuf;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::drawing::palette::Color;

const FOLDER: &str = "Mosaic";
const FILE: &str = "settings.ini";
const PROGRAM_EXTENSION: &str = ".exe";
const TRUE: &str = "true";
// Written the first time the settings are opened, so the file explains itself
const TEMPLATE: &str = "\
# Mosaic settings. Changes apply the next time the switcher opens.
# Lines that start with # are ignored; remove the # to use an example.

# Apps that never appear in the switcher, one line each, by the name the
# switcher shows for them or by their program file.
# hide = Calculator
# hide = notepad.exe

# The color of the selection outline, as #RRGGBB.
# Without this line Mosaic uses the Windows accent color.
# accent = #FF8A30

# Show only the windows on the current virtual desktop.
# CurrentDesktopOnly = true

# Ignore Alt+Tab while a full-screen app such as a game is in front.
# IgnoreAltTabInFullScreen = true
";

#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    // In lower case and without a program file's extension
    hidden: Vec<String>,
    pub accent: Option<Color>,
    pub current_desktop_only: bool,
    pub ignores_alt_tab_in_full_screen: bool,
}

impl Settings {
    /// Reads the settings file, using the defaults for anything missing or not understood
    pub fn load() -> Self {
        let text = path().and_then(|path| fs::read_to_string(path).ok());
        text.as_deref().map(Self::parse).unwrap_or_default()
    }

    /// Returns whether the user has hidden an app, given its program file's name without the
    /// extension and the name the switcher shows for it
    pub fn hides(&self, program: &str, shown_name: Option<&str>) -> bool {
        let names = [Some(program), shown_name].into_iter().flatten();
        let mut names = names.map(str::to_lowercase);
        names.any(|name| self.hidden.contains(&name))
    }

    /// Returns whether any app is hidden
    pub fn hides_anything(&self) -> bool {
        !self.hidden.is_empty()
    }

    /// Reads settings from the text of a settings file
    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let lines = text
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'));
        for (name, value) in lines.filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            match name.trim().to_lowercase().as_str() {
                "hide" if !value.is_empty() => settings.hidden.push(app_name(value)),
                "accent" => settings.accent = color(value).or(settings.accent),
                "currentdesktoponly" => settings.current_desktop_only = is_true(value),
                "ignorealttabinfullscreen" => {
                    settings.ignores_alt_tab_in_full_screen = is_true(value)
                }
                _ => {}
            }
        }
        settings
    }
}

/// Opens the settings file in the user's text editor, creating it first if it is missing
pub fn open_in_editor() {
    let Some(path) = path() else {
        return;
    };
    if !path.exists() {
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::write(&path, TEMPLATE);
    }
    let path = HSTRING::from(path.as_os_str());
    // SAFETY: the strings outlive the call
    unsafe { ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL) };
}

/// Returns where the settings file is kept, in the user's own app data folder
fn path() -> Option<PathBuf> {
    let app_data = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(app_data).join(FOLDER).join(FILE))
}

/// Returns whether a setting that is on or off is written as on
fn is_true(written: &str) -> bool {
    written.eq_ignore_ascii_case(TRUE)
}

/// Returns an app's name as the hide list compares it
fn app_name(written: &str) -> String {
    let name = written.to_lowercase();
    match name.strip_suffix(PROGRAM_EXTENSION) {
        Some(program) => program.to_string(),
        None => name,
    }
}

/// Reads a color written as #RRGGBB, with or without the #
fn color(written: &str) -> Option<Color> {
    let digits = written.strip_prefix('#').unwrap_or(written);
    if digits.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    Some(Color(rgb << 8 | 0xFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_changes_nothing_until_it_is_edited() {
        assert_eq!(Settings::parse(TEMPLATE), Settings::default());
    }

    #[test]
    fn hidden_apps_match_by_shown_name_or_program_file_in_any_case() {
        let settings = Settings::parse("hide = Calculator\nHide=NOTEPAD.exe\nhide =\n");
        assert!(settings.hides("CalculatorApp", Some("calculator")));
        assert!(settings.hides("Notepad", None));
        assert!(!settings.hides("Code", Some("Visual Studio Code")));
        assert!(settings.hides_anything());
    }

    #[test]
    fn an_accent_is_read_with_or_without_its_hash() {
        let accent = |text| Settings::parse(text).accent;
        assert_eq!(accent("accent = #FF8A30"), Some(Color(0xFF8A30FF)));
        assert_eq!(accent("accent = 0078d4"), Some(Color(0x0078D4FF)));
    }

    #[test]
    fn other_desktops_are_left_out_only_when_asked() {
        let current_only = |text| Settings::parse(text).current_desktop_only;
        assert!(current_only("CurrentDesktopOnly = True"));
        assert!(!current_only("CurrentDesktopOnly = false"));
        assert!(!current_only(
            "CurrentDesktopOnly = true\nCurrentDesktopOnly = false"
        ));
    }

    #[test]
    fn alt_tab_is_ignored_in_full_screen_only_when_asked() {
        let ignores = |text| Settings::parse(text).ignores_alt_tab_in_full_screen;
        assert!(ignores("IgnoreAltTabInFullScreen = TRUE"));
        assert!(!ignores("IgnoreAltTabInFullScreen = false"));
        assert!(!ignores(""));
    }

    #[test]
    fn what_is_not_understood_is_ignored() {
        let text = "accent = orange\nnonsense\ncolor = #112233\n# hide = Notepad\nCurrentDesktopOnly = maybe\n";
        assert_eq!(Settings::parse(text), Settings::default());
    }
}

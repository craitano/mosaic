//! Starts Mosaic when the user signs in to Windows

use std::path::Path;

use windows::core::{PCWSTR, w};

use crate::system::registry;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
// Where Windows notes the startup apps the user turned off in Settings or Task Manager, in a
// format it does not document
const SWITCHES_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const NAME: PCWSTR = w!("Mosaic");

/// Returns whether this copy of Mosaic starts when the user signs in
pub fn enabled() -> bool {
    let Some(command) = command() else {
        return false;
    };
    let registered = registry::read_text(RUN_KEY, NAME);
    let switch = registry::read_bytes(SWITCHES_KEY, NAME);
    // A copy that has since moved would not start, so its entry does not count
    let registered = registered.is_some_and(|registered| registered.eq_ignore_ascii_case(&command));
    registered && !switch.is_some_and(|switch| is_turned_off(&switch))
}

/// Sets whether this copy of Mosaic starts when the user signs in
pub fn set_enabled(enabled: bool) {
    if !enabled {
        return registry::delete_value(RUN_KEY, NAME);
    }
    let Some(command) = command() else {
        return;
    };
    if registry::write_text(RUN_KEY, NAME, &command).is_ok() {
        // Otherwise an old "off" in Windows' own startup list would still win
        registry::delete_value(SWITCHES_KEY, NAME);
    }
}

/// Returns the command that starts this copy of Mosaic
fn command() -> Option<String> {
    let program = std::env::current_exe().ok()?;
    Some(command_for(&program))
}

/// Returns the command that starts a program, quoted so that spaces in its path are safe
fn command_for(program: &Path) -> String {
    format!("\"{}\"", program.display())
}

/// Returns whether Windows' note about a startup app says the user turned it off
fn is_turned_off(switch: &[u8]) -> bool {
    // The first byte is even for on (2 or 6) and odd for off (3 or 7)
    switch.first().is_some_and(|state| state % 2 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_quotes_the_program_path() {
        let program = Path::new("C:\\Program Files\\Mosaic\\mosaic.exe");
        assert_eq!(
            command_for(program),
            "\"C:\\Program Files\\Mosaic\\mosaic.exe\""
        );
    }

    #[test]
    fn a_startup_app_is_off_only_when_windows_notes_it_as_off() {
        assert!(is_turned_off(&[3, 0, 0, 0, 0xAA, 0xBB]));
        assert!(is_turned_off(&[7, 0, 0, 0]));
        assert!(!is_turned_off(&[2, 0, 0, 0]));
        assert!(!is_turned_off(&[6, 0, 0, 0]));
        assert!(!is_turned_off(&[]));
    }
}

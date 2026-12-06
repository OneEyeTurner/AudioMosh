//! In-place updates from GitHub Releases. `tauri-plugin-updater` checks, downloads, verifies and
//! installs. This module decides whether this install may update itself at all.

use std::ffi::OsStr;

/// Why this install cannot update itself, or `None` when it can.
///
/// A debug build runs from a checkout: on macOS the updater would swap the `target` directory for
/// the app bundle. On Linux only the AppImage updates, and the updater replaces the file that
/// `APPIMAGE` names. Without that variable it would write the AppImage over the running binary.
pub fn blocker(os: &str, debug: bool, appimage: Option<&OsStr>) -> Option<&'static str> {
    if debug {
        return Some("debug builds do not update themselves");
    }
    if os == "linux" && appimage.is_none_or(OsStr::is_empty) {
        return Some("on Linux only the AppImage updates itself, and APPIMAGE is not set");
    }
    None
}

/// [`blocker`] for the running app.
pub fn current_blocker() -> Option<&'static str> {
    blocker(
        std::env::consts::OS,
        cfg!(debug_assertions),
        std::env::var_os("APPIMAGE").as_deref(),
    )
}

/// The reason this install cannot update itself, or null when it can. The UI checks for updates
/// only when this is null, and `main` loads the updater plugin only then.
#[tauri::command]
pub fn update_blocker() -> Option<&'static str> {
    current_blocker()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "/home/friend/Apps/AudioMosh_0.2.0_amd64.AppImage";

    #[test]
    fn release_builds_update_on_windows_and_macos() {
        assert_eq!(blocker("windows", false, None), None);
        assert_eq!(blocker("macos", false, None), None);
    }

    #[test]
    fn linux_updates_only_from_an_appimage() {
        assert_eq!(blocker("linux", false, Some(OsStr::new(IMAGE))), None);
        assert!(blocker("linux", false, None).is_some());
        assert!(blocker("linux", false, Some(OsStr::new(""))).is_some());
    }

    #[test]
    fn debug_builds_never_update() {
        for os in ["linux", "macos", "windows"] {
            assert!(blocker(os, true, Some(OsStr::new(IMAGE))).is_some(), "{os}");
        }
    }
}

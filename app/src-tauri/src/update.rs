//! In-place updates from GitHub Releases. `tauri-plugin-updater` checks, downloads, verifies and
//! installs. This module decides whether this install may update itself at all, and which
//! channel it follows.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// How long what an update leaves for the app it starts stays good: the relaunch marker and the
/// room to rejoin. On Windows the passive installer runs between the two apps, so it has to
/// outlast the install.
pub const RELAUNCH_MS: u64 = 5 * 60 * 1000;

/// The identifier that `tauri.dev.conf.json` gives AudioMosh Dev.
pub const DEV_IDENTIFIER: &str = "dev.audiomosh.dev";

/// Why AudioMosh Dev no longer updates. Dev builds become a setting in AudioMosh, and the
/// `dev` prerelease's `latest.json`, which AudioMosh Dev reads, stays on its last build, so its
/// updater never sees a build with AudioMosh's identity.
pub const MOVED: &str = "AudioMosh Dev is now a setting in AudioMosh";

/// Which releases this install follows. The endpoint in its config decides where it looks. The
/// channel decides how often it looks and whether it downloads before it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// AudioMosh: the newest published release.
    Prod,
    /// AudioMosh Dev: the rolling `dev` prerelease that each push to `main` replaces.
    Dev,
}

impl Channel {
    pub fn of(identifier: &str) -> Self {
        if identifier == DEV_IDENTIFIER {
            Self::Dev
        } else {
            Self::Prod
        }
    }
}

/// Why this install cannot update itself, or `None` when it can.
///
/// A debug build runs from a checkout: on macOS the updater would swap the `target` directory for
/// the app bundle. On Linux only the AppImage updates, and the updater replaces the file that
/// `APPIMAGE` names. Without that variable it would write the AppImage over the running binary.
/// A program that some other AppImage started inherits that AppImage's `APPIMAGE` and `APPDIR`,
/// so the running binary must also sit inside `APPDIR`, where the AppImage runtime mounted it.
pub fn blocker(
    os: &str,
    debug: bool,
    appimage: Option<&OsStr>,
    appdir: Option<&Path>,
    exe: Option<&Path>,
) -> Option<&'static str> {
    if debug {
        return Some("debug builds do not update themselves");
    }
    if os != "linux" {
        return None;
    }
    if appimage.is_none_or(OsStr::is_empty) {
        return Some("on Linux only the AppImage updates itself, and APPIMAGE is not set");
    }
    match (appdir, exe) {
        (Some(dir), Some(exe)) if !dir.as_os_str().is_empty() && exe.starts_with(dir) => None,
        _ => Some("APPIMAGE is set, but this program does not run from inside that AppImage"),
    }
}

/// [`blocker`] for the running app.
pub fn current_blocker() -> Option<&'static str> {
    // current_exe resolves symlinks, so resolve APPDIR the same way before comparing.
    let appdir = std::env::var_os("APPDIR")
        .map(PathBuf::from)
        .map(|d| std::fs::canonicalize(&d).unwrap_or(d));
    blocker(
        std::env::consts::OS,
        cfg!(debug_assertions),
        std::env::var_os("APPIMAGE").as_deref(),
        appdir.as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

/// Why the app with `identifier` does not update, or `None` when it does: AudioMosh Dev never
/// does any more (its testers move to AudioMosh), and any app only where [`current_blocker`]
/// allows it.
pub fn update_blocker(identifier: &str) -> Option<&'static str> {
    if identifier == DEV_IDENTIFIER {
        return Some(MOVED);
    }
    current_blocker()
}

#[derive(Debug, Serialize)]
pub struct UpdateInfo {
    channel: Channel,
    /// Why this install cannot update itself, or null when it can.
    blocker: Option<&'static str>,
    /// This is AudioMosh Dev, whose testers move to AudioMosh. The UI says how, once.
    moved: bool,
}

/// The UI checks for updates only when `blocker` is null, and `main` loads the updater plugin
/// only then.
#[tauri::command]
pub fn update_info(app: tauri::AppHandle) -> UpdateInfo {
    let identifier = &app.config().identifier;
    let moved = identifier == DEV_IDENTIFIER;
    #[cfg(debug_assertions)]
    let moved = moved || crate::e2e::moved();
    UpdateInfo {
        channel: Channel::of(identifier),
        blocker: if moved {
            Some(MOVED)
        } else {
            update_blocker(identifier)
        },
        moved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "/home/friend/Apps/AudioMosh_0.2.0_amd64.AppImage";
    const MOUNT: &str = "/tmp/.mount_AudioMa1b2c3";
    const INSIDE: &str = "/tmp/.mount_AudioMa1b2c3/usr/bin/audiomosh-app";

    fn linux(
        appimage: Option<&str>,
        appdir: Option<&str>,
        exe: Option<&str>,
    ) -> Option<&'static str> {
        blocker(
            "linux",
            false,
            appimage.map(OsStr::new),
            appdir.map(Path::new),
            exe.map(Path::new),
        )
    }

    #[test]
    fn release_builds_update_on_windows_and_macos() {
        assert_eq!(blocker("windows", false, None, None, None), None);
        assert_eq!(blocker("macos", false, None, None, None), None);
    }

    #[test]
    fn audiomosh_dev_no_longer_updates() {
        assert_eq!(update_blocker(DEV_IDENTIFIER), Some(MOVED));
        // AudioMosh itself updates wherever its build and place allow.
        let prod: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            update_blocker(prod["identifier"].as_str().unwrap()),
            current_blocker()
        );
    }

    #[test]
    fn linux_updates_only_from_inside_its_appimage() {
        assert_eq!(linux(Some(IMAGE), Some(MOUNT), Some(INSIDE)), None);
        assert!(linux(None, Some(MOUNT), Some(INSIDE)).is_some());
        assert!(linux(Some(""), Some(MOUNT), Some(INSIDE)).is_some());
        assert!(linux(Some(IMAGE), None, Some(INSIDE)).is_some());
        assert!(linux(Some(IMAGE), Some(""), Some(INSIDE)).is_some());
        assert!(linux(Some(IMAGE), Some(MOUNT), None).is_some());
    }

    #[test]
    fn a_program_another_appimage_started_does_not_update() {
        // It inherits APPIMAGE and APPDIR, but runs from somewhere else.
        assert!(linux(Some(IMAGE), Some(MOUNT), Some("/usr/bin/audiomosh-app")).is_some());
        // A sibling mount whose name starts the same is not inside.
        assert!(
            linux(
                Some(IMAGE),
                Some(MOUNT),
                Some("/tmp/.mount_AudioMa1b2c3x/usr/bin/a")
            )
            .is_some()
        );
    }

    #[test]
    fn debug_builds_never_update() {
        for os in ["linux", "macos", "windows"] {
            let b = blocker(
                os,
                true,
                Some(OsStr::new(IMAGE)),
                Some(Path::new(MOUNT)),
                Some(Path::new(INSIDE)),
            );
            assert!(b.is_some(), "{os}");
        }
    }

    #[test]
    fn the_dev_overlay_is_the_dev_channel() {
        let dev: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.dev.conf.json")).unwrap();
        assert_eq!(
            Channel::of(dev["identifier"].as_str().unwrap()),
            Channel::Dev
        );
        // It keeps the release key, so both apps trust the same signatures.
        assert!(dev["plugins"]["updater"].get("pubkey").is_none());
        let prod: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            Channel::of(prod["identifier"].as_str().unwrap()),
            Channel::Prod
        );
    }
}

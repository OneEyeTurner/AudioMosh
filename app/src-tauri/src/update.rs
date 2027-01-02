//! In-place updates from GitHub Releases. `tauri-plugin-updater` downloads, verifies and
//! installs. This module decides whether this install may update itself at all, where it looks
//! (the channel the user picked in Settings, About, Updates), and which versions it may take.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{Manager, Runtime, State, Url, Webview};
use tauri_plugin_updater::UpdaterExt;

use crate::commands::Res;
use crate::settings::SettingsStore;

/// Where stable releases announce themselves. GitHub serves the newest published release and
/// skips drafts and prereleases. `plugins.updater.endpoints` in `tauri.conf.json` names it too.
pub const STABLE_ENDPOINT: &str =
    "https://github.com/OneEyeTurner/AudioMosh/releases/latest/download/latest.json";

/// Where dev builds announce themselves: `update.json` on the rolling `dev` prerelease. Not its
/// `latest.json`, which stays on the last build of the retired AudioMosh Dev app, so that app's
/// updater never sees a build with AudioMosh's identity.
pub const DEV_ENDPOINT: &str =
    "https://github.com/OneEyeTurner/AudioMosh/releases/download/dev/update.json";

/// This platform's own dev manifest, such as `update-darwin-aarch64.json`: the updater fills in
/// the OS and the CPU. Each platform's moves when its build is published, so a Mac whose build
/// is late reads its last build's manifest and is up to date, where `update.json`, which has one
/// version for every platform, would name a version with no Mac file and fail the check.
pub const DEV_PLATFORM_ENDPOINT: &str = "https://github.com/OneEyeTurner/AudioMosh/releases/download/dev/update-{{target}}-{{arch}}.json";

/// How long what an update leaves for the app it starts stays good: the relaunch marker and the
/// room to rejoin. On Windows the passive installer runs between the two apps, so it has to
/// outlast the install.
pub const RELAUNCH_MS: u64 = 5 * 60 * 1000;

/// How long a check may take, at most and at least, whatever the UI asks.
const TIMEOUT_MS: std::ops::RangeInclusive<u64> = 1_000..=120_000;

/// Which builds this install follows: "Get dev builds (from main)" in Settings, About, Updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Published `vX.Y.Z` releases.
    #[default]
    Stable,
    /// The rolling `dev` prerelease that each push to `main` replaces.
    Dev,
}

impl Channel {
    /// The feeds to ask, in order. The updater takes the first that answers with a manifest,
    /// so dev reads `update.json` only while its platform's own manifest is not there.
    pub fn endpoints(self) -> &'static [&'static str] {
        match self {
            Channel::Stable => &[STABLE_ENDPOINT],
            Channel::Dev => &[DEV_PLATFORM_ENDPOINT, DEV_ENDPOINT],
        }
    }
}

/// Whether this install, running `current` and following `channel`, may install `remote`.
///
/// - The stable channel takes stable versions only, the dev channel any version.
/// - A newer version is an update.
/// - An older one only in the one case the user asks for by turning dev builds off: a dev build
///   going back to stable. Even then not below the release the dev build grew from (`X.Y.Z`
///   for `X.Y.(Z+1)-dev.N`), so a replayed old `latest.json` cannot take it further back.
///
/// Every other downgrade is refused, so a replayed manifest never rolls anyone back.
pub fn accepts(channel: Channel, current: &Version, remote: &Version) -> bool {
    if channel == Channel::Stable && !remote.pre.is_empty() {
        return false;
    }
    remote > current || goes_back(channel, current, remote)
}

/// Whether `version` is a dev build of `main`: `X.Y.Z-dev.N`. A release candidate is not.
pub fn dev_build(version: &Version) -> bool {
    version.pre.as_str().starts_with("dev.")
}

/// Whether installing `remote` takes a dev build back to stable. The UI says "Go back to stable
/// X.Y.Z", whether `remote` sorts above the dev build or below it.
pub fn to_stable(channel: Channel, current: &Version, remote: &Version) -> bool {
    channel == Channel::Stable && dev_build(current) && remote.pre.is_empty()
}

/// A dev build going back to a stable release that is not older than its base.
fn goes_back(channel: Channel, current: &Version, remote: &Version) -> bool {
    to_stable(channel, current, remote)
        && current.patch > 0
        && *remote >= Version::new(current.major, current.minor, current.patch - 1)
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

#[derive(Debug, Serialize)]
pub struct UpdateInfo {
    /// Why this install cannot update itself, or null when it can.
    blocker: Option<&'static str>,
}

/// The UI checks for updates only when `blocker` is null, and `main` loads the updater plugin
/// only then.
#[tauri::command]
pub fn update_info() -> UpdateInfo {
    UpdateInfo {
        blocker: current_blocker(),
    }
}

/// An update `check_update` found, in the shape the updater's JavaScript `Update` takes, and
/// how the UI words it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    rid: tauri::ResourceId,
    current_version: String,
    version: String,
    raw_json: serde_json::Value,
    /// It takes a dev build back to stable: "Go back to stable X.Y.Z".
    to_stable: bool,
}

/// What a check saw. `channel` is the one it followed: the saved setting when it started.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    channel: Channel,
    update: Option<Found>,
}

/// Checks the saved channel's endpoint. The webview names no URL and no channel, so it cannot
/// point the updater anywhere else. The update goes into the webview's resource table, where
/// the plugin's own `download` and `install` find it.
#[tauri::command]
pub async fn check_update<R: Runtime>(
    webview: Webview<R>,
    settings: State<'_, SettingsStore>,
    timeout_ms: u64,
) -> Res<Checked> {
    // `main` loads the plugin only without a blocker, and the builder needs it.
    if let Some(why) = current_blocker() {
        return Err(format!("This copy can't update itself: {why}."));
    }
    let channel = settings.get().update_channel;
    let current = webview.package_info().version.clone();
    let endpoints = channel
        .endpoints()
        .iter()
        .map(|e| Url::parse(e))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let timeout = Duration::from_millis(timeout_ms.clamp(*TIMEOUT_MS.start(), *TIMEOUT_MS.end()));
    let updater = webview
        .updater_builder()
        .endpoints(endpoints)
        .map_err(|e| e.to_string())?
        .version_comparator(move |current, release| accepts(channel, &current, &release.version))
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    let update = update.map(|u| {
        let to_stable =
            Version::parse(&u.version).is_ok_and(|remote| to_stable(channel, &current, &remote));
        Found {
            current_version: u.current_version.clone(),
            version: u.version.clone(),
            raw_json: u.raw_json.clone(),
            to_stable,
            rid: webview.resources_table().add(u),
        }
    });
    Ok(Checked { channel, update })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "/home/friend/Apps/AudioMosh_0.2.0_amd64.AppImage";
    const MOUNT: &str = "/tmp/.mount_AudioMa1b2c3";
    const INSIDE: &str = "/tmp/.mount_AudioMa1b2c3/usr/bin/audiomosh-app";

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    /// Whether a build running `current` on `channel` takes `remote`.
    fn takes(channel: Channel, current: &str, remote: &str) -> bool {
        accepts(channel, &v(current), &v(remote))
    }

    #[test]
    fn a_dev_build_on_the_stable_channel_goes_back_to_stable() {
        use Channel::Stable;
        // The release it grew from, and any newer one.
        assert!(takes(Stable, "0.3.1-dev.40", "0.3.0"));
        assert!(takes(Stable, "0.3.1-dev.40", "0.3.1"));
        assert!(takes(Stable, "0.3.1-dev.40", "0.4.0"));
        // Never further back, so a replayed old latest.json cannot roll it back.
        assert!(!takes(Stable, "0.3.1-dev.40", "0.2.0"));
        assert!(!takes(Stable, "0.3.1-dev.40", "0.2.9"));
        assert!(!takes(Stable, "1.0.1-dev.3", "0.9.9"));
        // A prerelease with patch 0 grew from no release this rule can name.
        assert!(!takes(Stable, "0.4.0-rc.1", "0.3.0"));
        // Each is a way back to stable, worded as such.
        assert!(to_stable(Stable, &v("0.3.1-dev.40"), &v("0.3.0")));
        assert!(to_stable(Stable, &v("0.3.1-dev.40"), &v("0.4.0")));
        assert!(!to_stable(Stable, &v("0.3.0"), &v("0.4.0")));
        assert!(!to_stable(Channel::Dev, &v("0.3.1-dev.40"), &v("0.3.0")));
        // A release candidate installed by hand is no dev build: its release is an update.
        assert!(takes(Stable, "0.4.0-rc.1", "0.4.0"));
        assert!(!to_stable(Stable, &v("0.4.0-rc.1"), &v("0.4.0")));
        assert!(!takes(Stable, "0.3.1-rc.1", "0.3.0"));
    }

    #[test]
    fn a_stable_build_never_goes_to_an_older_stable() {
        for channel in [Channel::Stable, Channel::Dev] {
            assert!(!takes(channel, "0.3.0", "0.2.0"), "{channel:?}");
            assert!(!takes(channel, "0.3.0", "0.3.0"), "{channel:?}");
            assert!(takes(channel, "0.3.0", "0.3.1"), "{channel:?}");
        }
    }

    #[test]
    fn a_dev_build_never_goes_to_an_older_dev_build() {
        for channel in [Channel::Stable, Channel::Dev] {
            assert!(
                !takes(channel, "0.3.1-dev.40", "0.3.1-dev.39"),
                "{channel:?}"
            );
            assert!(
                !takes(channel, "0.3.1-dev.40", "0.3.1-dev.40"),
                "{channel:?}"
            );
            assert!(
                !takes(channel, "0.4.1-dev.2", "0.3.1-dev.90"),
                "{channel:?}"
            );
        }
        assert!(takes(Channel::Dev, "0.3.1-dev.40", "0.3.1-dev.41"));
        assert!(takes(Channel::Dev, "0.3.1-dev.40", "0.4.1-dev.41"));
    }

    #[test]
    fn the_dev_channel_takes_dev_builds_and_never_goes_back_to_stable() {
        assert!(takes(Channel::Dev, "0.3.0", "0.3.1-dev.5"));
        assert!(!takes(Channel::Dev, "0.3.1-dev.40", "0.3.0"));
        // A stable release newer than the dev build is an update on either channel.
        assert!(takes(Channel::Dev, "0.3.1-dev.40", "0.3.1"));
    }

    #[test]
    fn the_stable_channel_takes_stable_versions_only() {
        assert!(!takes(Channel::Stable, "0.3.0", "0.3.1-dev.5"));
        assert!(!takes(Channel::Stable, "0.3.0", "0.4.0-rc.1"));
        assert!(!takes(Channel::Stable, "0.3.1-dev.5", "0.3.1-dev.6"));
    }

    #[test]
    fn each_channel_has_its_own_feed() {
        assert_eq!(Channel::default(), Channel::Stable);
        assert_eq!(
            Channel::Stable.endpoints(),
            ["https://github.com/OneEyeTurner/AudioMosh/releases/latest/download/latest.json"]
        );
        // Never dev/latest.json: the retired AudioMosh Dev app reads that one. The platform's
        // own manifest comes first, and publish-dev.sh names it update-<os>-<cpu>.json.
        assert_eq!(
            Channel::Dev.endpoints(),
            [
                "https://github.com/OneEyeTurner/AudioMosh/releases/download/dev/update-{{target}}-{{arch}}.json",
                "https://github.com/OneEyeTurner/AudioMosh/releases/download/dev/update.json"
            ]
        );
        for c in [Channel::Stable, Channel::Dev] {
            for endpoint in c.endpoints() {
                Url::parse(endpoint).unwrap();
            }
        }
        // The config names the stable feed too, and one key signs both.
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &conf["plugins"]["updater"];
        assert_eq!(updater["endpoints"], serde_json::json!([STABLE_ENDPOINT]));
        assert!(updater["pubkey"].as_str().is_some_and(|k| !k.is_empty()));
        assert_eq!(updater["requireSignedVersion"], true);
        // Going back to stable on Windows runs an older installer, which must not refuse.
        assert_eq!(conf["bundle"]["windows"]["allowDowngrades"], true);
    }

    #[test]
    fn the_channel_reads_and_writes_as_lowercase_words() {
        assert_eq!(serde_json::to_string(&Channel::Dev).unwrap(), r#""dev""#);
        let c: Channel = serde_json::from_str(r#""stable""#).unwrap();
        assert_eq!(c, Channel::Stable);
        assert!(serde_json::from_str::<Channel>(r#""prod""#).is_err());
    }

    #[test]
    fn one_app_identity_for_every_build() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], "dev.audiomosh.desktop");
        assert_eq!(conf["productName"], "AudioMosh");
    }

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
}

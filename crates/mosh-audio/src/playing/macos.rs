//! macOS: Spotify, Music and iTunes through AppleScript, run by `/usr/bin/osascript`.
//!
//! MediaRemote, which once named what any app played, refuses apps outside Apple since macOS
//! 15.4. AppleScript asks one app at a time, so only the players [`osa::PLAYERS`] lists show a
//! song. The first ask makes macOS prompt for permission to control the player
//! (`NSAppleEventsUsageDescription`); until the user allows it the script fails, and the share
//! shows no song.

use std::time::Duration;

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;

use super::osa::{self, Player};
use super::{MAX_ART_SOURCE, Now, PlayingError, Target, shows_paused};
use crate::capture;

const OSASCRIPT: &str = "/usr/bin/osascript";
/// A player that does not answer within this shows no song this time.
const TIMEOUT: Duration = Duration::from_secs(3);
/// All the players of one read, inside the watcher's 5 s limit.
const BUDGET: Duration = Duration::from_secs(4);
/// A song's three fields, an art URL, and its position and duration.
const MAX_NOW: usize = 64 * 1024;

/// Asks only the players that run, which also keeps a script from launching one. The script
/// names the app, so it compiles only against an app that is installed.
pub fn read(target: &Target) -> Result<Option<Now>, PlayingError> {
    // Only to match an app share by bundle id, so a failure falls back to names.
    let apps = capture::list_apps().unwrap_or_default();
    let players: Vec<&'static Player> = osa::candidates(target, &apps)
        .into_iter()
        .filter(|p| running(p.bundle))
        .collect();
    // One script answers state and song together, so a paused song that does not show costs
    // nothing more to drop.
    let paused_shows = shows_paused(target);
    osa::first_song(&players, BUDGET, |p, left| {
        let out = osa::run(
            OSASCRIPT,
            &[],
            &osa::now_script(p),
            TIMEOUT.min(left),
            MAX_NOW,
        )?;
        Ok(osa::parse_now(&out, p).filter(|n| !n.song.paused || paused_shows))
    })
    .map_err(|e| PlayingError::Backend(e.to_string()))
}

pub fn script_art(bundle: &str) -> Result<Vec<u8>, PlayingError> {
    if !running(bundle) {
        return Err(PlayingError::Backend("the player quit".into()));
    }
    // Hex, two characters a byte, in `«data XXXX…»`.
    let max = MAX_ART_SOURCE * 2 + 64;
    let out = osa::run(OSASCRIPT, &[], &osa::art_script(bundle), TIMEOUT, max)
        .map_err(|e| PlayingError::Backend(e.to_string()))?;
    osa::parse_data(&out, MAX_ART_SOURCE)
        .ok_or_else(|| PlayingError::Backend("the player gave no artwork".into()))
}

fn running(bundle: &str) -> bool {
    autoreleasepool(|_| {
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle))
            .count()
            > 0
    })
}

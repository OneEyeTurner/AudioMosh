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
use super::{Found, MAX_ART_SOURCE, PlayingError, Target};
use crate::capture;

const OSASCRIPT: &str = "/usr/bin/osascript";
/// A player that does not answer within this shows no song this time.
const TIMEOUT: Duration = Duration::from_secs(3);
/// A song's three fields and an art URL.
const MAX_NOW: usize = 64 * 1024;

pub fn read(target: &Target) -> Result<Option<Found>, PlayingError> {
    // Only to match an app share by bundle id, so a failure falls back to names.
    let apps = capture::list_apps().unwrap_or_default();
    for p in osa::candidates(target, &apps) {
        if let Some(song) = ask(p)? {
            return Ok(Some(song));
        }
    }
    Ok(None)
}

/// The script names the app, so it compiles only against an app that is installed. It runs only
/// while the app runs, which also keeps it from launching the app.
fn ask(p: &'static Player) -> Result<Option<Found>, PlayingError> {
    if !running(p.bundle) {
        return Ok(None);
    }
    let out = osa::run(OSASCRIPT, &[], &osa::now_script(p), TIMEOUT, MAX_NOW)
        .map_err(PlayingError::Backend)?;
    Ok(osa::parse_now(&out, p))
}

pub fn script_art(bundle: &str) -> Result<Vec<u8>, PlayingError> {
    if !running(bundle) {
        return Err(PlayingError::Backend("the player quit".into()));
    }
    // Hex, two characters a byte, in `«data XXXX…»`.
    let max = MAX_ART_SOURCE * 2 + 64;
    let out = osa::run(OSASCRIPT, &[], &osa::art_script(bundle), TIMEOUT, max)
        .map_err(PlayingError::Backend)?;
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

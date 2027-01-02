//! Whether a Mac can silence a player for "Hear it with the room", and what happens to the player
//! when AudioMosh dies while it is silenced.
//!
//! A process tap set to `CATapMutedWhenTapped` should keep the player off the speakers while
//! AudioMosh reads the tap, and still hand over its sound. [`run`] reads the tap of a share
//! unmuted, muted and unmuted again. Nothing on macOS says whether the speakers went quiet: a tap
//! hears an app before the output device, and one project found that `ProcessIsAudible` and the
//! device's process mute do not follow a tap's mute. So the person who listens says it ([`Heard`]),
//! and [`judge`] puts the two together.
//!
//! [`crash`] kills this process while the player is silenced. Apple does not say what becomes of
//! the player then, and one project reports that it stays silent.
//!
//! The rules are here, so their tests run on every OS. Only macOS runs the tests themselves
//! (`capture::macos::probe`).

use std::convert::Infallible;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use super::{SONG_MOVES_DB, STEP_DB, TOO_QUIET_DB, TestError};
use crate::capture::AppMatch;

/// What macOS needs for a process tap. `AudioHardwareCreateProcessTap` arrived in 14.2.
pub const TOO_OLD: &str = "This test needs macOS 14.2 or later. Update macOS to run it.";
/// Under this a tap delivered zeros. macOS hands them over when it may not record audio, and so
/// does a paused player.
const NOTHING_DB: f64 = -150.0;
/// A tap that falls this far with the mute lost the player. No song is taken for that.
const TAP_LOST_DB: f64 = -20.0;

/// The player's level in the tap, in dB of full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub before_db: f64,
    pub muted_db: f64,
    pub after_db: f64,
}

impl Levels {
    /// How the mute changed the level, against the mean of the readings around it.
    pub fn change_db(&self) -> f64 {
        self.muted_db - (self.before_db + self.after_db) / 2.0
    }
}

/// The answer to "Did the music go silent?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Heard {
    /// Yes, and it is back.
    Silence,
    /// No, it played on.
    Music,
    /// Yes, and it is still silent.
    StillSilent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Silent at the speakers, at full level in the tap, and back.
    Works,
    /// The player did not come back with the end of the tap.
    StaysSilent,
    /// The tap held its level, and the person still heard the player.
    NotSilenced,
    /// The tap lost the player with the mute.
    TapLost,
    /// The tap delivered zeros, so nothing was muted.
    NoSound,
    TooQuiet,
    SongChanged,
    Unclear,
}

impl Verdict {
    /// What to tell the person who ran the test.
    pub fn says(self) -> &'static str {
        match self {
            Verdict::Works => {
                "Silencing works on this Mac. The player went silent at your speakers and AudioMosh still heard it at its full level."
            }
            Verdict::StaysSilent => {
                "The player went silent and did not come back. Quit AudioMosh. If the player is still silent, quit it too and open it again. Then send the log."
            }
            Verdict::NotSilenced => {
                "AudioMosh asked macOS to silence the player, and you still heard it. Close other apps that play sound and test again, or try another player."
            }
            Verdict::TapLost => {
                "AudioMosh stopped hearing the player while it was silenced. Silencing does not work on this Mac yet."
            }
            Verdict::NoSound => {
                "AudioMosh heard nothing from that app, so it did not silence it. If the music is playing, macOS does not let AudioMosh record audio yet. Turn AudioMosh on in System Settings, Privacy & Security, Screen & System Audio Recording. Then test again."
            }
            Verdict::TooQuiet => {
                "The music was too quiet or paused to tell. Play something louder and test again."
            }
            Verdict::SongChanged => {
                "The music got much louder or quieter during the test, so the test cannot tell. Pick a song with a steady level and test again."
            }
            Verdict::Unclear => {
                "The numbers fit no answer. Send the log, and test again with another song if you can."
            }
        }
    }
}

/// Why a player at `before_db` must not be muted: the test could not tell a tap that goes quiet.
pub fn refusal(before_db: f64) -> Option<Verdict> {
    if before_db < NOTHING_DB {
        Some(Verdict::NoSound)
    } else if before_db < TOO_QUIET_DB {
        Some(Verdict::TooQuiet)
    } else {
        None
    }
}

/// What the tap's levels and the person's ears say together.
pub fn judge(levels: Levels, heard: Heard) -> Verdict {
    if heard == Heard::StillSilent {
        return Verdict::StaysSilent;
    }
    if levels.before_db < TOO_QUIET_DB || levels.after_db < TOO_QUIET_DB {
        return Verdict::TooQuiet;
    }
    if (levels.before_db - levels.after_db).abs() > SONG_MOVES_DB {
        return Verdict::SongChanged;
    }
    let change_db = levels.change_db();
    if change_db <= TAP_LOST_DB {
        Verdict::TapLost
    } else if change_db.abs() > STEP_DB {
        Verdict::Unclear
    } else if heard == Heard::Music {
        Verdict::NotSilenced
    } else {
        Verdict::Works
    }
}

/// The names of a tap and of the aggregate device that reads it. Both are random UUIDs, so they
/// find exactly these two again after a crash, in case macOS kept them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uids {
    pub tap: String,
    pub device: String,
}

/// What [`run`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measured {
    /// Nothing was muted, and why.
    Refused(Verdict),
    /// The player was muted and is not any more. [`judge`] needs the person's answer.
    Muted(Levels),
}

/// Whether this Mac has process taps. False on every other OS.
pub fn supported() -> bool {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::can_tap();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The version and the build of macOS, for the log.
pub fn system() -> String {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::system();
    #[cfg(not(target_os = "macos"))]
    std::env::consts::OS.into()
}

/// Mutes the player that `app` matches through a tap of its own for about 4 s, in a test of about
/// 9 s, and logs every number. `record` gets the names of the tap before the mute, and stops the
/// test by returning false. `stop` ends it early. However it ends, the tap is destroyed first.
pub fn run(
    app: &[AppMatch],
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Measured, TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::run(app, record, stop);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, record, stop);
        Err(TestError::Unsupported)
    }
}

/// Mutes the player as [`run`] does, and after 4 s kills this process with SIGKILL. It returns only
/// when it did not: then the tap is destroyed.
pub fn crash(
    app: &[AppMatch],
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Infallible, TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::crash(app, record, stop);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, record, stop);
        Err(TestError::Unsupported)
    }
}

/// Destroys what a dead process left of a tap, if macOS kept any of it and shows it to this one,
/// and logs what it found. A second call finds nothing.
pub fn remove_left(uids: &Uids) {
    #[cfg(target_os = "macos")]
    crate::capture::macos::probe::remove_left(uids);
    #[cfg(not(target_os = "macos"))]
    let _ = uids;
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: Levels = Levels {
        before_db: -18.0,
        muted_db: -19.5,
        after_db: -17.0,
    };

    #[test]
    fn a_silent_player_at_full_level_in_the_tap_works() {
        assert_eq!(judge(LEVELS, Heard::Silence), Verdict::Works);
        for off in [-3.9, 3.9] {
            let muted_db = -17.5 + off;
            let levels = Levels { muted_db, ..LEVELS };
            assert_eq!(judge(levels, Heard::Silence), Verdict::Works, "{off} dB");
        }
    }

    #[test]
    fn a_player_the_person_still_heard_is_not_silenced() {
        assert_eq!(judge(LEVELS, Heard::Music), Verdict::NotSilenced);
    }

    #[test]
    fn a_player_that_stays_silent_is_said_whatever_the_levels() {
        let ended = Levels {
            after_db: -200.0,
            ..LEVELS
        };
        for levels in [LEVELS, ended] {
            assert_eq!(judge(levels, Heard::StillSilent), Verdict::StaysSilent);
        }
    }

    #[test]
    fn a_tap_that_goes_quiet_with_the_mute_is_lost() {
        for muted_db in [-200.0, -60.0] {
            let levels = Levels { muted_db, ..LEVELS };
            for heard in [Heard::Silence, Heard::Music] {
                assert_eq!(judge(levels, heard), Verdict::TapLost, "{muted_db} dB");
            }
        }
    }

    #[test]
    fn a_level_between_the_answers_is_unclear() {
        for muted_db in [-25.0, -10.0] {
            let levels = Levels { muted_db, ..LEVELS };
            assert_eq!(judge(levels, Heard::Silence), Verdict::Unclear);
        }
    }

    #[test]
    fn a_song_that_ends_or_jumps_is_no_answer() {
        let after = |after_db| Levels { after_db, ..LEVELS };
        assert_eq!(judge(after(-200.0), Heard::Silence), Verdict::TooQuiet);
        assert_eq!(judge(after(-27.0), Heard::Silence), Verdict::SongChanged);
    }

    #[test]
    fn a_player_the_tap_does_not_hear_is_never_muted() {
        assert_eq!(refusal(-200.0), Some(Verdict::NoSound));
        assert_eq!(refusal(-60.0), Some(Verdict::TooQuiet));
        assert_eq!(refusal(-30.0), None);
    }
}

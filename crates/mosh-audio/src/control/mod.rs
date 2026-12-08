//! Pausing or muting the app a member shares, for the stage hand-off, and pressing its player's
//! media keys for the room.
//!
//! `mosh_core::handoff` decides when. This module only does it, where the OS allows: on Linux,
//! players pause and take Next, Previous and Play/Pause through MPRIS, and apps mute through their
//! PipeWire streams. macOS and Windows support nothing yet: `support` says so, and `can` and
//! `press` return `Unsupported`. Every call blocks, for up to a second or so per
//! player that does not answer, so callers on an async runtime run them on a blocking thread.
//! Nothing here touches AudioMosh's own playback: its own streams and players are always left out.

use serde::{Deserialize, Serialize};

pub use mosh_core::handoff::Support;
pub use mosh_core::remote::{Can, MediaAction};

use crate::capture::{AppMatch, CaptureTarget};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod players;
#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(not(target_os = "linux"))]
use unsupported as sys;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("pausing and muting apps is not supported on this system")]
    Unsupported,
    /// The player or the system did not answer in time. The call may still land.
    #[error("the player did not answer in time")]
    Timeout,
    #[error("{0}")]
    Backend(String),
}

/// What a share captures, as the hand-off sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Apps(Vec<AppMatch>),
    /// Everything but these apps. It cannot be muted without muting the whole system.
    Everything {
        except: Vec<AppMatch>,
    },
}

impl Target {
    /// `None` for an input device: there is no app to pause or mute.
    pub fn of(capture: &CaptureTarget) -> Option<Target> {
        match capture {
            CaptureTarget::Apps(m) => Some(Target::Apps(m.clone())),
            CaptureTarget::EverythingExcept(m) => Some(Target::Everything { except: m.clone() }),
            CaptureTarget::Device(_) => None,
        }
    }
}

/// A media player AudioMosh paused: its bus name, and the connection that owned the name then,
/// so a player that quit and started again is never resumed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerRef {
    pub name: String,
    pub owner: String,
}

/// The players one pause stopped.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Paused {
    pub players: Vec<PlayerRef>,
}

/// One mute of an app: the app, the streams AudioMosh muted, and those the user had muted
/// already, which an unmute leaves alone. Stream ids are the audio server's and are reused once
/// a stream closes, so after a restart only `apps` is reliable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Muted {
    pub apps: Vec<AppMatch>,
    pub ours: Vec<u32>,
    pub theirs: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeResult {
    /// Each player left to resume plays again.
    Resumed,
    /// None was left: the user resumed, stopped or quit each one.
    Nothing,
    /// These players are still paused, and did not answer or would not play. The others were
    /// resumed or let go. Try these again.
    Failed(Paused),
}

/// How a media key went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressResult {
    /// The player took it.
    Done,
    /// The share has no player now.
    NoPlayer,
    /// The player cannot do that now, or answered with an error.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseResult {
    Paused(Paused),
    /// A player of the app was found, and none of them was playing.
    NotPlaying,
    /// No player of the app was found, or one plays and cannot be paused.
    Unable,
}

pub fn support(target: &Target) -> Support {
    sys::support(target)
}

/// Pauses the target's players that are playing.
pub fn pause(target: &Target) -> Result<PauseResult, ControlError> {
    sys::pause(target)
}

/// Plays the players of `paused` that are still paused and still the same process.
pub fn resume(paused: &Paused) -> Result<ResumeResult, ControlError> {
    sys::resume(paused)
}

/// Forgets the players of `paused` that the user resumed, stopped or quit. Returns false when
/// none is left.
pub fn check_paused(paused: &mut Paused) -> Result<bool, ControlError> {
    sys::check_paused(paused)
}

/// Mutes the target app's streams. Refuses a share of everything. Before anything changes,
/// `record` gets the mute about to happen: the streams it mutes and those the user had muted
/// already. When `record` returns false, nothing is muted.
pub fn mute(
    target: &Target,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    sys::mute(target, record)
}

/// Mutes the streams the app opened since. Returns false when the user unmuted one that
/// AudioMosh had muted.
pub fn check_muted(muted: &mut Muted) -> Result<bool, ControlError> {
    sys::check_muted(muted)
}

/// Unmutes what `muted` muted, and any new stream of the app that came up muted. Returns how many
/// streams the app has now: with none, the audio server may still hold the mute for the app's
/// next stream.
pub fn unmute(muted: &Muted) -> Result<usize, ControlError> {
    sys::unmute(muted)
}

/// What the share's player can do now: the player [`press`] would press, so the room's buttons
/// match what a press does. Nothing when the share has no player.
pub fn can(target: &Target) -> Result<Can, ControlError> {
    sys::can(target)
}

/// Presses `action` on the share's player: of the players `target` matches, as the hand-off
/// matches them, the first that plays, else the first that is paused. Never on any other player
/// on the machine, and never on AudioMosh's own.
pub fn press(target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
    sys::press(target, action)
}

#[cfg(test)]
mod live {
    use super::*;

    /// Presses Next on the player of the app `MOSH_TEST_PLAYER` names, as a share of that app
    /// would, and checks that its song changes. It plays no sound of its own: the player moves to
    /// its next track and plays on where it played. With the player open and playing a list:
    /// `MOSH_TEST_PLAYER=spotify cargo test -p mosh-audio --lib control::live -- --ignored --nocapture`
    #[test]
    #[ignore = "presses Next on this machine's real player"]
    fn live_presses_next_on_the_shared_player() {
        let name = std::env::var("MOSH_TEST_PLAYER")
            .expect("set MOSH_TEST_PLAYER to the player app's name, such as spotify");
        let target = Target::Apps(vec![AppMatch::Name(name)]);
        let offers = can(&target).expect("read what the player offers");
        eprintln!("the player offers {offers:?}");
        assert!(offers.next, "the player offers no Next");
        let title = || {
            crate::playing::read(&target)
                .ok()
                .flatten()
                .map(|f| f.title)
        };
        let before = title();
        let pressed = press(&target, MediaAction::Next).expect("press Next");
        assert_eq!(pressed, PressResult::Done);
        let changed = (0..20).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            title() != before
        });
        eprintln!("{before:?} -> {:?}", title());
        assert!(changed, "the song did not change");
    }
}

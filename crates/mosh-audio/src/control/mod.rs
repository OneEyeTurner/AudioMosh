//! Pausing or muting the app a member shares, for the stage hand-off, and pressing its player's
//! media keys for the room.
//!
//! `mosh_core::handoff` decides when, and the room's media keys ask for a press. This module only
//! does it, where the OS allows:
//!
//! - Linux: players pause, play and take Next, Previous and Play/Pause through MPRIS, apps mute
//!   through their PipeWire streams, and a player's move to its next song is an MPRIS signal.
//! - Windows: media sessions (SMTC) do the same, apps mute through their audio sessions.
//! - macOS 14.2 and later: Spotify and Music do the same through AppleScript, and an app share
//!   mutes through its process tap.
//!
//! `media` and `mixer` hold the rules every OS shares, `support` says what this one can do, and
//! other systems support nothing. Every call blocks, for up to a second or two per player that
//! does not answer, so callers on an async runtime run them on a blocking thread. Nothing here
//! touches AudioMosh's own playback: its own streams and players are always left out.

use serde::{Deserialize, Serialize};

pub use mosh_core::handoff::Support;
pub use mosh_core::remote::{Can, MediaAction};

use crate::capture::{AppMatch, CaptureTarget};

// Pure, so tests on every OS build it.
#[cfg(any(target_os = "macos", test))]
mod apple;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
pub(crate) mod media;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
pub(crate) mod mixer;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod players;
// Pure, so tests on every OS build it.
#[cfg(any(target_os = "windows", test))]
mod smtc;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
mod unsupported;
#[cfg(target_os = "windows")]
pub(crate) mod windows;
#[cfg(target_os = "windows")]
use self::windows as sys;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(target_os = "macos")]
use macos as sys;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
use unsupported as sys;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("pausing and muting apps is not supported on this system")]
    Unsupported,
    /// The player or the system did not answer in time. The call may still land.
    #[error("the player did not answer in time")]
    Timeout,
    /// macOS's audio system did not answer. The app may be silent until it does.
    #[error("{}", crate::silencing::tap::MUTE_NOT_ANSWERED)]
    NotAnswering,
    /// Mutes of shared apps went unanswered before, so this run asks macOS for none any more.
    #[error("{}", crate::silencing::tap::MUTES_OFF)]
    MutesOff,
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

    /// The target for the log. It leaves out the names apps give themselves: on Windows mpv puts
    /// its song's title there.
    pub fn for_log(&self) -> String {
        let (kind, ms) = match self {
            Target::Apps(ms) => ("apps", ms),
            Target::Everything { except } => ("everything except", except),
        };
        let app = |m: &AppMatch| match m {
            AppMatch::Binary(b) => b.clone(),
            AppMatch::Name(_) => "(a name)".into(),
        };
        let apps: Vec<String> = ms.iter().map(app).collect();
        format!("{kind} [{}]", apps.join(", "))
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

/// How far an unmute got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmuted {
    /// Every stream was read. How many the apps have now: with none, the audio server may still
    /// hold the mute for the app's next stream.
    Whole(usize),
    /// A part of the audio server could not be read, such as one output device on Windows, and
    /// the apps' streams that were read are unmuted. What that part may still hold: the same
    /// mute, with the streams read moved to `theirs`, since a mute on one of them from now on is
    /// the user's. Never when no stream of the apps was read: that is an error.
    Part(Muted),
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
pub enum PlayResult {
    /// A paused player of the share plays now.
    Played,
    /// Nothing to start: a player of the share plays already, none is paused, or the share is of
    /// everything.
    Nothing,
    /// A paused player would not play or did not answer, and none started.
    Unable,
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

/// The share was picked for the stage: plays the share's players that are paused, whoever paused
/// them, unless one of them plays already. A stopped player is left alone. Only an app share's own
/// players count: a share of everything plays nothing, since that would start every paused player
/// on the machine.
pub fn play(target: &Target) -> Result<PlayResult, ControlError> {
    sys::play(target)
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

/// Unmutes what `muted` muted, and any new stream of the app that came up muted. On macOS the
/// stream is the share's tap and the mute ends with it, so this is never `Whole(0)` there.
pub fn unmute(muted: &Muted) -> Result<Unmuted, ControlError> {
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

/// A player's move to its next song, as the player's own event tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongStart {
    pub player: PlayerRef,
    /// The song's id in the player (MPRIS `mpris:trackid`), when it gives a real one.
    pub track: Option<String>,
}

/// A running watch for [`SongStart`]s. Dropping it ends the watch.
pub struct SongWatch {
    _guard: Box<dyn std::any::Any + Send>,
}

impl SongWatch {
    /// A watch that ends when `guard` drops.
    pub fn new(guard: Box<dyn std::any::Any + Send>) -> SongWatch {
        SongWatch { _guard: guard }
    }
}

/// Calls `on_start` each time a player of `target` moves to its next song, from a thread of the
/// watch. `Unsupported` where the system tells no such event: Windows and macOS for now. Also for
/// a share of everything.
pub fn watch_songs(
    target: &Target,
    on_start: Box<dyn Fn(SongStart) + Send>,
) -> Result<SongWatch, ControlError> {
    if !matches!(target, Target::Apps(_)) {
        return Err(ControlError::Unsupported);
    }
    #[cfg(target_os = "linux")]
    {
        linux::watch_songs(target, on_start)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (target, on_start);
        Err(ControlError::Unsupported)
    }
}

/// The pause at a song's boundary: pauses the target's players that play, as `pause` does, and
/// puts `start.player`'s new song at its start where `handoff::at_start` says `Rewind`.
/// `NotPlaying`, with nothing changed, when `start.player` does not play, plays another song than
/// `start.track` by now, or is past the start. `Unable` when it is not one of the target's players.
pub fn pause_at_start(target: &Target, start: &SongStart) -> Result<PauseResult, ControlError> {
    #[cfg(target_os = "linux")]
    {
        linux::pause_at_start(target, start)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (target, start);
        Err(ControlError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_of_everything_has_no_song_watch() {
        let everything = Target::Everything { except: vec![] };
        assert!(matches!(
            watch_songs(&everything, Box::new(|_| {})),
            Err(ControlError::Unsupported)
        ));
    }
}

//! Linux: players pause and play through MPRIS on the session bus, apps mute through their
//! PipeWire streams.

pub(crate) mod mpris;
mod mute;
mod songs;
#[cfg(test)]
pub(crate) mod testbus;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::Duration;

use super::super::capture::{self, AppInfo, AppMatch, CaptureTarget, selected};
use super::media;
use super::mixer;
use super::players::{self, PlayerInfo, Procs};
use super::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult, SongStart, SongWatch, Support, Target, Unmuted,
};
use mpris::{Bus, ZBus};
use mute::Pw;

pub fn support(target: &Target) -> Support {
    Support {
        pause: true,
        mute: matches!(target, Target::Apps(_)),
    }
}

/// `/proc`.
struct ProcFs;

impl Procs for ProcFs {
    fn parent(&self, pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // "pid (comm) state ppid ...": the command name may hold spaces and parentheses.
        let rest = stat.get(stat.rfind(')')? + 2..)?;
        rest.split(' ').nth(1)?.parse().ok()
    }

    fn exe(&self, pid: u32) -> Option<String> {
        let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        let name = Path::new(&path).file_name()?.to_str()?;
        Some(name.trim_end_matches(" (deleted)").to_owned())
    }

    fn comm(&self, pid: u32) -> Option<String> {
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some(comm.trim_end_matches('\n').to_owned())
    }
}

/// A PipeWire server that does not answer within this is given up on.
const PW_TIMEOUT: Duration = Duration::from_secs(2);

/// The streams of the apps `matches` picks, AudioMosh's own left out.
fn streams_of(matches: &[AppMatch]) -> Result<Vec<AppInfo>, ControlError> {
    let apps = capture::linux::apps_within(PW_TIMEOUT)
        .map_err(|e| ControlError::Backend(e.to_string()))?;
    let picked = selected(
        &apps,
        &CaptureTarget::Apps(matches.to_vec()),
        std::process::id(),
    );
    Ok(apps
        .into_iter()
        .filter(|a| picked.contains(&a.node))
        .collect())
}

/// The players among `all` that `target` captures, AudioMosh's own left out.
pub(crate) fn matched<'p>(
    all: &'p [PlayerInfo],
    target: &Target,
) -> Result<Vec<&'p PlayerInfo>, ControlError> {
    let own = std::process::id();
    Ok(match target {
        Target::Apps(matches) => {
            players::for_apps(all, &streams_of(matches)?, matches, &ProcFs, own)
        }
        Target::Everything { except } => {
            players::all_but(all, &streams_of(except)?, except, &ProcFs, own)
        }
    })
}

/// The players among `all` that `target` captures, as the hand-off records them.
fn refs(all: &[PlayerInfo], target: &Target) -> Result<Vec<PlayerRef>, ControlError> {
    Ok(matched(all, target)?
        .into_iter()
        .map(PlayerInfo::player_ref)
        .collect())
}

pub fn pause(target: &Target) -> Result<PauseResult, ControlError> {
    let bus = ZBus::session()?;
    let all = bus.players()?;
    Ok(media::pause(&bus, &refs(&all, target)?))
}

pub fn watch_songs(
    target: &Target,
    on_start: Box<dyn Fn(SongStart) + Send>,
) -> Result<SongWatch, ControlError> {
    let target = target.clone();
    let watching = songs::watch(
        ZBus::session,
        Box::new(move |all| refs(all, &target)),
        on_start,
    )?;
    Ok(SongWatch::new(Box::new(watching)))
}

pub fn pause_at_start(target: &Target, start: &SongStart) -> Result<PauseResult, ControlError> {
    let bus = ZBus::session()?;
    let all = bus.players()?;
    songs::pause_at_start_on(&bus, &refs(&all, target)?, start)
}

pub fn play(target: &Target) -> Result<PlayResult, ControlError> {
    let Target::Apps(matches) = target else {
        return Ok(PlayResult::Nothing);
    };
    let bus = ZBus::session()?;
    let all = bus.players()?;
    let streams = streams_of(matches)?;
    let ours: Vec<PlayerRef> =
        players::to_play(&all, &streams, matches, &ProcFs, std::process::id())
            .into_iter()
            .map(PlayerInfo::player_ref)
            .collect();
    Ok(media::play(&bus, &ours))
}

/// The players the room's keys reach. For an app share, those a pick may play: a browser-style
/// player matched only by name may be another app's. For a share of everything, every player but
/// the excluded apps', since the room hears them all.
pub(crate) fn pressable<'p>(
    all: &'p [PlayerInfo],
    target: &Target,
) -> Result<Vec<&'p PlayerInfo>, ControlError> {
    match target {
        Target::Apps(matches) => Ok(players::to_play(
            all,
            &streams_of(matches)?,
            matches,
            &ProcFs,
            std::process::id(),
        )),
        Target::Everything { .. } => matched(all, target),
    }
}

/// [`pressable`], as the shared rules take players.
fn pressable_refs(all: &[PlayerInfo], target: &Target) -> Result<Vec<PlayerRef>, ControlError> {
    Ok(pressable(all, target)?
        .into_iter()
        .map(PlayerInfo::player_ref)
        .collect())
}

pub fn can(target: &Target) -> Result<Can, ControlError> {
    let bus = ZBus::session()?;
    let all = bus.players()?;
    Ok(media::can(&bus, &pressable_refs(&all, target)?))
}

pub fn press(target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
    let bus = ZBus::session()?;
    let all = bus.players()?;
    media::press(&bus, &pressable_refs(&all, target)?, action)
}

pub fn resume(paused: &Paused) -> Result<ResumeResult, ControlError> {
    Ok(media::resume(&ZBus::session()?, paused))
}

pub fn check_paused(paused: &mut Paused) -> Result<bool, ControlError> {
    Ok(media::check(&ZBus::session()?, paused))
}

pub fn mute(
    target: &Target,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    match target {
        Target::Apps(matches) => mixer::mute(&Pw, matches, std::process::id(), record),
        Target::Everything { .. } => Err(ControlError::Unsupported),
    }
}

pub fn check_muted(muted: &mut Muted) -> Result<bool, ControlError> {
    mixer::check(&Pw, muted, std::process::id())
}

pub fn unmute(muted: &Muted) -> Result<Unmuted, ControlError> {
    mixer::unmute(&Pw, muted, std::process::id())
}

#[cfg(test)]
mod live {
    use super::*;
    use crate::capture::{AppMatch, discord_share_active};
    use crate::control::MediaAction;

    /// Presses Next on the player of the app `MOSH_TEST_PLAYER` names, as a share of that app
    /// would, and checks that its song changes. It never starts sound: it refuses while a Discord
    /// share with audio is live and unless the player plays already, so the player only moves to
    /// its next track where it plays. With the player playing a list:
    /// `MOSH_TEST_PLAYER=spotify cargo test -p mosh-audio --lib control::linux::live -- --ignored --nocapture`
    #[test]
    #[ignore = "presses Next on this machine's real player"]
    fn live_presses_next_on_the_shared_player() {
        assert!(
            !discord_share_active(),
            "a Discord share with audio is live, or PipeWire cannot be read"
        );
        let name = std::env::var("MOSH_TEST_PLAYER")
            .expect("set MOSH_TEST_PLAYER to the player app's name, such as spotify");
        let target = Target::Apps(vec![AppMatch::Name(name)]);
        let bus = ZBus::session().expect("the session bus");
        let all = bus.players().expect("the players on the bus");
        let ours = pressable_refs(&all, &target).expect("the share's players");
        let (_, status) = media::pick(&bus, &ours).expect("no player of that app answers");
        assert_eq!(
            status,
            media::Status::Playing,
            "start the player first: this test never starts sound"
        );
        let offers = can(&target).expect("read what the player offers");
        eprintln!("the player offers {offers:?}");
        assert!(offers.next, "the player offers no Next");
        let title = || {
            crate::playing::read(&target)
                .ok()
                .flatten()
                .map(|f| f.song.title)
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

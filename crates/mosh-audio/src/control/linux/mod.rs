//! Linux: players pause and play through MPRIS on the session bus, apps mute through their
//! PipeWire streams.

pub(crate) mod mpris;
mod mute;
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
    ControlError, Muted, PauseResult, Paused, PlayResult, PlayerRef, ResumeResult, Support, Target,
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

pub fn unmute(muted: &Muted) -> Result<usize, ControlError> {
    mixer::unmute(&Pw, muted, std::process::id())
}

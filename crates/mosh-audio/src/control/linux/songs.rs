//! A player's move to its next song, and the pause that waits for it.
//!
//! A player that moves to its next song sends `PropertiesChanged` for `Metadata` on the session
//! bus. [`watch`] listens for it on a connection of its own and tells each move of a player of the
//! share. [`pause_at_start_on`] is the pause at that boundary: it stops the share's players, and
//! puts the new song back at its start where the player can seek.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mosh_core::handoff::{AtStart, at_start};
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{self, Message};
use zbus::zvariant::{OwnedValue, Value};

use super::super::media::{self, Players, Status};
use super::super::players::PlayerInfo;
use super::super::{ControlError, PauseResult, PlayerRef, SongStart};
use super::mpris::{Bus, PATH, ZBus};

#[cfg(test)]
mod tests;

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// MPRIS names the empty slot of a player with no song this id.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// A sender that matched none of the share's players is not looked for again within this.
const RECHECK: Duration = Duration::from_secs(5);
/// The watch ends after this many bad messages in a row: its connection is gone.
const MAX_BAD: u32 = 8;

/// The players of the share among all on the bus.
pub(super) type Resolve = Box<dyn Fn(&[PlayerInfo]) -> Result<Vec<PlayerRef>, ControlError> + Send>;

/// What tells one song from another in a player's `Metadata`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Song {
    /// `mpris:trackid`, when it is a real id.
    track: Option<String>,
    title: Option<String>,
    artists: Vec<String>,
}

impl Song {
    fn of(m: &HashMap<String, OwnedValue>) -> Song {
        Song {
            track: m
                .get("mpris:trackid")
                .and_then(|v| text(v))
                .filter(|id| !id.is_empty() && id != NO_TRACK),
            title: m.get("xesam:title").and_then(|v| text(v)),
            artists: m.get("xesam:artist").map(|v| texts(v)).unwrap_or_default(),
        }
    }

    /// A player with no song loaded names none.
    fn is_none(&self) -> bool {
        *self == Song::default()
    }

    /// Whether this song is another than `last`: another real id, or another title or artist. A
    /// player that had no song, or has none now, did not move from one song to the next.
    fn follows(&self, last: &Song) -> bool {
        if self.is_none() || last.is_none() {
            return false;
        }
        let other_id = matches!((&self.track, &last.track), (Some(a), Some(b)) if a != b);
        other_id || self.title != last.title || self.artists != last.artists
    }
}

/// A value, out of the variant some players wrap it in.
fn unwrap<'v>(v: &'v Value<'v>) -> &'v Value<'v> {
    match v {
        Value::Value(inner) => inner,
        v => v,
    }
}

/// A string, or an object path: `mpris:trackid` is a path, and some players send a string.
fn text(v: &Value) -> Option<String> {
    match unwrap(v) {
        Value::Str(s) => Some(s.as_str().to_owned()),
        Value::ObjectPath(p) => Some(p.as_str().to_owned()),
        _ => None,
    }
}

/// A list of strings, or one string from a player that sends one where MPRIS wants a list.
fn texts(v: &Value) -> Vec<String> {
    match unwrap(v) {
        Value::Array(a) => a.iter().filter_map(text).collect(),
        v => text(v).into_iter().collect(),
    }
}

/// The song the player holds now. `None` when it did not answer or answered with an error.
fn read_song(bus: &ZBus, name: &str) -> Option<Song> {
    match bus.player_property::<HashMap<String, OwnedValue>>(name, "Metadata") {
        Ok(Ok(m)) => Some(Song::of(&m)),
        _ => None,
    }
}

/// What the watch thread knows. Nothing here is shared, so no lock is ever held.
struct Tracker {
    bus: ZBus,
    resolve: Resolve,
    /// The share's players, as of the last look.
    ours: Vec<PlayerRef>,
    /// The last song of each of `ours`, by owner.
    last: HashMap<String, Song>,
    /// Senders that were none of `ours` when last looked at, and when.
    others: HashMap<String, Instant>,
}

impl Tracker {
    /// Looks at the bus again for the share's players. Players that left `ours` forget their
    /// song: one that comes back has none to compare with.
    fn look(&mut self) -> Result<(), ControlError> {
        let all = self.bus.players()?;
        self.ours = (self.resolve)(&all)?;
        let ours = &self.ours;
        self.last
            .retain(|owner, _| ours.iter().any(|p| &p.owner == owner));
        Ok(())
    }

    /// The share's player that `sender` is. A sender that is none is looked up again only once
    /// per [`RECHECK`], since looking means reading the bus and the audio server.
    fn player(&mut self, sender: &str, stop: &AtomicBool) -> Option<PlayerRef> {
        let known = |t: &Tracker| t.ours.iter().find(|p| p.owner == sender).cloned();
        if let Some(p) = known(self) {
            return Some(p);
        }
        if self
            .others
            .get(sender)
            .is_some_and(|at| at.elapsed() < RECHECK)
            || stop.load(Ordering::Acquire)
        {
            return None;
        }
        self.others.retain(|_, at| at.elapsed() < RECHECK);
        let found = self.look().ok().and_then(|()| known(self));
        if found.is_none() {
            self.others.insert(sender.to_owned(), Instant::now());
        }
        found
    }

    /// The move that `msg` tells, when it is one: a `Metadata` change of a player of the share
    /// that names another song than its last.
    fn start_of(&mut self, msg: &Message, stop: &AtomicBool) -> Option<SongStart> {
        let header = msg.header();
        if header.message_type() != message::Type::Signal
            || header
                .member()
                .is_none_or(|m| m.as_str() != "PropertiesChanged")
            || header.path().is_none_or(|p| p.as_str() != PATH)
        {
            return None;
        }
        let sender = header.sender()?.to_string();
        let (interface, mut changed, invalidated) = msg
            .body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
            .ok()?;
        if interface != PLAYER {
            return None;
        }
        let sent = changed.remove("Metadata");
        if sent.is_none() && !invalidated.iter().any(|p| p == "Metadata") {
            return None;
        }
        let player = self.player(&sender, stop)?;
        let song = match sent {
            Some(m) => Song::of(&HashMap::<String, OwnedValue>::try_from(m).ok()?),
            None => read_song(&self.bus, &player.name)?,
        };
        let last = self.last.insert(sender, song.clone())?;
        song.follows(&last).then_some(SongStart {
            player,
            track: song.track,
        })
    }

    fn run(mut self, messages: MessageIterator, stop: &AtomicBool, on_start: &dyn Fn(SongStart)) {
        let mut bad = 0;
        for msg in messages {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(msg) = msg else {
                bad += 1;
                if bad >= MAX_BAD {
                    return;
                }
                continue;
            };
            bad = 0;
            if let Some(start) = self.start_of(&msg, stop)
                && !stop.load(Ordering::Acquire)
            {
                on_start(start);
            }
        }
    }
}

/// A running watch. Dropping it closes the watch's connection: the thread's blocking read of
/// the bus ends with it, and the thread with that.
pub(super) struct Watching {
    stop: Arc<AtomicBool>,
    conn: Connection,
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.conn.clone().close();
    }
}

/// Tells `on_start` each move of a player that `resolve` names, from a thread of its own, until
/// the returned guard drops. The thread has a connection of its own, from `connect`.
///
/// The watch listens before it reads each player's song, so a move in between is not lost, and
/// it records a player's song at its start, so the player's first signal is compared too. A
/// player first seen later has no song to compare with: its first signal only records.
pub(super) fn watch(
    connect: impl FnOnce() -> Result<ZBus, ControlError>,
    resolve: Resolve,
    on_start: Box<dyn Fn(SongStart) + Send>,
) -> Result<Watching, ControlError> {
    let bus = connect()?;
    let messages = MessageIterator::from(bus.connection());
    bus.match_player_changes()?;
    let ours = resolve(&bus.players()?)?;
    let last = ours
        .iter()
        .filter_map(|p| Some((p.owner.clone(), read_song(&bus, &p.name)?)))
        .collect();
    let stop = Arc::new(AtomicBool::new(false));
    let watching = Watching {
        stop: stop.clone(),
        conn: bus.connection().clone(),
    };
    let tracker = Tracker {
        bus,
        resolve,
        ours,
        last,
        others: HashMap::new(),
    };
    std::thread::Builder::new()
        .name("mosh-song-watch".into())
        .spawn(move || tracker.run(messages, &stop, &*on_start))
        .map_err(|e| ControlError::Backend(format!("song watch: {e}")))?;
    Ok(watching)
}

/// The pause at a song's boundary, for the players `ours` that the share captures. See
/// [`super::super::pause_at_start`].
pub(super) fn pause_at_start_on(
    bus: &ZBus,
    ours: &[PlayerRef],
    start: &SongStart,
) -> Result<PauseResult, ControlError> {
    if !ours.contains(&start.player) {
        return Ok(PauseResult::Unable);
    }
    let name = start.player.name.as_str();
    match bus.status(name) {
        Some(Status::Playing) => {}
        Some(Status::Paused | Status::Stopped) => return Ok(PauseResult::NotPlaying),
        None => return Ok(PauseResult::Unable),
    }
    let now = read_song(bus, name).and_then(|s| s.track);
    if matches!((&start.track, &now), (Some(want), Some(now)) if want != now) {
        return Ok(PauseResult::NotPlaying);
    }
    let position_ms = match bus.player_property::<i64>(name, "Position") {
        Ok(Ok(us)) => Some(us / 1_000),
        _ => None,
    };
    let rewind = match at_start(position_ms, bus.can(name, "CanSeek")) {
        AtStart::Leave => return Ok(PauseResult::NotPlaying),
        AtStart::Pause => None,
        AtStart::Rewind => now.or_else(|| start.track.clone()),
    };
    let paused = media::pause(bus, ours);
    if let (PauseResult::Paused(_), Some(track)) = (&paused, rewind) {
        // A player that does not take the seek stays paused where it is.
        let _ = bus.rewind(name, &track);
    }
    Ok(paused)
}

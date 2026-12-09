//! Room state and its reducer: join, leave, apply, tick.
//!
//! The host owns a [`RoomState`] and changes it only through [`join`], [`leave`], [`apply`],
//! [`tick`], [`move_host`] and [`promote`]. Each call is atomic (an `Err` leaves the state
//! untouched), bumps `epoch` by exactly one when the state changed and not at all otherwise, and
//! ends with [`repair`] so `stage`, `fallback` and every vote point at a published stream or at
//! nothing. The exceptions are members' queues. A queue on stage in Open or Elected mode holds
//! while it has a track, before its owner publishes the queue source ([`StartWait`] bounds how
//! long), and a vote for a queue stays while its owner is in the room.
//!
//! Round robin plays [`Turns`]: the room feeds them its events, and the stage follows the member on
//! turn. `RoomState::turns` is `Some` exactly while the mode is round robin, and `set_mode` is the
//! one place that writes the mode and the turns together.
//!
//! The state names its host. A host change keeps every member's index and raises `term`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::avatar::Avatar;
use crate::ids::{MemberIdx, PeerAddr, PeerId, RoomId, SourceId, StreamKey};
use crate::remote::Remote;
use crate::turns::{Event, MAX_SEQUENCE_SLOTS, Over, Slot, Step, TurnRule, Turns, TurnsAt};
use crate::wire::{
    MAX_BASS_DB, MAX_FORMER, MAX_MEMBERS, MAX_PITCH, MAX_QUEUE, MAX_REPEAT, MAX_REVERB,
    MAX_SOURCES_PER_MEMBER, MAX_TITLE_CHARS, MAX_TURN_MS, MIN_TURN_MS, SPEEDS, name_key, text_ok,
    valid_label, valid_name,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    Apps,
    System,
    Device,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub label: String,
    pub kind: SourceKind,
    /// What the share's player lets the room press, for a live share (see `remote`). The
    /// default offers nothing.
    pub remote: Remote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub peer: PeerId,
    pub name: String,
    pub sources: BTreeMap<SourceId, SourceInfo>,
    pub vote: Option<StreamKey>,
    /// Join order: lower joined earlier. A member who reconnects keeps it.
    pub joined: u64,
    /// Where to reach this member if it becomes the host.
    pub addr: PeerAddr,
    /// Set, on the host's clock, while the member's connection is down. A member that reconnects
    /// before then keeps its place. [`tick`] removes it after.
    pub away_until: Option<u64>,
    /// The alien the room shows for this member, from its `Hello` and its `SetAvatar` intents.
    pub avatar: Avatar,
    /// The song on stage is one of this member's favorites. The host sets it at the member's word
    /// for the play on stage and clears it when the play changes. See [`crate::love::Fans`].
    pub loves_current: bool,
    /// The member speaks `audiomosh/20`, whose queue task never publishes in round robin: its
    /// queue is not a turn to play, its live shares still are. The host's engine sets it when the
    /// member joins ([`join_as`]); the state's bytes never carry it.
    #[serde(skip)]
    pub legacy_queue: bool,
}

impl Member {
    pub fn is_away(&self) -> bool {
        self.away_until.is_some()
    }
}

/// What a member brings to the room about itself: the name it asks for and its alien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub avatar: Avatar,
}

impl Profile {
    pub fn new(name: impl Into<String>, avatar: Avatar) -> Profile {
        Profile {
            name: name.into(),
            avatar,
        }
    }
}

/// A name with the default alien, for a member that chose none, such as the `mosh` CLI.
impl From<String> for Profile {
    fn from(name: String) -> Profile {
        Profile::new(name, Avatar::default())
    }
}

impl From<&str> for Profile {
    fn from(name: &str) -> Profile {
        Profile::new(name, Avatar::default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Open,
    Elected,
    RoundRobin {
        turn_ms: u64,
        next_at_ms: u64,
    },
    Queue,
}

/// The mode a member asks for. `SetMode` turns it into a [`Mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeKind {
    Open,
    Elected,
    RoundRobin { turn_ms: u64 },
    Queue,
}

/// Whether a queue entry plays again after the play that is on, or comes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Repeat {
    /// Leaves the queue once it has played.
    #[default]
    Off,
    /// Plays this many more times, 1 to [`MAX_REPEAT`].
    Times(u8),
    /// Plays again every time, until someone turns it off.
    Loop,
}

impl Repeat {
    /// Within the limits: `Times` holds 1 to [`MAX_REPEAT`].
    pub fn is_valid(self) -> bool {
        match self {
            Repeat::Times(n) => (1..=MAX_REPEAT).contains(&n),
            Repeat::Off | Repeat::Loop => true,
        }
    }

    /// What is left once a play ends, or `None` when the entry leaves the queue.
    fn after_play(self) -> Option<Repeat> {
        match self {
            Repeat::Off => None,
            Repeat::Times(1) => Some(Repeat::Off),
            Repeat::Times(n) => Some(Repeat::Times(n - 1)),
            Repeat::Loop => Some(Repeat::Loop),
        }
    }
}

/// How a queued track sounds. Its owner's queue playback applies them before the audio goes out,
/// so the whole room hears the same, and every member sees them on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effects {
    /// Playback speed in percent, within [`SPEEDS`].
    pub speed: u16,
    /// `None` moves the pitch with the speed, as on a record, so 125 % is nightcore. Some
    /// semitones, within [`MAX_PITCH`] either way, set the pitch apart from the speed: the
    /// speed keeps the pitch, and the pitch keeps the speed.
    pub pitch: Option<i8>,
    /// Bass boost in dB, 0 to [`MAX_BASS_DB`].
    pub bass_db: u8,
    /// Reverb mix in percent, 0 to [`MAX_REVERB`].
    pub reverb: u8,
}

impl Effects {
    /// The track as it is.
    pub const NONE: Effects = Effects {
        speed: 100,
        pitch: None,
        bass_db: 0,
        reverb: 0,
    };

    /// Within the limits above.
    pub fn is_valid(self) -> bool {
        SPEEDS.contains(&self.speed)
            && self.pitch.is_none_or(|p| p.unsigned_abs() <= MAX_PITCH)
            && self.bass_db <= MAX_BASS_DB
            && self.reverb <= MAX_REVERB
    }
}

impl Default for Effects {
    fn default() -> Self {
        Self::NONE
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: u32,
    pub owner: MemberIdx,
    pub title: String,
    pub duration_ms: Option<u32>,
    pub repeat: Repeat,
    /// How many plays of this entry ended. Each repeat raises it (wrapping), so the owner tells a
    /// new play of the same entry from the one that ended, and `TrackEnded` names the play it ends.
    pub played: u32,
    /// Kept through its repeats.
    pub effects: Effects,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RoomState {
    /// Which room this is. A new room's host draws it; a host change keeps it.
    pub id: RoomId,
    /// Increments by one on every change.
    pub epoch: u64,
    /// Increments by one on every host change.
    pub term: u64,
    /// The member that runs the room. The first host joins an empty room, so it is index 0.
    pub host: MemberIdx,
    /// The host's pick for the next host. `None` means the member who joined first.
    pub heir: Option<MemberIdx>,
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode,
    /// The stream everyone hears by default.
    pub stage: Option<StreamKey>,
    /// In Queue mode, the live share that gets the stage when the queue runs out: the last live
    /// share that held the stage, while it stays published. `None` once it unpublishes, until an
    /// empty queue picks another, and always `None` outside Queue mode. Always a published
    /// non-queue stream or `None`.
    pub fallback: Option<StreamKey>,
    /// In Open mode, the stage was left empty when the queue on it ran out, for anyone to claim: a
    /// share that is already live does not fill it on its own. Taking the stage, or starting a new
    /// share, ends it. Always `false` outside Open mode and while anything holds the stage.
    pub claimable: bool,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
    /// The join order the next new member gets.
    pub next_join: u64,
    /// The keys of hosts this room had before, oldest first, at most [`MAX_FORMER`]: every host
    /// after them lets them back in on their keys, so an old host that comes back after two host
    /// changes can still join. A key leaves the list when it joins again.
    pub former: Vec<PeerId>,
    /// Round robin as it plays: the sequence, the round on stage and the marks. `Some` exactly
    /// while the mode is round robin (the reducer keeps it so), and `Mode::RoundRobin`'s numbers
    /// follow it: the `audiomosh/20` view of the turn on stage. The state's bytes do not carry it:
    /// it travels in [`crate::wire::HostMsg::Turns`], to the peers that speak `audiomosh/21`.
    #[serde(skip)]
    pub turns: Option<Box<Turns>>,
    /// The host's clock at the last call that carried one. [`join`], [`leave`] and [`away`] carry
    /// none, so a turn they start takes this one, at most a tick old.
    #[serde(skip)]
    pub clock: Clock,
}

/// A reading of the host's clock. Never makes two states differ, so a tick that changes nothing
/// else leaves the epoch alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct Clock(pub u64);

impl PartialEq for Clock {
    fn eq(&self, _: &Clock) -> bool {
        true
    }
}

impl Eq for Clock {}

impl RoomState {
    pub fn is_published(&self, key: StreamKey) -> bool {
        self.members
            .get(&key.member)
            .is_some_and(|m| m.sources.contains_key(&key.source))
    }

    /// The queue entry that plays now, or as soon as its owner publishes the queue source. In
    /// Queue mode it is the head of the room's queue. In Open and Elected mode each member's
    /// queue is their own: while a member's queue holds the stage, it is that member's first
    /// entry. So it is in Round robin, where a queue holds the stage on its owner's turn.
    pub fn current_track(&self) -> Option<&QueueEntry> {
        match self.mode {
            Mode::Queue => self.queue.first(),
            Mode::Open | Mode::Elected | Mode::RoundRobin { .. } => {
                let k = self.stage.filter(|k| k.source == SourceId::QUEUE)?;
                self.queue.iter().find(|e| e.owner == k.member)
            }
        }
    }

    /// Whether `who` has a track in the queue.
    pub fn has_queued(&self, who: MemberIdx) -> bool {
        self.queue.iter().any(|e| e.owner == who)
    }

    /// Whether `key` is a member's queue that can start: it has a track and its owner is here.
    pub fn queue_ready(&self, key: StreamKey) -> bool {
        key.source == SourceId::QUEUE
            && self.has_queued(key.member)
            && self.members.get(&key.member).is_some_and(|m| !m.is_away())
    }

    /// Whether `key` can hold an Elected stage, so votes for it count: a live share, or a queue
    /// with a track that plays or can start. A vote for any other queue stays, counting for
    /// nothing, until its owner queues a track or leaves.
    pub fn can_win(&self, key: StreamKey) -> bool {
        if key.source == SourceId::QUEUE {
            self.queue_ready(key) || (self.is_published(key) && self.has_queued(key.member))
        } else {
            self.is_published(key)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intent {
    Publish(SourceId, SourceInfo),
    Unpublish(SourceId),
    SetMode(ModeKind),
    TakeStage(StreamKey),
    Vote(Option<StreamKey>),
    Enqueue {
        title: String,
        duration_ms: Option<u32>,
    },
    RemoveQueued(u32),
    /// Names the entry its sender saw at the head of the queue. Ends the entry, repeats and all.
    Skip(u32),
    /// The owner's play `play` (the entry's `played` when it started) of the head `id` ended.
    TrackEnded {
        id: u32,
        play: u32,
    },
    /// The owner or the host: whether entry `id` plays again.
    SetRepeat {
        id: u32,
        repeat: Repeat,
    },
    /// The owner or the host: how entry `id` sounds, from its next frame on.
    SetEffects {
        id: u32,
        effects: Effects,
    },
    /// Host only: who takes over when the host leaves. `None` means the member who joined first.
    SetHeir(Option<MemberIdx>),
    /// The sender's new alien. The host paces these (see [`crate::avatar::Pace`]).
    SetAvatar(Avatar),
    /// Host only, and only on `audiomosh/21`: round robin plays `rule`. Outside round robin it
    /// enters it; in round robin the rule plays from the next round. The host's engine draws
    /// `seed`, the random value Shuffle needs, and the reducer only takes it.
    SetTurns {
        rule: TurnRule,
        seed: u64,
    },
    /// The member on turn or the host ends the turn, in round robin. Only on `audiomosh/21`.
    PassTurn,
}

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum Reject {
    #[error("room is full")]
    RoomFull,
    #[error(
        "name must be 1 to 32 characters, not all invisible, with no control or text direction characters"
    )]
    BadName,
    #[error("sender is not in the room")]
    NotInRoom,
    #[error("label must be 1 to 64 characters with no control or bidi override characters")]
    BadLabel,
    #[error("a member may publish at most 8 sources")]
    TooManySources,
    #[error("no such published stream {0:?}")]
    UnknownStream(StreamKey),
    #[error("not allowed in the current mode")]
    WrongMode,
    #[error("turn length must be 10 seconds to 60 minutes")]
    BadTurn,
    #[error("title must be 1 to 128 characters with no control or bidi override characters")]
    BadTitle,
    #[error("queue is full")]
    QueueFull,
    #[error("no queue entry {0}")]
    UnknownQueueEntry(u32),
    #[error("another member already uses that name")]
    NameTaken,
    #[error("only its owner or the host may do that")]
    NotYours,
    #[error("a queued track can play 2 to 10 times, or loop")]
    BadRepeat,
    #[error("speed runs from 50% to 200%, bass boost up to +12 dB and reverb up to 100%")]
    BadEffects,
    #[error("your share of the queue is full until one of your tracks plays")]
    QueueShareFull,
    #[error("only the host can do that")]
    NotHost,
    #[error("the next host must be another member who is connected")]
    BadHeir,
    #[error("this invite expired. Ask the host for a new link")]
    InviteExpired,
    #[error("the host turned this invite off. Ask for a new link")]
    InviteRevoked,
    #[error("someone already used this invite. Ask the host for a new link")]
    InviteUsedUp,
    #[error("the host did not let you in")]
    NotAdmitted,
    #[error("the host did not answer. Try again")]
    KnockTimeout,
    #[error("too many people are waiting to join. Try again in a minute")]
    TooManyKnocks,
    /// A member that lost its host and is looking for the room, and will not host for this dial.
    #[error("that member is not hosting")]
    NotHosting,
    #[error("those turns do not fit the room")]
    BadTurns,
}

/// Runs `f` as one atomic step: roll back on `Err`, bump `epoch` iff the state changed.
// shortcut: clones the state per call, switch to a dirty flag if profiling shows it matters.
fn transact<R>(
    s: &mut RoomState,
    f: impl FnOnce(&mut RoomState) -> Result<R, Reject>,
) -> Result<R, Reject> {
    let before = s.clone();
    match f(s) {
        Ok(r) => {
            if *s != before {
                // Saturates: a guest promotes from a state a host sent it.
                s.epoch = s.epoch.saturating_add(1);
            }
            Ok(r)
        }
        Err(e) => {
            *s = before;
            Err(e)
        }
    }
}

/// Adds `peer`, or renames it and updates its address and avatar when it is a member already. A
/// member that was away is back.
pub fn join(
    state: &mut RoomState,
    peer: PeerId,
    profile: Profile,
    addr: PeerAddr,
) -> Result<MemberIdx, Reject> {
    join_as(state, peer, profile, addr, false)
}

/// [`join`] for a member that speaks `audiomosh/20` when `legacy_queue` is set, whose queue task
/// never publishes in round robin: its queue is no turn to play, its live shares still are. It is
/// part of the join, so no turn starts on that queue before the room knows. The host reads it off
/// the connection at every join; the state's bytes never carry it.
pub fn join_as(
    state: &mut RoomState,
    peer: PeerId,
    profile: Profile,
    addr: PeerAddr,
    legacy_queue: bool,
) -> Result<MemberIdx, Reject> {
    let Profile { name, avatar } = profile;
    let name = name.trim();
    if !valid_name(name) {
        return Err(Reject::BadName);
    }
    transact(state, |s| {
        let key = name_key(name);
        if s.members
            .values()
            .any(|m| m.peer != peer && name_key(&m.name) == key)
        {
            return Err(Reject::NameTaken);
        }
        s.former.retain(|p| *p != peer);
        if let Some((&idx, m)) = s.members.iter_mut().find(|(_, m)| m.peer == peer) {
            m.name = name.to_owned();
            m.addr = addr;
            m.away_until = None;
            m.avatar = avatar;
            m.legacy_queue = legacy_queue;
            // A member back from away can be picked for an empty stage again. It is no new member,
            // so a Custom row the host left it out of stays as it is.
            repair(s);
            return Ok(idx);
        }
        if s.members.len() >= MAX_MEMBERS {
            return Err(Reject::RoomFull);
        }
        let idx = (0..=u8::MAX)
            .map(MemberIdx)
            .find(|i| !s.members.contains_key(i))
            .ok_or(Reject::RoomFull)?;
        s.members.insert(
            idx,
            Member {
                peer,
                name: name.to_owned(),
                sources: BTreeMap::new(),
                vote: None,
                joined: s.next_join,
                addr,
                away_until: None,
                avatar,
                loves_current: false,
                legacy_queue,
            },
        );
        s.next_join = s.next_join.saturating_add(1);
        step(s, Event::Joined(idx));
        repair(s);
        Ok(idx)
    })
}

/// Removes a member with its sources and queue entries. Unknown members are ignored, and so is
/// the host, which leaves through [`move_host`].
pub fn leave(state: &mut RoomState, who: MemberIdx) {
    if who == state.host {
        return;
    }
    let _ = transact(state, |s| {
        remove(s, who);
        Ok(())
    });
}

fn remove(s: &mut RoomState, who: MemberIdx) {
    s.members.remove(&who);
    s.queue.retain(|e| e.owner != who);
    step(s, Event::Left(who));
    repair(s);
}

/// Removes the old host `old` and remembers its key in `former`.
fn retire(s: &mut RoomState, old: MemberIdx) {
    if let Some(peer) = s.members.get(&old).map(|m| m.peer) {
        s.former.retain(|p| *p != peer);
        s.former.push(peer);
        let over = s.former.len().saturating_sub(MAX_FORMER);
        s.former.drain(..over);
    }
    remove(s, old);
}

/// Who would host next, in order: the heir, then every other member by join order, oldest first.
/// Leaves out the host. Away marks do not change it, and joins and leaves never reorder the rest,
/// so two snapshots of one room order any two members the same way unless their heirs differ.
pub fn succession(s: &RoomState) -> Vec<MemberIdx> {
    let eligible = |i: MemberIdx| i != s.host && s.members.contains_key(&i);
    let heir = s.heir.filter(|&h| eligible(h));
    let mut line: Vec<MemberIdx> = s
        .members
        .keys()
        .copied()
        .filter(|&i| eligible(i) && Some(i) != heir)
        .collect();
    line.sort_by_key(|i| (s.members[i].joined, *i));
    line.splice(0..0, heir);
    line
}

/// The member a leaving host hands the room to: the first of the line who is not away.
pub fn move_target(s: &RoomState) -> Option<MemberIdx> {
    succession(s)
        .into_iter()
        .find(|i| s.members.get(i).is_some_and(|m| !m.is_away()))
}

/// The host leaves and `to` takes over: `term` rises, and the old host goes with its sources and
/// queue entries, its key kept in `former`. `to` must be another member who is not away.
pub fn move_host(state: &mut RoomState, to: MemberIdx) -> Result<(), Reject> {
    transact(state, |s| {
        if to == s.host || s.members.get(&to).is_none_or(Member::is_away) {
            return Err(Reject::BadHeir);
        }
        let old = std::mem::replace(&mut s.host, to);
        s.term = s.term.saturating_add(1);
        retire(s, old);
        Ok(())
    })
}

/// `me` starts hosting `state` at `now_ms` on its own clock. Nobody is connected to it yet, so
/// every other member is away until it reconnects or `away_until` passes. A round-robin turn
/// restarts its clock, because its deadline was on the old host's clock, and keeps its turns. A
/// state from a 0.4.0 host holds none: they start as In turn with time slots of its `turn_ms`.
/// When the state still names another host (that host vanished instead of handing off), the old
/// host is removed, its key kept in `former`, and `term` rises.
pub fn promote(
    state: &mut RoomState,
    me: MemberIdx,
    now_ms: u64,
    away_until: u64,
) -> Result<(), Reject> {
    transact(state, |s| {
        if !s.members.contains_key(&me) {
            return Err(Reject::NotInRoom);
        }
        s.clock = Clock(now_ms);
        // A 0.4.0 host's round robin has no turns yet: it plays In turn from here on.
        ensure_turns(s);
        // Before anything below steps the turn against the old host's clock.
        if let Some(turns) = &mut s.turns {
            turns.restart_clock(now_ms);
        }
        if s.host != me {
            let old = std::mem::replace(&mut s.host, me);
            s.term = s.term.saturating_add(1);
            retire(s, old);
        }
        for (&i, m) in s.members.iter_mut() {
            m.away_until = (i != me).then_some(away_until);
        }
        repair(s);
        Ok(())
    })
}

/// Stops vouching for the former hosts `gone` picks: their keys leave `former`, so the next host
/// does not let them back in on their keys alone. The host forgets every one when it turns off all
/// its invites, and a device's key when it kicks the device.
pub fn forget_former(state: &mut RoomState, gone: impl Fn(&PeerId) -> bool) {
    let _ = transact(state, |s| {
        s.former.retain(|p| !gone(p));
        Ok(())
    });
}

pub fn apply(
    state: &mut RoomState,
    from: MemberIdx,
    intent: Intent,
    now_ms: u64,
) -> Result<(), Reject> {
    transact(state, |s| {
        s.clock = Clock(now_ms);
        let member = s.members.get_mut(&from).ok_or(Reject::NotInRoom)?;
        match intent {
            Intent::Publish(id, info) => {
                if !valid_label(&info.label) {
                    return Err(Reject::BadLabel);
                }
                let new = !member.sources.contains_key(&id);
                if new && member.sources.len() >= MAX_SOURCES_PER_MEMBER {
                    return Err(Reject::TooManySources);
                }
                member.sources.insert(id, info);
                // The first share started on a stage left free claims it.
                if new && s.claimable && id != SourceId::QUEUE {
                    s.stage = Some(StreamKey {
                        member: from,
                        source: id,
                    });
                }
            }
            Intent::Unpublish(id) => {
                let key = StreamKey {
                    member: from,
                    source: id,
                };
                member
                    .sources
                    .remove(&id)
                    .ok_or(Reject::UnknownStream(key))?;
                if s.stage == Some(key) {
                    step(s, Event::Stopped);
                }
            }
            Intent::SetMode(kind) => {
                if from != s.host {
                    return Err(Reject::NotHost);
                }
                match kind {
                    ModeKind::Open => set_mode(s, Next::Open),
                    ModeKind::Elected => set_mode(s, Next::Elected),
                    ModeKind::Queue => set_mode(s, Next::Queue),
                    // 0.4.0's round robin: one timed turn for each member, cut when the time is up.
                    ModeKind::RoundRobin { turn_ms } => {
                        if !(MIN_TURN_MS..=MAX_TURN_MS).contains(&turn_ms) {
                            return Err(Reject::BadTurn);
                        }
                        let slot = Slot::Time {
                            ms: turn_ms,
                            cut: true,
                        };
                        let rule = TurnRule::in_turn(slot, &member_ids(s));
                        let seed = s.turns.as_ref().map_or(0, |t| t.seed);
                        play_rule(s, rule, seed);
                    }
                }
            }
            Intent::TakeStage(key) => {
                if s.mode != Mode::Open {
                    return Err(Reject::WrongMode);
                }
                // Any member puts a queue on stage while it has a track and its owner is here.
                // It holds the stage before its owner publishes the queue source: publishing
                // follows the stage.
                let ok = if key.source == SourceId::QUEUE {
                    s.queue_ready(key)
                } else {
                    s.is_published(key)
                };
                if !ok {
                    return Err(Reject::UnknownStream(key));
                }
                s.stage = Some(key);
            }
            // A vote names a live share, or a member's queue that can win.
            Intent::Vote(target) => {
                if let Some(key) = target.filter(|k| !s.can_win(*k)) {
                    return Err(Reject::UnknownStream(key));
                }
                if let Some(m) = s.members.get_mut(&from) {
                    m.vote = target;
                }
            }
            Intent::Enqueue { title, duration_ms } => {
                if !text_ok(&title, MAX_TITLE_CHARS) {
                    return Err(Reject::BadTitle);
                }
                may_enqueue(s, from)?;
                let id = s.next_queue_id;
                s.next_queue_id = id.wrapping_add(1);
                let entry = QueueEntry {
                    id,
                    owner: from,
                    title,
                    duration_ms,
                    repeat: Repeat::Off,
                    played: 0,
                    effects: Effects::NONE,
                };
                s.queue.insert(fair_slot(&s.queue, from), entry);
            }
            Intent::RemoveQueued(id) => {
                let at = s.queue.iter().position(|e| e.id == id);
                let at = at.ok_or(Reject::UnknownQueueEntry(id))?;
                if s.queue[at].owner != from && from != s.host {
                    return Err(Reject::NotYours);
                }
                let playing = s.current_track().is_some_and(|e| e.id == id);
                s.queue.remove(at);
                if playing {
                    step(s, Event::SongOver(Over::Skipped));
                }
            }
            // A Skip that crossed a TrackEnded or another Skip names a gone head, so it is a no-op.
            Intent::Skip(id) => {
                if s.current_track().is_some_and(|e| e.id == id) {
                    s.queue.retain(|e| e.id != id);
                    step(s, Event::SongOver(Over::Skipped));
                }
            }
            // Stale ends arrive after skips, and a resent end after its entry played again, so
            // anything but the owner's own current track at the play it names is a no-op.
            Intent::TrackEnded { id, play } => {
                if s.current_track()
                    .is_some_and(|e| e.id == id && e.owner == from && e.played == play)
                    && let Some(at) = s.queue.iter().position(|e| e.id == id)
                {
                    played_out(&mut s.queue, at);
                    step(s, Event::SongOver(Over::Ended));
                }
            }
            Intent::SetRepeat { id, repeat } => {
                if !repeat.is_valid() {
                    return Err(Reject::BadRepeat);
                }
                let entry = s.queue.iter_mut().find(|e| e.id == id);
                let entry = entry.ok_or(Reject::UnknownQueueEntry(id))?;
                if entry.owner != from && from != s.host {
                    return Err(Reject::NotYours);
                }
                entry.repeat = repeat;
            }
            Intent::SetEffects { id, effects } => {
                if !effects.is_valid() {
                    return Err(Reject::BadEffects);
                }
                let entry = s.queue.iter_mut().find(|e| e.id == id);
                let entry = entry.ok_or(Reject::UnknownQueueEntry(id))?;
                if entry.owner != from && from != s.host {
                    return Err(Reject::NotYours);
                }
                entry.effects = effects;
            }
            Intent::SetHeir(heir) => {
                if from != s.host {
                    return Err(Reject::NotHost);
                }
                let bad =
                    |h: MemberIdx| h == s.host || s.members.get(&h).is_none_or(Member::is_away);
                if heir.is_some_and(bad) {
                    return Err(Reject::BadHeir);
                }
                s.heir = heir;
            }
            Intent::SetAvatar(avatar) => member.avatar = avatar,
            Intent::SetTurns { rule, seed } => {
                if from != s.host {
                    return Err(Reject::NotHost);
                }
                let members = member_ids(s);
                rule.check(&members).map_err(|_| Reject::BadTurns)?;
                play_rule(s, rule, seed);
            }
            Intent::PassTurn => {
                let turns = s.turns.as_ref().ok_or(Reject::WrongMode)?;
                if from != s.host && turns.on_stage() != Some(from) {
                    return Err(Reject::NotYours);
                }
                step(s, Event::Pass);
            }
        }
        repair(s);
        Ok(())
    })
}

/// Whether `who` may queue one more entry: the queue has room, and `who` holds fewer entries than
/// an equal share of it. Exported so a sender can check before it enqueues.
pub fn may_enqueue(s: &RoomState, who: MemberIdx) -> Result<(), Reject> {
    if s.queue.len() >= MAX_QUEUE {
        return Err(Reject::QueueFull);
    }
    let share = MAX_QUEUE / s.members.len().max(1);
    if s.queue.iter().filter(|e| e.owner == who).count() >= share {
        return Err(Reject::QueueShareFull);
    }
    Ok(())
}

/// Where a new entry of `owner` goes so that owners take turns. The head never moves. After it the
/// queue runs in rounds: an entry's round is how many entries its owner has after the head, up to
/// and including it. The new entry goes after `owner`'s own entries, before the first entry of a
/// later round than its own.
fn fair_slot(queue: &[QueueEntry], owner: MemberIdx) -> usize {
    let head = queue.len().min(1);
    let mut mine_left = queue[head..].iter().filter(|e| e.owner == owner).count();
    let round = mine_left + 1;
    let mut seen = BTreeMap::<MemberIdx, usize>::new();
    for (i, e) in queue.iter().enumerate().skip(head) {
        let n = seen.entry(e.owner).or_default();
        *n += 1;
        if e.owner == owner {
            mine_left -= 1;
        } else if mine_left == 0 && *n > round {
            return i;
        }
    }
    queue.len()
}

/// Puts an entry that ended and repeats back in as its owner's next track, without taking a
/// friend's turn. It goes where a new entry of its owner would go, then the owner's entries shift
/// one slot of the owner's along, so it takes the owner's first slot, the new head included when
/// that is the owner's. Every slot keeps its owner, as after an `Enqueue`, so a loop gives friends
/// their turns, and alone it plays again at once.
/// The entry at `at` has played: it leaves the queue, and goes back in as its own next play when
/// it repeats.
fn played_out(queue: &mut Vec<QueueEntry>, at: usize) {
    let mut ended = queue.remove(at);
    if let Some(left) = ended.repeat.after_play() {
        ended.repeat = left;
        ended.played = ended.played.wrapping_add(1);
        play_again(queue, ended);
    }
}

fn play_again(queue: &mut Vec<QueueEntry>, entry: QueueEntry) {
    let owner = entry.owner;
    queue.insert(fair_slot(queue, owner), entry);
    let slots: Vec<usize> = (0..queue.len())
        .filter(|&i| queue[i].owner == owner)
        .collect();
    for pair in slots.windows(2).rev() {
        queue.swap(pair[0], pair[1]);
    }
}

/// Marks a guest whose connection dropped as away until `until`, on the host's clock. It keeps its
/// index, sources, votes and queue entries until then, and [`join`] from the same peer brings it
/// back. The host is never away.
pub fn away(state: &mut RoomState, who: MemberIdx, until: u64) {
    if who == state.host {
        return;
    }
    let _ = transact(state, |s| {
        // The heir stays, so every member keeps the same line. A hand-off skips it while away.
        if let Some(m) = s.members.get_mut(&who) {
            m.away_until = Some(until);
            // The turn of a member whose connection dropped ends, so the stage moves on.
            if s.turns.is_some() {
                step(s, Event::Dropped(who));
                repair(s);
            }
        }
        Ok(())
    });
}

/// The members whose time away runs out at `now_ms`: [`tick`] removes them.
pub fn expired(state: &RoomState, now_ms: u64) -> Vec<MemberIdx> {
    state
        .members
        .iter()
        .filter(|&(&i, m)| i != state.host && m.away_until.is_some_and(|t| t <= now_ms))
        .map(|(&i, _)| i)
        .collect()
}

/// Advances round robin's turns and removes members who stayed away past their `away_until`.
/// Returns whether the state changed.
pub fn tick(state: &mut RoomState, now_ms: u64) -> bool {
    let before = state.epoch;
    let _ = transact(state, |s| {
        s.clock = Clock(now_ms);
        for who in expired(s, now_ms) {
            remove(s, who);
        }
        repair(s);
        Ok(())
    });
    state.epoch != before
}

/// The host's engine says the song on stage is over: `key` is a live share whose song watch saw
/// it end, change or run past the long-song limit. It acts only when `key` is the stage in round
/// robin, and returns whether anything changed. A queue's songs end through the room's own
/// intents (`TrackEnded`, `Skip`, `RemoveQueued`), and the watch says only the limit of one, which
/// plays the song out as `TrackEnded` does.
pub fn song_over(state: &mut RoomState, key: StreamKey, how: Over, now_ms: u64) -> bool {
    on_stage(state, key, Event::SongOver(how), now_ms)
}

/// The host's engine says the player of the share on stage stayed paused for `STALL_MS`. It acts
/// only when `key` is the stage in round robin, and returns whether anything changed.
pub fn stalled(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool {
    on_stage(state, key, Event::Stalled, now_ms)
}

fn on_stage(state: &mut RoomState, key: StreamKey, event: Event, now_ms: u64) -> bool {
    let before = state.epoch;
    let _ = transact(state, |s| {
        s.clock = Clock(now_ms);
        if s.turns.is_some() && s.stage == Some(key) {
            // A queued song that reached the long-song limit counts as played, as when it ends:
            // the queue moves on, and a repeat plays again in the next turn.
            if key.source == SourceId::QUEUE
                && event == Event::SongOver(Over::Limit)
                && let Some(id) = s.current_track().map(|e| e.id)
                && let Some(at) = s.queue.iter().position(|e| e.id == id)
            {
                played_out(&mut s.queue, at);
            }
            step(s, event);
            repair(s);
        }
        Ok(())
    });
    state.epoch != before
}

/// A guest takes the turns the host sent, stamped on arrival with its own clock `now_ms`. They
/// are kept only in round robin, and only if they name members the guest's state holds: a message
/// that does not fit is dropped, and the return value says so. `None` clears them.
pub fn accept_turns(state: &mut RoomState, turns: Option<TurnsAt>, now_ms: u64) -> bool {
    let Some(turns) = turns else {
        state.turns = None;
        return true;
    };
    let fits =
        matches!(state.mode, Mode::RoundRobin { .. }) && turns.check(&member_ids(state)).is_ok();
    if fits {
        state.turns = Some(Box::new(turns.land(now_ms)));
    }
    fits
}

impl RoomState {
    /// The turns as the host sends them to a member at `now_ms`, or `None` outside round robin.
    pub fn turns_at(&self, now_ms: u64) -> Option<TurnsAt> {
        self.turns.as_ref().map(|t| TurnsAt::new(t, now_ms))
    }

    /// A state read off the wire holds no turns. A guest keeps those it has while this state is
    /// round robin too: members this state lacks have left (as when the host hands off, and its
    /// own member goes), so each gets `Left` in the kept turns, as [`remove`] does on the host.
    /// The host sends new turns when they change. `now_ms` is the guest's clock.
    pub fn keep_turns_of(&mut self, old: &RoomState, now_ms: u64) {
        if !matches!(self.mode, Mode::RoundRobin { .. }) || self.turns.is_some() {
            return;
        }
        let Some(mut turns) = old.turns.as_deref().cloned() else {
            return;
        };
        let roster = roster(self);
        for gone in old.members.keys().filter(|i| !self.members.contains_key(i)) {
            turns.step(Event::Left(*gone), &roster, now_ms);
        }
        if turns.check(&member_ids(self)).is_ok() {
            self.turns = Some(Box::new(turns));
        }
    }
}

/// The one place that restores the stage invariants. Every mutation ends here.
///
/// Votes for streams that no longer exist are cleared, and votes for a queue once its owner leaves,
/// then the stage is recomputed per mode: Open keeps a still-published stage, and a queue while it
/// has a track, else moves to the lowest published non-queue stream, so a friend who starts
/// sharing in an empty room is heard. When a queue on stage runs out, Open leaves the stage empty
/// and `claimable` instead. Elected takes the plurality winner among the streams that can win
/// ([`RoomState::can_win`]), so a queue that runs out passes the stage to the next most voted; a
/// tie keeps the stage only if it is one of the tied leaders (else the lowest leader wins), and no
/// votes keeps a stage that can win. RoundRobin puts the stage on the member whose turn it is
/// ([`round_robin_stage`]). Queue follows the head's queue source, and with an empty queue a live share
/// holds the stage ([`queue_stage`]). Only Queue keeps a `fallback`. An heir who left, or who
/// became the host, is cleared.
fn repair(s: &mut RoomState) {
    if s.heir
        .is_some_and(|h| h == s.host || !s.members.contains_key(&h))
    {
        s.heir = None;
    }
    let stale: Vec<MemberIdx> = s
        .members
        .iter()
        .filter(|(_, m)| m.vote.is_some_and(|v| stale_vote(s, v)))
        .map(|(i, _)| *i)
        .collect();
    for i in stale {
        if let Some(m) = s.members.get_mut(&i) {
            m.vote = None;
        }
    }

    let current = s.stage.filter(|k| s.is_published(*k));
    let (stage, fallback) = match s.mode {
        Mode::Open => {
            let (stage, claimable) = open_stage(s);
            s.claimable = claimable;
            (stage, None)
        }
        Mode::Elected => (elect(s, s.stage.filter(|k| s.can_win(*k))), None),
        Mode::RoundRobin { .. } => {
            // A turn starts when someone becomes ready, or ends when they stop being, and time
            // passes.
            step(s, Event::Tick);
            (round_robin_stage(s), None)
        }
        Mode::Queue => queue_stage(s, current),
    };
    if s.mode != Mode::Open {
        s.claimable = false;
    }
    s.stage = stage;
    s.fallback = fallback;
    ensure_turns(s);
}

/// What `set_mode` makes the mode.
enum Next {
    Open,
    Elected,
    Queue,
    RoundRobin(Box<Turns>),
}

/// The one writer of `mode`, which writes `turns` with it so the two never part: round robin
/// carries its turns, and every other mode carries none. (`step` moves the turns of the mode that
/// holds them, and a guest takes the host's through `accept_turns` and `keep_turns_of`.) `Mode::RoundRobin` shows the turn on stage as 0.4.0 reads it,
/// its time limit and its deadline on the host's clock, which are `u64::MAX` while the stage is
/// idle.
fn set_mode(s: &mut RoomState, next: Next) {
    let (mode, turns) = match next {
        Next::Open => (Mode::Open, None),
        Next::Elected => (Mode::Elected, None),
        Next::Queue => (Mode::Queue, None),
        Next::RoundRobin(turns) => {
            let (turn_ms, next_at_ms) = match (turns.turn_ms(), turns.deadline_ms()) {
                (Some(limit), Some(at)) => (limit, at),
                _ => (idle_turn_ms(&turns.rule), u64::MAX),
            };
            let turn_ms = turn_ms.clamp(MIN_TURN_MS, MAX_TURN_MS);
            (
                Mode::RoundRobin {
                    turn_ms,
                    next_at_ms,
                },
                Some(turns),
            )
        }
    };
    s.mode = mode;
    s.turns = turns;
}

/// The time limit a turn would have: a song slot's long-song limit, or a time slot's time.
fn idle_turn_ms(rule: &TurnRule) -> u64 {
    match rule.slot {
        Slot::Song => u64::from(rule.long_song_ms),
        Slot::Time { ms, .. } => ms,
    }
}

/// Makes `turns` and `mode` agree: turns follow round robin and no other mode, and the mode's
/// numbers follow the turns. [`repair`] ends with it. A state whose round robin has none, which a
/// 0.4.0 host sends, plays In turn with time slots of its `turn_ms`: [`promote`], the one way such
/// a state becomes a host's, converts it first.
fn ensure_turns(s: &mut RoomState) {
    match (s.mode, s.turns.take()) {
        (Mode::RoundRobin { .. }, Some(turns)) => set_mode(s, Next::RoundRobin(turns)),
        (Mode::RoundRobin { turn_ms, .. }, None) => {
            let slot = Slot::Time {
                ms: turn_ms.clamp(MIN_TURN_MS, MAX_TURN_MS),
                cut: true,
            };
            let rule = TurnRule::in_turn(slot, &member_ids(s));
            let turns = Turns::new(rule, 0, &roster(s), s.clock.0);
            set_mode(s, Next::RoundRobin(Box::new(turns)));
        }
        (_, _) => {}
    }
}

/// Plays `rule`: outside round robin it starts round robin, and in round robin it plays from the
/// next round.
fn play_rule(s: &mut RoomState, rule: TurnRule, seed: u64) {
    if s.turns.is_some() {
        step(s, Event::Save { rule, seed });
    } else {
        let turns = Turns::new(rule, seed, &roster(s), s.clock.0);
        set_mode(s, Next::RoundRobin(Box::new(turns)));
    }
}

/// Every member in the room.
fn member_ids(s: &RoomState) -> Vec<MemberIdx> {
    s.members.keys().copied().collect()
}

/// The room as turns need it: every member in join order, and whether each can take a turn: is
/// connected, and has a queued song or a live share.
pub fn roster(s: &RoomState) -> Vec<(MemberIdx, bool)> {
    let mut order: Vec<(&MemberIdx, &Member)> = s.members.iter().collect();
    order.sort_by_key(|&(&i, m)| (m.joined, i));
    order
        .into_iter()
        .map(|(&i, m)| (i, !m.is_away() && turn_share(s, i).is_some()))
        .collect()
}

/// What `member` plays on their turn: their queue while it has songs, else their first live
/// share. A member on `audiomosh/20` has no queue to play: its queue task publishes nothing here.
pub fn turn_share(s: &RoomState, member: MemberIdx) -> Option<StreamKey> {
    if queue_plays(s, member) {
        return Some(StreamKey {
            member,
            source: SourceId::QUEUE,
        });
    }
    live_share(s, member)
}

/// Whether `member`'s queue can be their turn: it has songs, and its player can play them in round
/// robin.
fn queue_plays(s: &RoomState, member: MemberIdx) -> bool {
    let legacy = s.members.get(&member).is_some_and(|m| m.legacy_queue);
    s.has_queued(member) && !legacy
}

/// `member`'s lowest live share: their lowest published stream that is not the queue's.
fn live_share(s: &RoomState, member: MemberIdx) -> Option<StreamKey> {
    let source = s
        .members
        .get(&member)?
        .sources
        .keys()
        .copied()
        .find(|id| *id != SourceId::QUEUE)?;
    Some(StreamKey { member, source })
}

/// Round robin's stage: what the member on turn plays. A song in flight is not cut short: the
/// stream already on stage holds it while it plays, a queue while it has a song and a live share
/// while it is published. A new turn, or a song that ended, picks again: the queue first.
fn round_robin_stage(s: &RoomState) -> Option<StreamKey> {
    let member = s.turns.as_ref()?.on_stage()?;
    let plays = |k: &StreamKey| {
        k.member == member
            && if k.source == SourceId::QUEUE {
                queue_plays(s, member)
            } else {
                s.is_published(*k)
            }
    };
    s.stage.filter(plays).or_else(|| turn_share(s, member))
}

/// Gives the turns `event` and moves the stage with them: a turn that moved, or a song that
/// ended, picks the stream on stage again. The turns run on the clock of the last call that
/// carried one. A member on turn with nothing left to play passes at once. Without turns, in any
/// other mode, nothing happens.
fn step(s: &mut RoomState, event: Event) -> Step {
    let Some(mut turns) = s.turns.take() else {
        return Step::default();
    };
    let now_ms = s.clock.0;
    let roster = roster(s);
    let song_over = matches!(event, Event::SongOver(_));
    let mut out = turns.step(event, &roster, now_ms);
    // Each pass ends a turn and starts one for a member who can play, so this ends at once.
    for _ in 0..=MAX_SEQUENCE_SLOTS {
        if turns.on_stage().is_none_or(|m| turn_share(s, m).is_some()) {
            break;
        }
        let more = turns.step(Event::Empty, &roster, now_ms);
        out.moved |= more.moved;
    }
    s.turns = Some(turns);
    if out.moved || song_over {
        s.stage = None;
    }
    out
}

/// Open mode's stage and whether it is free to claim. A live share holds the stage while it is
/// published, and a queue while it has a track. When a queue on stage runs out, the stage stays
/// empty for anyone to claim, and so does a claimable one: only `TakeStage` or a new share fills
/// it. Any other empty stage goes to the lowest live share, as it always has.
fn open_stage(s: &RoomState) -> (Option<StreamKey>, bool) {
    let holds = |k: &StreamKey| {
        if k.source == SourceId::QUEUE {
            s.has_queued(k.member)
        } else {
            s.is_published(*k)
        }
    };
    match s.stage.filter(holds) {
        Some(k) => (Some(k), false),
        None if s.claimable || s.stage.is_some_and(|k| k.source == SourceId::QUEUE) => (None, true),
        None => (first_live_share(s), false),
    }
}

/// How long a queue may hold the stage before its owner's app starts it: publishes its source.
pub const START_WAIT_MS: u64 = 5_000;

/// A queue on stage whose owner has not published it yet, on the host's clock. The
/// host keeps it beside the room state and never sends it, so the wire stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartWait {
    pub key: StreamKey,
    /// Who put the queue on stage: the host tells them when it does not start.
    /// The member whose action put it there, who hears when it does not start.
    pub by: Option<MemberIdx>,
    /// What held the stage before, which gets it back. `None` was an empty stage.
    pub before: Option<StreamKey>,
    pub due_ms: u64,
}

impl StartWait {
    /// The wait after the stage moved from `before`, by `by`'s action if one did it: for the queue
    /// now on stage, if its owner has not published it.
    pub fn after_move(
        state: &RoomState,
        by: Option<MemberIdx>,
        before: Option<StreamKey>,
        now_ms: u64,
    ) -> Option<StartWait> {
        let key = state
            .stage
            .filter(|k| k.source == SourceId::QUEUE && !state.is_published(*k))?;
        Some(StartWait {
            key,
            by,
            before,
            due_ms: now_ms.saturating_add(START_WAIT_MS),
        })
    }
}

/// What a [`StartWait`] comes to at `now_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// The owner may still start the queue.
    Waits,
    /// The queue started, or it lost the stage: the wait ends.
    Over,
    /// The wait ran out and the stage moved on. The host tells the member who put it there.
    Late,
}

/// Ends `wait` once its queue started or lost the stage. Once it is due, the stage goes back to
/// what held it before, if that plays, and else an Open stage is left free to claim. A stage whose
/// stream went meanwhile goes where the mode sends it. In Elected the votes for the queue go too,
/// so the tally moves on from it. In round robin the turn passes, as if its member had nothing to
/// play.
pub fn check_start(state: &mut RoomState, wait: StartWait, now_ms: u64) -> Start {
    if state.stage != Some(wait.key) || state.is_published(wait.key) {
        return Start::Over;
    }
    if now_ms < wait.due_ms {
        return Start::Waits;
    }
    let _ = transact(state, |s| {
        s.clock = Clock(now_ms);
        if s.turns.is_some() {
            step(s, Event::Empty);
        } else {
            if s.mode == Mode::Elected {
                for m in s.members.values_mut() {
                    m.vote = m.vote.filter(|v| *v != wait.key);
                }
            }
            // Never back to a queue that has not started either, so two cannot trade the stage.
            s.stage = wait.before.filter(|b| s.is_published(*b));
            s.claimable = s.stage.is_none();
        }
        repair(s);
        Ok(())
    });
    Start::Late
}

/// Queue mode's stage and fallback. The head's queue source holds the stage once its owner
/// publishes it. Until then a live share on stage keeps it, and nothing else takes it: between
/// two tracks the stage stays empty, so the fallback's player is not resumed for a moment. With an
/// empty queue the stage is the live share on stage, else the fallback, else the pick Open makes.
/// The fallback is the live share that held the stage last, while it stays published.
fn queue_stage(
    s: &RoomState,
    current: Option<StreamKey>,
) -> (Option<StreamKey>, Option<StreamKey>) {
    let live = current.filter(|k| k.source != SourceId::QUEUE);
    let fallback = live.or(s.fallback.filter(|k| s.is_published(*k)));
    let head = s.queue.first().map(|e| StreamKey {
        member: e.owner,
        source: SourceId::QUEUE,
    });
    let stage = match head {
        Some(h) if s.is_published(h) => Some(h),
        Some(_) => live,
        None => fallback.or_else(|| first_live_share(s)),
    };
    (
        stage,
        fallback.or(stage.filter(|k| k.source != SourceId::QUEUE)),
    )
}

/// Whether a vote for `v` goes: a share once it is unpublished, a queue once its owner leaves.
fn stale_vote(s: &RoomState, v: StreamKey) -> bool {
    if v.source == SourceId::QUEUE {
        !s.members.contains_key(&v.member)
    } else {
        !s.is_published(v)
    }
}

/// The plurality of the votes that count: those for a stream that [`RoomState::can_win`].
fn elect(s: &RoomState, current: Option<StreamKey>) -> Option<StreamKey> {
    let mut tally: BTreeMap<StreamKey, usize> = BTreeMap::new();
    for key in s.members.values().filter_map(|m| m.vote) {
        if s.can_win(key) {
            *tally.entry(key).or_default() += 1;
        }
    }
    let Some(top) = tally.values().copied().max() else {
        return current;
    };
    let leads = |k: &StreamKey| tally.get(k) == Some(&top);
    current
        .filter(leads)
        .or_else(|| tally.keys().copied().find(leads))
}

/// Lowest non-queue stream of the first member who has one. Members who are away are skipped, so a
/// new pick never lands on a friend who may not come back.
fn first_live_share(s: &RoomState) -> Option<StreamKey> {
    s.members
        .iter()
        .filter(|(_, m)| !m.is_away())
        .find_map(|(&member, _)| live_share(s, member))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turns::{Block, Preset, Sequence};
    use proptest::prelude::*;

    const T: u64 = 10_000;

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }
    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }
    fn info(label: &str) -> SourceInfo {
        SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        }
    }
    /// A room with members 0..n named m0.., in `Open` mode.
    fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(&mut s, peer(i), format!("m{i}").into(), PeerAddr::default()).unwrap();
        }
        s
    }
    fn publish(s: &mut RoomState, who: u8, src: u8) {
        apply(
            s,
            MemberIdx(who),
            Intent::Publish(SourceId(src), info("x")),
            0,
        )
        .unwrap();
    }
    fn go(s: &mut RoomState, who: u8, i: Intent) -> Result<(), Reject> {
        apply(s, MemberIdx(who), i, 0)
    }
    fn mode(s: &mut RoomState, k: ModeKind) {
        go(s, 0, Intent::SetMode(k)).unwrap();
    }
    fn ended(id: u32, play: u32) -> Intent {
        Intent::TrackEnded { id, play }
    }
    fn set_repeat(s: &mut RoomState, who: u8, id: u32, repeat: Repeat) -> Result<(), Reject> {
        go(s, who, Intent::SetRepeat { id, repeat })
    }
    /// The head's owner ends its current play.
    fn end_head(s: &mut RoomState) {
        let e = s.queue[0].clone();
        go(s, e.owner.0, ended(e.id, e.played)).unwrap();
    }
    fn track(title: &str) -> Intent {
        Intent::Enqueue {
            title: title.into(),
            duration_ms: None,
        }
    }
    fn enqueue(s: &mut RoomState, who: u8, title: &str) -> u32 {
        let id = s.next_queue_id;
        go(s, who, track(title)).unwrap();
        id
    }
    fn ids(s: &RoomState) -> Vec<u32> {
        s.queue.iter().map(|e| e.id).collect()
    }
    fn rr() -> ModeKind {
        ModeKind::RoundRobin { turn_ms: T }
    }

    #[test]
    fn join_assigns_smallest_free_index_and_is_idempotent() {
        let mut s = room(3);
        leave(&mut s, MemberIdx(1));
        assert_eq!(
            join(&mut s, peer(9), "new".into(), PeerAddr::default()),
            Ok(MemberIdx(1))
        );
        let epoch = s.epoch;
        assert_eq!(
            join(&mut s, peer(9), "new".into(), PeerAddr::default()),
            Ok(MemberIdx(1))
        );
        assert_eq!(s.epoch, epoch);
        assert_eq!(
            join(&mut s, peer(9), "renamed".into(), PeerAddr::default()),
            Ok(MemberIdx(1))
        );
        assert_eq!(s.members[&MemberIdx(1)].name, "renamed");
        assert_eq!(s.epoch, epoch + 1);
    }

    #[test]
    fn a_member_brings_its_avatar_and_changes_only_its_own() {
        let green = Avatar::default();
        let odd = Avatar::random([3; 8]);
        let mut s = RoomState::default();
        join(
            &mut s,
            peer(0),
            Profile::new("ann", odd),
            PeerAddr::default(),
        )
        .unwrap();
        join(&mut s, peer(1), "bo".into(), PeerAddr::default()).unwrap();
        assert_eq!(s.members[&MemberIdx(0)].avatar, odd);
        assert_eq!(
            s.members[&MemberIdx(1)].avatar,
            green,
            "a name alone brings the default"
        );

        let epoch = s.epoch;
        let wild = Avatar::random([200; 8]);
        go(&mut s, 1, Intent::SetAvatar(wild)).unwrap();
        assert_eq!(s.members[&MemberIdx(1)].avatar, wild);
        assert_eq!(s.members[&MemberIdx(0)].avatar, odd);
        assert_eq!(s.epoch, epoch + 1);
        // The same avatar again changes nothing.
        go(&mut s, 1, Intent::SetAvatar(wild)).unwrap();
        assert_eq!(s.epoch, epoch + 1);
        assert_eq!(
            go(&mut s, 7, Intent::SetAvatar(wild)),
            Err(Reject::NotInRoom)
        );

        // A member that comes back brings the avatar it has now, and keeps its index.
        away(&mut s, MemberIdx(1), 99);
        let again = join(
            &mut s,
            peer(1),
            Profile::new("bo", green),
            PeerAddr::default(),
        );
        assert_eq!(again, Ok(MemberIdx(1)));
        assert_eq!(s.members[&MemberIdx(1)].avatar, green);
        // A refused join changes no avatar.
        let taken = join(
            &mut s,
            peer(1),
            Profile::new("ann", odd),
            PeerAddr::default(),
        );
        assert_eq!(taken, Err(Reject::NameTaken));
        assert_eq!(s.members[&MemberIdx(1)].avatar, green);
    }

    #[test]
    fn join_name_rules() {
        let mut s = RoomState::default();
        assert_eq!(
            join(&mut s, peer(0), "  ann  ".into(), PeerAddr::default()),
            Ok(MemberIdx(0))
        );
        assert_eq!(s.members[&MemberIdx(0)].name, "ann");
        for bad in ["", "   ", &"x".repeat(33)] {
            assert_eq!(
                join(&mut s, peer(1), bad.into(), PeerAddr::default()),
                Err(Reject::BadName),
                "{bad:?}"
            );
        }
        // 32 chars of 4 bytes each is fine: chars are counted, not bytes.
        assert!(join(&mut s, peer(1), "😀".repeat(32).into(), PeerAddr::default()).is_ok());
        assert_eq!(
            join(&mut s, peer(2), "😀".repeat(33).into(), PeerAddr::default()),
            Err(Reject::BadName)
        );
        assert_eq!(
            join(&mut s, peer(0), String::new().into(), PeerAddr::default()),
            Err(Reject::BadName)
        );
    }

    #[test]
    fn join_rejects_a_name_another_member_holds() {
        let mut s = room(2);
        let epoch = s.epoch;
        assert_eq!(
            join(&mut s, peer(5), " M1 ".into(), PeerAddr::default()),
            Err(Reject::NameTaken)
        );
        assert_eq!(
            join(&mut s, peer(0), "m1".into(), PeerAddr::default()),
            Err(Reject::NameTaken),
            "a rename onto a taken name"
        );
        assert_eq!(s.epoch, epoch);
        assert_eq!(
            join(&mut s, peer(1), "M1".into(), PeerAddr::default()),
            Ok(MemberIdx(1))
        );
        assert_eq!(s.members[&MemberIdx(1)].name, "M1", "own name, new case");
    }

    #[test]
    fn text_that_can_reorder_or_break_lines_is_rejected() {
        let mut s = room(1);
        for bad in [
            "a\u{7}b",
            "a\nb",
            "x\u{2028}y",
            "\u{202E}nna",
            "x\u{2066}y",
            "x\u{FFF9}y",
        ] {
            assert_eq!(
                join(&mut s, peer(1), bad.into(), PeerAddr::default()),
                Err(Reject::BadName),
                "{bad:?}"
            );
            assert_eq!(
                go(&mut s, 0, Intent::Publish(SourceId(0), info(bad))),
                Err(Reject::BadLabel),
                "{bad:?}"
            );
            let enqueue = Intent::Enqueue {
                title: bad.into(),
                duration_ms: None,
            };
            assert_eq!(go(&mut s, 0, enqueue), Err(Reject::BadTitle), "{bad:?}");
        }
        assert!(join(&mut s, peer(1), "Zoë 🎧 ann-2".into(), PeerAddr::default()).is_ok());
        assert!(
            join(
                &mut s,
                peer(2),
                "pride 🏳\u{FE0F}\u{200D}🌈".into(),
                PeerAddr::default()
            )
            .is_ok()
        );
        // Persian needs the zero-width non-joiner, and Hebrew text uses the right-to-left mark.
        assert!(
            join(
                &mut s,
                peer(3),
                "علی\u{200C}رضا".into(),
                PeerAddr::default()
            )
            .is_ok()
        );
        let hebrew = Intent::Enqueue {
            title: "שיר\u{200F} 2".into(),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, hebrew), Ok(()));
    }

    #[test]
    fn invisible_characters_do_not_make_a_new_name() {
        let mut s = room(1);
        for lookalike in [
            "m\u{200D}0",
            "M0\u{FE0F}",
            "m0\u{034F}",
            "m0\u{E0100}",
            "m0\u{E0041}",
            "m0\u{180B}",
            "\u{200B}m0",
            "m\u{AD}0",
        ] {
            assert_eq!(
                join(&mut s, peer(1), lookalike.into(), PeerAddr::default()),
                Err(Reject::NameTaken),
                "{lookalike:?}"
            );
        }
        for blank in ["\u{200D}", "\u{FE0F}", "\u{3164}", "\u{200B} \u{FEFF}"] {
            assert_eq!(
                join(&mut s, peer(1), blank.into(), PeerAddr::default()),
                Err(Reject::BadName),
                "{blank:?}"
            );
        }
    }

    #[test]
    fn direction_marks_and_spacing_cannot_forge_a_name() {
        let mut s = room(1);
        join(&mut s, peer(1), "🎧🎸".into(), PeerAddr::default()).unwrap();
        join(&mut s, peer(2), "ann bo".into(), PeerAddr::default()).unwrap();
        // A direction mark reorders the emoji around it, so the first draws as 🎧🎸.
        for forged in ["\u{200F}🎸🎧\u{200F}", "\u{61C}🎸🎧", "a\u{200E}b"] {
            assert_eq!(
                join(&mut s, peer(3), forged.into(), PeerAddr::default()),
                Err(Reject::BadName),
                "{forged:?}"
            );
        }
        for spaced in ["ann\u{A0}bo", "ann  bo", "ann\u{3000}bo"] {
            assert_eq!(
                join(&mut s, peer(3), spaced.into(), PeerAddr::default()),
                Err(Reject::NameTaken),
                "{spaced:?}"
            );
        }
    }

    #[test]
    fn join_full_room() {
        let mut s = room(16);
        let epoch = s.epoch;
        assert_eq!(
            join(&mut s, peer(99), "late".into(), PeerAddr::default()),
            Err(Reject::RoomFull)
        );
        assert_eq!(s.epoch, epoch);
        // an existing peer can still rejoin a full room
        assert_eq!(
            join(&mut s, peer(5), "m5".into(), PeerAddr::default()),
            Ok(MemberIdx(5))
        );
    }

    #[test]
    fn leave_cleans_everything_the_member_owned() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        go(&mut s, 2, Intent::Vote(Some(key(1, 0)))).unwrap();
        enqueue(&mut s, 1, "a");
        enqueue(&mut s, 2, "b");
        leave(&mut s, MemberIdx(1));
        assert!(!s.members.contains_key(&MemberIdx(1)));
        assert_eq!(
            s.stage,
            Some(key(2, 0)),
            "Open moves to the remaining stream"
        );
        assert!(s.members.values().all(|m| m.vote.is_none()));
        assert_eq!(
            s.queue.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["b"]
        );
        let epoch = s.epoch;
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.epoch, epoch);
    }

    #[test]
    fn unknown_sender_is_rejected() {
        let mut s = room(1);
        assert_eq!(
            apply(&mut s, MemberIdx(7), Intent::Skip(0), 0),
            Err(Reject::NotInRoom)
        );
    }

    #[test]
    fn publish_and_unpublish() {
        let mut s = room(1);
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(0), info(""))),
            Err(Reject::BadLabel)
        );
        let long = info(&"l".repeat(65));
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(0), long)),
            Err(Reject::BadLabel)
        );
        publish(&mut s, 0, 0);
        go(&mut s, 0, Intent::Publish(SourceId(0), info("renamed"))).unwrap();
        assert_eq!(
            s.members[&MemberIdx(0)].sources[&SourceId(0)].label,
            "renamed"
        );
        for i in 1..8 {
            publish(&mut s, 0, i);
        }
        let epoch = s.epoch;
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(9), info("x"))),
            Err(Reject::TooManySources)
        );
        assert_eq!(s.epoch, epoch);
        // updating an existing source is not "a ninth source"
        go(&mut s, 0, Intent::Publish(SourceId(3), info("again"))).unwrap();
        assert_eq!(
            go(&mut s, 0, Intent::Unpublish(SourceId(200))),
            Err(Reject::UnknownStream(key(0, 200)))
        );
    }

    #[test]
    fn unpublish_clears_stage_and_votes() {
        let mut s = room(2);
        publish(&mut s, 0, 0);
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        go(&mut s, 1, Intent::Vote(Some(key(0, 0)))).unwrap();
        go(&mut s, 0, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.stage, None);
        assert_eq!(s.members[&MemberIdx(1)].vote, None);
    }

    #[test]
    fn set_mode_in_every_mode() {
        let mut s = room(2);
        for kind in [
            ModeKind::Elected,
            ModeKind::Queue,
            ModeKind::Open,
            rr(),
            ModeKind::Open,
        ] {
            go(&mut s, 0, Intent::SetMode(kind)).unwrap();
        }
        let before = s.clone();
        go(&mut s, 0, Intent::SetMode(ModeKind::Open)).unwrap();
        assert_eq!(s, before, "same mode is no change");
        for turn_ms in [T - 1, 3_600_001, 0] {
            assert_eq!(
                go(&mut s, 0, Intent::SetMode(ModeKind::RoundRobin { turn_ms })),
                Err(Reject::BadTurn)
            );
        }
        // A turn that plays is 0.4.0's: its limit, and its deadline on the host's clock.
        for turn_ms in [T, 3_600_000] {
            let mut s = room(2);
            publish(&mut s, 1, 0);
            apply(
                &mut s,
                MemberIdx(0),
                Intent::SetMode(ModeKind::RoundRobin { turn_ms }),
                500,
            )
            .unwrap();
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms,
                    next_at_ms: 500 + turn_ms
                }
            );
        }
    }

    #[test]
    fn take_stage_only_in_open_for_published_streams() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        assert_eq!(
            go(&mut s, 0, Intent::TakeStage(key(1, 5))),
            Err(Reject::UnknownStream(key(1, 5)))
        );
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)));
        for k in [ModeKind::Elected, rr(), ModeKind::Queue] {
            mode(&mut s, k);
            assert_eq!(
                go(&mut s, 0, Intent::TakeStage(key(1, 0))),
                Err(Reject::WrongMode)
            );
        }
    }

    #[test]
    fn vote_is_stored_in_any_mode_but_only_moves_stage_when_elected() {
        for k in [ModeKind::Open, ModeKind::Elected, rr(), ModeKind::Queue] {
            let mut s = room(2);
            publish(&mut s, 0, 0);
            publish(&mut s, 1, 0);
            mode(&mut s, k);
            let stage_before = s.stage;
            assert_eq!(
                go(&mut s, 0, Intent::Vote(Some(key(1, 4)))),
                Err(Reject::UnknownStream(key(1, 4)))
            );
            go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
            assert_eq!(s.members[&MemberIdx(0)].vote, Some(key(1, 0)), "{k:?}");
            if k == ModeKind::Elected {
                assert_eq!(s.stage, Some(key(1, 0)));
            } else {
                assert_eq!(s.stage, stage_before, "{k:?}");
            }
            go(&mut s, 0, Intent::Vote(None)).unwrap();
            assert_eq!(s.members[&MemberIdx(0)].vote, None);
        }
    }

    #[test]
    fn elected_plurality_ties_and_no_votes() {
        let mut s = room(4);
        mode(&mut s, ModeKind::Elected);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        assert_eq!(s.stage, None, "no votes and nothing current");
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)));
        go(&mut s, 1, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)), "tie keeps the current stage");
        go(&mut s, 3, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(2, 0)), "plurality wins");
        go(&mut s, 1, Intent::Vote(None)).unwrap();
        go(&mut s, 3, Intent::Vote(None)).unwrap();
        go(&mut s, 0, Intent::Vote(None)).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)), "no votes keeps a valid stage");
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.stage, None, "no votes and invalid stage");
    }

    #[test]
    fn open_stage_moves_to_lowest_published_stream_when_empty_or_stale() {
        let mut s = room(3);
        assert_eq!(s.stage, None);
        publish(&mut s, 2, 4);
        assert_eq!(
            s.stage,
            Some(key(2, 4)),
            "first publisher takes the empty stage"
        );
        publish(&mut s, 1, 7);
        publish(&mut s, 1, 5);
        assert_eq!(s.stage, Some(key(2, 4)), "a published stage is kept");
        go(&mut s, 2, Intent::Unpublish(SourceId(4))).unwrap();
        assert_eq!(s.stage, Some(key(1, 5)), "lowest remaining stream");
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.stage, None);
        publish(&mut s, 0, SourceId::QUEUE.0);
        assert_eq!(s.stage, None, "queue sources never take the stage");
    }

    /// Member `m`'s own queue on stage.
    fn queue_of(m: u8) -> StreamKey {
        key(m, SourceId::QUEUE.0)
    }

    #[test]
    fn in_open_any_member_puts_a_queue_on_stage() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        for who in [1, 2] {
            assert_eq!(
                go(&mut s, who, Intent::TakeStage(queue_of(1))),
                Err(Reject::UnknownStream(queue_of(1))),
                "an empty queue has nothing to play"
            );
        }
        let a = enqueue(&mut s, 1, "a");
        enqueue(&mut s, 2, "b");
        go(&mut s, 2, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(s.stage, Some(queue_of(1)), "a friend's queue");
        assert_eq!(
            s.current_track().map(|e| e.id),
            Some(a),
            "plays its owner's track, not the picker's"
        );
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(
            s.stage,
            Some(queue_of(1)),
            "before the queue source is published"
        );
        assert_eq!(s.current_track().map(|e| e.id), Some(a));
        publish(&mut s, 1, 255);
        assert_eq!(s.stage, Some(queue_of(1)));
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        assert_eq!(
            s.stage,
            Some(key(0, 0)),
            "anyone can still take the stage from a queue"
        );
        assert_eq!(
            s.current_track(),
            None,
            "off stage, a personal queue does not play"
        );
        assert_eq!(s.queue.len(), 2, "and keeps its tracks");
        assert!(!s.claimable);
    }

    #[test]
    fn a_queue_whose_owner_is_away_cannot_take_the_stage() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        enqueue(&mut s, 1, "a");
        away(&mut s, MemberIdx(1), T);
        let before = s.clone();
        assert_eq!(
            go(&mut s, 2, Intent::TakeStage(queue_of(1))),
            Err(Reject::UnknownStream(queue_of(1))),
            "nobody is there to start it"
        );
        assert_eq!(s, before);
        join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
        go(&mut s, 2, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(s.stage, Some(queue_of(1)), "once its owner is back");
    }

    /// Member `by` puts `owner`'s queue on stage at `now`, and the host starts its wait.
    fn pick(s: &mut RoomState, by: u8, owner: u8, now: u64) -> StartWait {
        let before = s.stage;
        apply(s, MemberIdx(by), Intent::TakeStage(queue_of(owner)), now).unwrap();
        StartWait::after_move(s, Some(MemberIdx(by)), before, now).unwrap()
    }

    #[test]
    fn a_queue_that_does_not_start_in_time_gives_the_stage_back() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        enqueue(&mut s, 2, "a");
        let wait = pick(&mut s, 0, 2, 100);
        assert_eq!(wait.by, Some(MemberIdx(0)), "the picker hears if it fails");
        assert_eq!(wait.due_ms, 100 + START_WAIT_MS);
        assert_eq!(check_start(&mut s, wait, wait.due_ms - 1), Start::Waits);
        assert_eq!(s.stage, Some(queue_of(2)));
        let epoch = s.epoch;
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(
            s.stage,
            Some(key(1, 0)),
            "the share it interrupted, not the lowest live share"
        );
        assert!(!s.claimable);
        assert_eq!(s.epoch, epoch + 1);
        assert_eq!(check_start(&mut s, wait, wait.due_ms + 1), Start::Over);
    }

    #[test]
    fn a_free_stage_stays_free_when_the_queue_put_on_it_does_not_start() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        let a = enqueue(&mut s, 1, "a");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert!(s.claimable && s.stage.is_none());
        enqueue(&mut s, 2, "b");
        let wait = pick(&mut s, 0, 2, 0);
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(s.stage, None, "a live share does not take it on its own");
        assert!(s.claimable);
    }

    #[test]
    fn a_queue_that_starts_or_loses_the_stage_ends_its_wait() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        enqueue(&mut s, 1, "a");
        let wait = pick(&mut s, 2, 1, 0);
        publish(&mut s, 1, SourceId::QUEUE.0);
        let started = s.clone();
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Over);
        assert_eq!(s, started, "a queue that started keeps the stage");

        go(&mut s, 1, Intent::Unpublish(SourceId::QUEUE)).unwrap();
        let wait = pick(&mut s, 2, 1, 0);
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        let moved = s.clone();
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Over);
        assert_eq!(s, moved, "a later pick is left alone");

        assert_eq!(
            StartWait::after_move(&s, Some(MemberIdx(0)), Some(queue_of(1)), 0),
            None,
            "a live share needs no wait"
        );
    }

    #[test]
    fn a_personal_queue_plays_only_its_owners_tracks_in_their_order() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        let c = enqueue(&mut s, 1, "c");
        assert_eq!(ids(&s), [a, b, c]);
        go(&mut s, 2, Intent::TakeStage(queue_of(2))).unwrap();
        assert_eq!(
            s.current_track().map(|e| e.id),
            Some(b),
            "not the room's head"
        );
        let before = s.clone();
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s, before, "a track off stage cannot end");
        go(&mut s, 2, ended(b, 0)).unwrap();
        assert_eq!(ids(&s), [a, c]);
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s.stage, Some(queue_of(1)));
        assert_eq!(s.current_track().map(|e| e.id), Some(c));
    }

    #[test]
    fn a_queue_that_runs_out_leaves_the_stage_for_anyone_to_claim() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        let a = enqueue(&mut s, 1, "a");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        publish(&mut s, 1, 255);
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s.stage, None, "its owner is taken off stage");
        assert!(s.claimable);
        tick(&mut s, 1_000);
        go(&mut s, 1, Intent::Unpublish(SourceId::QUEUE)).unwrap();
        apply(
            &mut s,
            MemberIdx(0),
            Intent::Publish(SourceId(0), info("new label")),
            0,
        )
        .unwrap();
        assert_eq!(
            s.stage, None,
            "a share that was already live does not fill it"
        );
        publish(&mut s, 2, 1);
        assert_eq!(
            s.stage,
            Some(key(2, 1)),
            "the first share started claims it"
        );
        assert!(!s.claimable);

        let mut s = room(2);
        publish(&mut s, 0, 0);
        let a = enqueue(&mut s, 1, "a");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert!(s.claimable);
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        assert_eq!(
            (s.stage, s.claimable),
            (Some(key(0, 0)), false),
            "taking the stage claims it"
        );
    }

    #[test]
    fn a_looped_track_keeps_its_owner_on_stage() {
        let mut s = room(2);
        let a = enqueue(&mut s, 1, "a");
        set_repeat(&mut s, 1, a, Repeat::Loop).unwrap();
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        for play in 0..3 {
            go(&mut s, 1, ended(a, play)).unwrap();
            assert_eq!(s.stage, Some(queue_of(1)));
            let now = s.current_track().map(|e| (e.id, e.played));
            assert_eq!(now, Some((a, play + 1)));
        }
        set_repeat(&mut s, 1, a, Repeat::Off).unwrap();
        go(&mut s, 1, ended(a, 3)).unwrap();
        assert_eq!((s.stage, s.claimable), (None, true));
    }

    #[test]
    fn a_queue_on_stage_that_loses_its_last_track_frees_the_stage() {
        for how in ["removed", "skipped", "owner left"] {
            let mut s = room(3);
            publish(&mut s, 2, 0);
            let a = enqueue(&mut s, 1, "a");
            go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
            match how {
                "removed" => go(&mut s, 1, Intent::RemoveQueued(a)).unwrap(),
                "skipped" => go(&mut s, 2, Intent::Skip(a)).unwrap(),
                _ => leave(&mut s, MemberIdx(1)),
            }
            assert_eq!((s.stage, s.claimable), (None, true), "{how}");
        }
    }

    #[test]
    fn skip_in_open_ends_only_the_track_on_stage() {
        let mut s = room(2);
        let a = enqueue(&mut s, 0, "a");
        let b = enqueue(&mut s, 1, "b");
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(s, before, "nothing plays, so a Skip changes nothing");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(ids(&s), [a, b], "a track off stage is not skipped");
        go(&mut s, 0, Intent::Skip(b)).unwrap();
        assert_eq!(ids(&s), [a]);
    }

    #[test]
    fn a_queue_on_stage_keeps_it_from_queue_mode_to_open() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        publish(&mut s, 1, 255);
        assert_eq!(s.stage, Some(queue_of(1)));
        mode(&mut s, ModeKind::Open);
        assert_eq!(
            s.stage,
            Some(queue_of(1)),
            "its owner plays on from their own queue"
        );
        assert_eq!(s.current_track().map(|e| e.id), Some(a));
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert!(s.claimable);
        mode(&mut s, ModeKind::Elected);
        assert!(!s.claimable, "only Open leaves the stage free to claim");
    }

    #[test]
    fn elected_tie_keeps_the_stage_only_when_it_is_a_tied_leader() {
        let mut s = room(5);
        for m in 0..3 {
            publish(&mut s, m, 0);
        }
        mode(&mut s, ModeKind::Elected);
        let (x, y, z) = (key(0, 0), key(1, 0), key(2, 0));
        for (voter, target) in [(0, x), (1, x), (2, x), (3, y), (4, z)] {
            go(&mut s, voter, Intent::Vote(Some(target))).unwrap();
        }
        assert_eq!(s.stage, Some(x));
        go(&mut s, 1, Intent::Vote(Some(y))).unwrap();
        assert_eq!(s.stage, Some(x), "x=2 y=2: x is a tied leader and stays");
        go(&mut s, 2, Intent::Vote(Some(z))).unwrap();
        assert_eq!(s.stage, Some(y), "x=1 y=2 z=2: x lost, lowest leader wins");
    }

    #[test]
    fn open_stage_survives_switch_to_elected_without_votes() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        mode(&mut s, ModeKind::Elected);
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn round_robin_rotates_in_member_order_skipping_queue_sources() {
        let mut s = room(4);
        publish(&mut s, 0, 7);
        publish(&mut s, 0, 3);
        publish(&mut s, 1, 255); // queue source only: never on the rotation
        publish(&mut s, 3, 1);
        apply(&mut s, MemberIdx(0), Intent::SetMode(rr()), 1_000).unwrap();
        assert_eq!(s.stage, Some(key(0, 7)), "the open stage is kept on switch");
        let epoch = s.epoch;
        assert!(!tick(&mut s, 10_999));
        assert_eq!(s.epoch, epoch);
        assert!(tick(&mut s, 11_000));
        assert_eq!(s.stage, Some(key(3, 1)));
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
        assert!(tick(&mut s, 25_000));
        assert_eq!(s.stage, Some(key(0, 3)), "wraps");
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 35_000
            }
        );
        assert_eq!(s.epoch, epoch + 2);
    }

    #[test]
    fn round_robin_repairs_when_the_performer_leaves_and_idles_when_nobody_publishes() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        mode(&mut s, rr());
        assert_eq!(s.stage, Some(key(1, 0)));
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.stage, Some(key(2, 0)));
        leave(&mut s, MemberIdx(2));
        assert_eq!(s.stage, None);
        assert!(
            !tick(&mut s, 100_000),
            "an idle stage has no deadline to pass"
        );
        assert_eq!(s.stage, None);
        assert!(matches!(
            s.mode,
            Mode::RoundRobin {
                next_at_ms: u64::MAX,
                ..
            }
        ));
        assert!(!tick(&mut room(1), 1_000_000), "other modes ignore tick");
    }

    #[test]
    fn queue_lifecycle() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(
            go(&mut s, 0, Intent::RemoveQueued(9)),
            Err(Reject::UnknownQueueEntry(9))
        );
        let empty = Intent::Enqueue {
            title: String::new(),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, empty), Err(Reject::BadTitle));
        let long = Intent::Enqueue {
            title: "t".repeat(129),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, long), Err(Reject::BadTitle));

        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        let c = enqueue(&mut s, 1, "c");
        assert_eq!((a, b, c), (0, 1, 2));
        assert_eq!(s.queue[0].owner, MemberIdx(1));
        assert_eq!(
            s.stage, None,
            "head owner has not published the queue source"
        );
        publish(&mut s, 1, 255);
        assert_eq!(s.stage, Some(key(1, 255)));

        // stale or foreign TrackEnded: Ok, no change, no epoch bump
        let before = s.clone();
        go(&mut s, 2, ended(a, 0)).unwrap();
        go(&mut s, 1, ended(b, 0)).unwrap();
        go(&mut s, 1, ended(77, 0)).unwrap();
        go(&mut s, 1, ended(a, 1)).unwrap();
        assert_eq!(s, before);

        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s.queue.iter().map(|e| e.id).collect::<Vec<_>>(), [b, c]);
        assert_eq!(s.stage, None, "new head's owner has no queue source");
        go(&mut s, 0, Intent::RemoveQueued(b)).unwrap();
        assert_eq!(s.stage, Some(key(1, 255)));
        go(&mut s, 0, Intent::Skip(c)).unwrap();
        assert!(s.queue.is_empty());
        assert_eq!(s.stage, None);
        assert_eq!(enqueue(&mut s, 0, "d"), 3, "ids are never reused");
    }

    #[test]
    fn a_live_share_holds_the_stage_after_the_last_queued_track_ends() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.stage, Some(key(1, 0)), "an empty queue keeps the share");
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        assert_eq!(s.stage, Some(key(0, 255)), "the queue takes the stage");
        assert_eq!(s.fallback, Some(key(1, 0)));
        end_head(&mut s);
        assert!(s.queue.is_empty());
        assert_eq!(s.stage, Some(key(1, 0)), "the live share holds the stage");
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn the_queue_hands_the_stage_back_to_the_share_it_took_it_from() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 1);
        go(&mut s, 2, Intent::TakeStage(key(2, 1))).unwrap();
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.stage, Some(key(2, 1)), "not the lowest: the one on stage");
        let a = enqueue(&mut s, 0, "a");
        assert_eq!(s.stage, Some(key(2, 1)), "the share waits for the head");
        publish(&mut s, 0, 255);
        assert_eq!(s.stage, Some(key(0, 255)));
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(
            s.stage,
            Some(key(2, 1)),
            "back to the share, not the lowest"
        );
        assert_eq!(s.fallback, Some(key(2, 1)));
    }

    #[test]
    fn queuing_a_song_takes_the_stage_back_from_the_share() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        end_head(&mut s);
        assert_eq!(s.stage, Some(key(1, 0)));
        // The owner's queue source is still published while it plays out its last track.
        enqueue(&mut s, 1, "b");
        assert_eq!(s.stage, Some(key(1, 0)), "until b's owner publishes");
        publish(&mut s, 1, 255);
        assert_eq!(s.stage, Some(key(1, 255)), "the head takes the stage");
        let c = enqueue(&mut s, 0, "c");
        end_head(&mut s);
        assert_eq!(
            s.stage,
            Some(key(0, 255)),
            "a published next head plays at once"
        );
        go(&mut s, 0, Intent::Unpublish(SourceId::QUEUE)).unwrap();
        assert_eq!(s.stage, None, "a gap between tracks stays empty");
        assert_eq!(s.fallback, Some(key(1, 0)), "and keeps the fallback");
        go(&mut s, 0, Intent::RemoveQueued(c)).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn the_fallback_repicks_when_its_share_goes() {
        let mut s = room(4);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        publish(&mut s, 3, 0);
        go(&mut s, 0, Intent::TakeStage(key(3, 0))).unwrap();
        mode(&mut s, ModeKind::Queue);
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        go(&mut s, 3, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.fallback, None, "an unpublished fallback is dropped");
        assert_eq!(s.stage, Some(key(0, 255)), "the queue keeps playing");
        end_head(&mut s);
        assert_eq!(s.stage, Some(key(1, 0)), "the lowest live share");
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.stage, Some(key(2, 0)), "the stage share unpublished");
        leave(&mut s, MemberIdx(2));
        assert_eq!(s.stage, None, "nothing is shared");
        assert_eq!(s.fallback, None);
        publish(&mut s, 3, 4);
        assert_eq!(s.stage, Some(key(3, 4)), "a new share starts the stage");
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn a_member_back_from_away_can_take_an_empty_stage() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        publish(&mut s, 1, 0);
        away(&mut s, MemberIdx(1), T);
        end_head(&mut s);
        assert_eq!(s.stage, None, "a new pick skips a member who is away");
        join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)), "back, and on stage");
    }

    #[test]
    fn other_modes_keep_their_stage_and_hold_no_fallback() {
        // Open moves a stale stage to a live share. Elected with no votes empties it. Round robin
        // puts the stage on the member on turn (see the round robin tests).
        let repick = [Some(key(1, 0)), None];
        for (k, want) in [ModeKind::Open, ModeKind::Elected].into_iter().zip(repick) {
            let mut s = room(3);
            publish(&mut s, 1, 0);
            publish(&mut s, 2, 0);
            go(&mut s, 0, Intent::TakeStage(key(2, 0))).unwrap();
            mode(&mut s, k);
            enqueue(&mut s, 0, "a");
            publish(&mut s, 0, 255);
            end_head(&mut s);
            assert_eq!(s.stage, Some(key(2, 0)), "{k:?}");
            assert_eq!(s.fallback, None, "{k:?}");
            go(&mut s, 2, Intent::Unpublish(SourceId(0))).unwrap();
            assert_eq!(s.stage, want, "{k:?} re-picks as before");
        }
        // Leaving Queue mode forgets the fallback.
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.fallback, Some(key(1, 0)));
        mode(&mut s, ModeKind::Open);
        assert_eq!((s.stage, s.fallback), (Some(key(1, 0)), None));
    }

    #[test]
    fn only_the_owner_or_the_host_sets_a_repeat_within_the_limit() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        let before = s.clone();
        assert_eq!(
            set_repeat(&mut s, 2, a, Repeat::Loop),
            Err(Reject::NotYours)
        );
        for bad in [Repeat::Times(0), Repeat::Times(MAX_REPEAT + 1)] {
            assert_eq!(set_repeat(&mut s, 1, a, bad), Err(Reject::BadRepeat));
        }
        assert_eq!(
            set_repeat(&mut s, 1, 9, Repeat::Loop),
            Err(Reject::UnknownQueueEntry(9))
        );
        assert_eq!(s, before);
        set_repeat(&mut s, 1, a, Repeat::Times(MAX_REPEAT)).unwrap();
        assert_eq!(s.queue[0].repeat, Repeat::Times(MAX_REPEAT));
        set_repeat(&mut s, 0, a, Repeat::Loop).unwrap();
        assert_eq!(s.queue[0].repeat, Repeat::Loop, "the host may too");
        let epoch = s.epoch;
        set_repeat(&mut s, 1, a, Repeat::Loop).unwrap();
        assert_eq!(s.epoch, epoch, "the same repeat changes nothing");
        // Outside Queue mode too, like RemoveQueued.
        assert_eq!(s.mode, Mode::Open);
    }

    #[test]
    fn a_looping_track_alone_plays_again_until_it_is_turned_off() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        publish(&mut s, 1, 255);
        set_repeat(&mut s, 1, a, Repeat::Loop).unwrap();
        for play in 0..3 {
            assert_eq!((s.queue[0].id, s.queue[0].played), (a, play));
            end_head(&mut s);
            assert_eq!(ids(&s), [a], "play {play}");
            assert_eq!(s.stage, Some(key(1, 255)), "the stage stays on it");
        }
        // A resent end names a play that is over, so it changes nothing.
        let before = s.clone();
        go(&mut s, 1, ended(a, 2)).unwrap();
        assert_eq!(s, before);
        set_repeat(&mut s, 0, a, Repeat::Off).unwrap();
        end_head(&mut s);
        assert!(s.queue.is_empty());
    }

    #[test]
    fn a_repeat_count_plays_that_many_more_times() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        set_repeat(&mut s, 1, a, Repeat::Times(2)).unwrap();
        end_head(&mut s);
        assert_eq!(s.queue[0].repeat, Repeat::Times(1));
        end_head(&mut s);
        assert_eq!(s.queue[0].repeat, Repeat::Off);
        assert_eq!(s.queue[0].played, 2);
        end_head(&mut s);
        assert!(s.queue.is_empty(), "three plays in all");
    }

    #[test]
    fn a_loop_lets_friends_play_between_its_plays() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 0, "a");
        set_repeat(&mut s, 0, a, Repeat::Loop).unwrap();
        let b1 = enqueue(&mut s, 1, "b1");
        let b2 = enqueue(&mut s, 1, "b2");
        let c1 = enqueue(&mut s, 2, "c1");
        assert_eq!(ids(&s), [a, b1, c1, b2]);
        end_head(&mut s);
        // The head is not a turn, so b2 is b's first turn after b1 and a's comes after it.
        assert_eq!(
            ids(&s),
            [b1, c1, b2, a],
            "a waits for its turn in the round"
        );
        for _ in 0..3 {
            end_head(&mut s);
        }
        assert_eq!(ids(&s), [a]);
        end_head(&mut s);
        assert_eq!(ids(&s), [a], "alone again, it plays on");
    }

    #[test]
    fn a_repeat_plays_before_its_owners_other_tracks_in_their_slots() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a1 = enqueue(&mut s, 0, "a1");
        let a2 = enqueue(&mut s, 0, "a2");
        let b1 = enqueue(&mut s, 1, "b1");
        let a3 = enqueue(&mut s, 0, "a3");
        assert_eq!(ids(&s), [a1, a2, b1, a3]);
        set_repeat(&mut s, 0, a1, Repeat::Times(1)).unwrap();
        end_head(&mut s);
        // a2 would have played next, so the repeat takes that slot and b1 keeps its place.
        assert_eq!(ids(&s), [a1, b1, a2, a3]);
        let owners: Vec<u8> = s.queue.iter().map(|e| e.owner.0).collect();
        assert_eq!(owners, [0, 1, 0, 0]);
    }

    #[test]
    fn skip_and_remove_end_a_repeating_entry() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        set_repeat(&mut s, 1, a, Repeat::Loop).unwrap();
        set_repeat(&mut s, 1, b, Repeat::Times(3)).unwrap();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(ids(&s), [b], "Skip ends the loop with its entry");
        go(&mut s, 1, Intent::RemoveQueued(b)).unwrap();
        assert!(s.queue.is_empty());
    }

    fn set_effects(s: &mut RoomState, who: u8, id: u32, effects: Effects) -> Result<(), Reject> {
        go(s, who, Intent::SetEffects { id, effects })
    }

    const NIGHTCORE: Effects = Effects {
        speed: 125,
        ..Effects::NONE
    };

    #[test]
    fn only_the_owner_or_the_host_sets_effects_within_the_limits() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        assert_eq!(
            s.queue[0].effects,
            Effects::NONE,
            "a new entry plays as it is"
        );
        let before = s.clone();
        assert_eq!(set_effects(&mut s, 2, a, NIGHTCORE), Err(Reject::NotYours));
        let off = |f: fn(&mut Effects)| {
            let mut e = Effects::NONE;
            f(&mut e);
            e
        };
        for bad in [
            off(|e| e.speed = *SPEEDS.start() - 1),
            off(|e| e.speed = *SPEEDS.end() + 1),
            off(|e| e.pitch = Some(MAX_PITCH as i8 + 1)),
            off(|e| e.pitch = Some(-(MAX_PITCH as i8) - 1)),
            off(|e| e.pitch = Some(i8::MIN)),
            off(|e| e.bass_db = MAX_BASS_DB + 1),
            off(|e| e.reverb = MAX_REVERB + 1),
        ] {
            assert_eq!(set_effects(&mut s, 1, a, bad), Err(Reject::BadEffects));
        }
        assert_eq!(
            set_effects(&mut s, 1, 9, NIGHTCORE),
            Err(Reject::UnknownQueueEntry(9))
        );
        assert_eq!(s, before);
        set_effects(&mut s, 1, a, NIGHTCORE).unwrap();
        assert_eq!(s.queue[0].effects, NIGHTCORE);
        let most = Effects {
            speed: *SPEEDS.end(),
            pitch: Some(-(MAX_PITCH as i8)),
            bass_db: MAX_BASS_DB,
            reverb: MAX_REVERB,
        };
        set_effects(&mut s, 0, a, most).unwrap();
        assert_eq!(s.queue[0].effects, most, "the host may too");
        let epoch = s.epoch;
        set_effects(&mut s, 1, a, most).unwrap();
        assert_eq!(s.epoch, epoch, "the same effects change nothing");
        assert_eq!(s.mode, Mode::Open, "in every mode, like SetRepeat");
    }

    #[test]
    fn effects_stay_with_an_entry_through_its_repeats_and_change_while_it_plays() {
        let mut s = room(2);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        publish(&mut s, 1, 255);
        set_repeat(&mut s, 1, a, Repeat::Times(1)).unwrap();
        set_effects(&mut s, 1, a, NIGHTCORE).unwrap();
        end_head(&mut s);
        assert_eq!((s.queue[0].id, s.queue[0].played), (a, 1));
        assert_eq!(s.queue[0].effects, NIGHTCORE, "the repeat keeps them");
        // On the head while it plays: the stage stays, and only the effects change.
        let stage = s.stage;
        set_effects(&mut s, 0, a, Effects::NONE).unwrap();
        assert_eq!((s.stage, s.queue[0].played), (stage, 1));
        assert_eq!(s.queue[0].effects, Effects::NONE);
    }

    #[test]
    fn a_repeating_entry_counts_once_against_its_owners_share() {
        let mut s = room(2);
        for _ in 0..99 {
            enqueue(&mut s, 1, "t");
        }
        let last = enqueue(&mut s, 1, "t");
        set_repeat(&mut s, 1, last, Repeat::Times(MAX_REPEAT)).unwrap();
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueShareFull));
        assert_eq!(may_enqueue(&s, MemberIdx(0)), Ok(()));
    }

    #[test]
    fn queue_limit_and_enqueue_in_any_mode() {
        let mut s = room(1);
        for _ in 0..200 {
            enqueue(&mut s, 0, "t"); // Open mode: entries wait for Queue mode
        }
        let epoch = s.epoch;
        let over = Intent::Enqueue {
            title: "t".into(),
            duration_ms: Some(5),
        };
        assert_eq!(go(&mut s, 0, over), Err(Reject::QueueFull));
        assert_eq!(s.epoch, epoch);
        join(&mut s, peer(1), "late".into(), PeerAddr::default()).unwrap();
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueFull));
    }

    #[test]
    fn a_member_may_hold_an_equal_share_of_the_queue() {
        let mut s = room(2);
        for _ in 0..100 {
            enqueue(&mut s, 1, "t");
        }
        let before = s.clone();
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueShareFull));
        assert_eq!(s, before);
        enqueue(&mut s, 0, "t");
        // A third member shrinks every share to 66, and the entries already queued stay.
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        let held = s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count();
        assert_eq!(held, 100);
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueShareFull));
        enqueue(&mut s, 2, "t");
    }

    #[test]
    fn enqueue_lets_owners_take_turns_after_the_head() {
        let mut s = room(3);
        let a1 = enqueue(&mut s, 0, "a1");
        let a2 = enqueue(&mut s, 0, "a2");
        let a3 = enqueue(&mut s, 0, "a3");
        let b1 = enqueue(&mut s, 1, "b1");
        assert_eq!(ids(&s), [a1, a2, b1, a3], "the head is not a turn");
        let b2 = enqueue(&mut s, 1, "b2");
        let c1 = enqueue(&mut s, 2, "c1");
        assert_eq!(ids(&s), [a1, a2, b1, c1, a3, b2]);
        let a4 = enqueue(&mut s, 0, "a4");
        assert_eq!(ids(&s), [a1, a2, b1, c1, a3, b2, a4]);
    }

    #[test]
    fn a_new_entry_never_jumps_ahead_of_its_owners_earlier_ones() {
        let mut s = room(3);
        let h = enqueue(&mut s, 2, "h");
        let y: Vec<u32> = (0..5).map(|_| enqueue(&mut s, 0, "y")).collect();
        let x: Vec<u32> = (0..3).map(|_| enqueue(&mut s, 1, "x")).collect();
        assert_eq!(ids(&s), [h, y[0], x[0], y[1], x[1], y[2], x[2], y[3], y[4]]);
        go(&mut s, 1, Intent::RemoveQueued(x[0])).unwrap();
        go(&mut s, 1, Intent::RemoveQueued(x[1])).unwrap();
        // y[2] is in a later round yet ahead of x[2], and x's new entry still follows x[2].
        let x3 = enqueue(&mut s, 1, "x");
        assert_eq!(ids(&s), [h, y[0], y[1], y[2], x[2], x3, y[3], y[4]]);
    }

    #[test]
    fn only_the_owner_or_the_host_removes_a_queue_entry() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        let before = s.clone();
        assert_eq!(
            go(&mut s, 2, Intent::RemoveQueued(a)),
            Err(Reject::NotYours)
        );
        assert_eq!(s, before);
        go(&mut s, 1, Intent::RemoveQueued(a)).unwrap();
        go(&mut s, 0, Intent::RemoveQueued(b)).unwrap();
        assert!(s.queue.is_empty());
    }

    #[test]
    fn skip_only_where_a_queue_plays() {
        let mut s = room(2);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        // In Elected a queue plays once it wins, so a skip of a queue off stage changes nothing.
        mode(&mut s, ModeKind::Elected);
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(s, before);

        // In round robin a queue plays on its owner's turn, and a skip ends the song on stage.
        mode(&mut s, rr());
        assert_eq!(s.stage, Some(key(1, SourceId::QUEUE.0)));
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(ids(&s), [b]);
    }

    #[test]
    fn a_skip_of_an_entry_that_is_no_longer_the_head_changes_nothing() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        let c = enqueue(&mut s, 1, "c");
        go(&mut s, 2, Intent::Skip(a)).unwrap();
        // A second press on `a`, from anyone, and a Skip naming an entry behind the head.
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        go(&mut s, 2, Intent::Skip(a)).unwrap();
        go(&mut s, 1, Intent::Skip(c)).unwrap();
        assert_eq!(s, before);
        assert_eq!(ids(&s), [b, c]);
        go(&mut s, 0, Intent::Skip(b)).unwrap();
        go(&mut s, 0, Intent::Skip(c)).unwrap();
        let before = s.clone();
        go(&mut s, 1, Intent::Skip(c)).unwrap();
        assert_eq!(s, before, "an empty queue has no head to skip");
    }

    #[test]
    fn only_the_host_changes_the_mode() {
        let mut s = room(2);
        let before = s.clone();
        for kind in [ModeKind::Queue, ModeKind::Elected, rr(), ModeKind::Open] {
            assert_eq!(
                go(&mut s, 1, Intent::SetMode(kind)),
                Err(Reject::NotHost),
                "{kind:?}"
            );
        }
        assert_eq!(s, before);
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue)).unwrap();
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn leaving_queue_mode_keeps_a_queue_that_plays_in_round_robin() {
        let mut s = room(1);
        publish(&mut s, 0, 255);
        enqueue(&mut s, 0, "t");
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.stage, Some(key(0, 255)));
        mode(&mut s, rr());
        assert_eq!(
            s.stage,
            Some(key(0, 255)),
            "a queue plays on its owner's turn"
        );
        assert_eq!(s.fallback, None);
        go(&mut s, 0, Intent::Skip(0)).unwrap();
        assert_eq!(
            s.stage, None,
            "an empty queue passes the turn: nobody is left"
        );
    }

    #[test]
    fn rejections_change_nothing() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        let before = s.clone();
        assert!(go(&mut s, 0, Intent::TakeStage(key(0, 0))).is_err());
        assert!(go(&mut s, 0, Intent::Vote(Some(key(0, 0)))).is_err());
        assert!(
            go(
                &mut s,
                0,
                Intent::SetMode(ModeKind::RoundRobin { turn_ms: 1 })
            )
            .is_err()
        );
        assert_eq!(s, before);
    }

    fn addr(relay: &str) -> PeerAddr {
        PeerAddr {
            relay: Some(relay.into()),
            direct: vec![],
        }
    }

    #[test]
    fn join_order_survives_a_reconnect_and_a_freed_index_is_young() {
        let mut s = room(3);
        assert_eq!(
            s.members.values().map(|m| m.joined).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        leave(&mut s, MemberIdx(1));
        // The newcomer takes index 1 but is the youngest member.
        join(&mut s, peer(9), "late".into(), PeerAddr::default()).unwrap();
        assert_eq!(s.members[&MemberIdx(1)].joined, 3);
        // A member that reconnects keeps its place and updates its address.
        join(&mut s, peer(2), "m2".into(), addr("https://relay.example")).unwrap();
        assert_eq!(s.members[&MemberIdx(2)].joined, 2);
        assert_eq!(s.members[&MemberIdx(2)].addr, addr("https://relay.example"));
    }

    #[test]
    fn the_line_is_the_heir_then_join_order_without_the_host() {
        let mut s = room(4);
        leave(&mut s, MemberIdx(1));
        join(&mut s, peer(9), "late".into(), PeerAddr::default()).unwrap();
        assert_eq!(succession(&s), [MemberIdx(2), MemberIdx(3), MemberIdx(1)]);
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(3)))).unwrap();
        assert_eq!(succession(&s), [MemberIdx(3), MemberIdx(2), MemberIdx(1)]);
        s.members.get_mut(&MemberIdx(3)).unwrap().away_until = Some(5);
        assert_eq!(
            succession(&s),
            [MemberIdx(3), MemberIdx(2), MemberIdx(1)],
            "away marks do not move the line"
        );
        assert!(succession(&room(1)).is_empty());
    }

    #[test]
    fn a_leaving_host_hands_to_the_first_connected_member_of_the_line() {
        let mut s = room(4);
        assert_eq!(move_target(&s), Some(MemberIdx(1)));
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(3)))).unwrap();
        assert_eq!(move_target(&s), Some(MemberIdx(3)));
        for i in [3, 1] {
            s.members.get_mut(&MemberIdx(i)).unwrap().away_until = Some(5);
        }
        assert_eq!(move_target(&s), Some(MemberIdx(2)));
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(5);
        assert_eq!(move_target(&s), None, "nobody connected, so the room ends");
        assert_eq!(move_target(&room(1)), None);
    }

    #[test]
    fn round_robin_never_picks_an_away_member_for_a_new_turn() {
        let mut s = room(4);
        for i in 1..4 {
            publish(&mut s, i, 0);
        }
        mode(&mut s, rr());
        assert_eq!(s.stage, Some(key(1, 0)));
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(u64::MAX);
        tick(&mut s, T);
        assert_eq!(s.stage, Some(key(3, 0)), "member 2 is away, so 3 is next");
        s.members.get_mut(&MemberIdx(1)).unwrap().away_until = Some(u64::MAX);
        tick(&mut s, 2 * T);
        assert_eq!(
            s.stage,
            Some(key(3, 0)),
            "the only connected publisher keeps it"
        );
    }

    #[test]
    fn only_the_host_picks_the_heir_and_only_a_connected_member() {
        let mut s = room(3);
        assert_eq!(
            go(&mut s, 1, Intent::SetHeir(Some(MemberIdx(2)))),
            Err(Reject::NotHost)
        );
        for bad in [0, 7] {
            assert_eq!(
                go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(bad)))),
                Err(Reject::BadHeir),
                "{bad}"
            );
        }
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(1);
        assert_eq!(
            go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))),
            Err(Reject::BadHeir)
        );
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(1)))).unwrap();
        assert_eq!(s.heir, Some(MemberIdx(1)));
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.heir, None, "an heir who left is cleared");
        go(&mut s, 0, Intent::SetHeir(None)).unwrap();
    }

    #[test]
    fn the_host_cannot_leave_except_by_handing_off() {
        let mut s = room(2);
        let before = s.clone();
        leave(&mut s, MemberIdx(0));
        assert_eq!(s, before);
    }

    #[test]
    fn a_hand_off_moves_the_host_raises_the_term_and_drops_the_old_host() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        publish(&mut s, 2, 1);
        go(&mut s, 2, Intent::TakeStage(key(0, 0))).unwrap();
        go(&mut s, 1, Intent::Vote(Some(key(0, 0)))).unwrap();
        enqueue(&mut s, 0, "host's");
        enqueue(&mut s, 2, "guest's");
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))).unwrap();
        let epoch = s.epoch;
        move_host(&mut s, MemberIdx(2)).unwrap();
        assert_eq!((s.host, s.term, s.epoch), (MemberIdx(2), 1, epoch + 1));
        assert_eq!(s.heir, None, "the heir is the host now");
        assert!(!s.members.contains_key(&MemberIdx(0)));
        assert_eq!(s.stage, Some(key(2, 1)), "the stage left the old host");
        assert!(s.members.values().all(|m| m.vote.is_none()));
        let titles: Vec<&str> = s.queue.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["guest's"], "the old host's files go with it");
        // The new host holds the host's powers, and its index did not change.
        go(&mut s, 2, Intent::SetMode(ModeKind::Elected)).unwrap();
        let theirs = s.queue[0].id;
        go(&mut s, 2, Intent::RemoveQueued(theirs)).unwrap();
        assert_eq!(
            go(&mut s, 1, Intent::SetMode(ModeKind::Open)),
            Err(Reject::NotHost)
        );
    }

    #[test]
    fn a_hand_off_needs_another_connected_member() {
        let mut s = room(3);
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(1);
        let before = s.clone();
        for to in [0, 2, 9] {
            assert_eq!(
                move_host(&mut s, MemberIdx(to)),
                Err(Reject::BadHeir),
                "{to}"
            );
        }
        assert_eq!(s, before);
    }

    #[test]
    fn the_promoted_host_waits_for_everyone_and_restarts_the_turn() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        mode(&mut s, rr());
        move_host(&mut s, MemberIdx(1)).unwrap();
        let stage = s.stage;
        // The new host's clock started recently; the old host's was at 0 when it set the mode.
        promote(&mut s, MemberIdx(1), 500, 30_500).unwrap();
        assert_eq!(
            (s.host, s.term),
            (MemberIdx(1), 1),
            "a hand-off already raised it"
        );
        assert_eq!(s.members[&MemberIdx(1)].away_until, None);
        assert_eq!(s.members[&MemberIdx(2)].away_until, Some(30_500));
        assert!(
            s.is_published(key(2, 0)),
            "an away member keeps its sources"
        );
        assert_eq!(s.stage, stage);
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 500 + T
            }
        );
        // A member that reconnects is back. One that never does is dropped.
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        assert_eq!(s.members[&MemberIdx(2)].away_until, None);
        assert!(!tick(&mut s, 31_000) || s.members.contains_key(&MemberIdx(2)));
    }

    #[test]
    fn promoting_from_a_state_that_names_another_host_takes_over() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        assert_eq!(promote(&mut s, MemberIdx(7), 0, 1), Err(Reject::NotInRoom));
        promote(&mut s, MemberIdx(1), 0, 1_000).unwrap();
        assert_eq!((s.host, s.term), (MemberIdx(1), 1));
        assert!(
            !s.members.contains_key(&MemberIdx(0)),
            "the vanished host is gone"
        );
        assert_eq!(s.stage, None);
    }

    #[test]
    fn a_host_change_remembers_the_old_host_until_it_joins_again() {
        let mut s = room(3);
        move_host(&mut s, MemberIdx(1)).unwrap();
        promote(&mut s, MemberIdx(2), 0, 1_000).unwrap();
        assert_eq!(s.former, vec![peer(0), peer(1)]);
        join(&mut s, peer(0), "m0".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            s.former,
            vec![peer(1)],
            "a former host that joins is a member"
        );
        let n = MAX_FORMER as u8;
        let mut s = room(n + 2);
        for to in 1..=n + 1 {
            promote(&mut s, MemberIdx(to), 0, 1_000).unwrap();
        }
        let kept: Vec<PeerId> = (1..=n).map(peer).collect();
        assert_eq!(s.former, kept, "the oldest goes first");
        assert_eq!(crate::wire::validate_state(&s), Ok(()));
    }

    #[test]
    fn a_host_can_stop_vouching_for_former_hosts() {
        let mut s = room(4);
        move_host(&mut s, MemberIdx(1)).unwrap();
        move_host(&mut s, MemberIdx(2)).unwrap();
        assert_eq!(s.former, vec![peer(0), peer(1)]);
        let epoch = s.epoch;
        forget_former(&mut s, |p| *p == peer(0));
        assert_eq!(s.former, vec![peer(1)], "one key, as on a kick");
        assert_eq!(s.epoch, epoch + 1, "a snapshot carries it to the next host");
        forget_former(&mut s, |p| *p == peer(0));
        assert_eq!(s.epoch, epoch + 1, "nothing changed");
        forget_former(&mut s, |_| true);
        assert!(
            s.former.is_empty(),
            "every key, as on turning off all invites"
        );
    }

    #[test]
    fn a_received_state_at_any_epoch_never_overflows() {
        // A guest runs `promote` on a state its host sent. The wire caps the epoch, and the
        // reducer saturates past that, so a hostile epoch can never panic a guest.
        for epoch in [crate::wire::MAX_COUNT, u64::MAX] {
            let mut s = room(3);
            s.epoch = epoch;
            move_host(&mut s, MemberIdx(1)).unwrap();
            promote(&mut s, MemberIdx(1), 0, 1_000).unwrap();
            assert!(s.epoch >= epoch);
        }
    }

    #[test]
    fn a_dropped_guest_is_away_and_keeps_everything_until_it_returns() {
        let mut s = room(3);
        publish(&mut s, 2, 0);
        enqueue(&mut s, 2, "t");
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))).unwrap();
        let epoch = s.epoch;
        away(&mut s, MemberIdx(2), 5_000);
        assert_eq!(s.epoch, epoch + 1);
        let m = &s.members[&MemberIdx(2)];
        assert_eq!(m.away_until, Some(5_000));
        assert!(s.is_published(key(2, 0)));
        assert_eq!(s.queue.len(), 1);
        assert_eq!(s.heir, Some(MemberIdx(2)), "the line stays the same");
        assert_eq!(move_target(&s), Some(MemberIdx(1)), "a hand-off skips it");
        away(&mut s, MemberIdx(0), 5_000);
        assert_eq!(
            s.members[&MemberIdx(0)].away_until,
            None,
            "the host is never away"
        );
        assert_eq!(expired(&s, 4_999), vec![]);
        assert_eq!(expired(&s, 5_000), vec![MemberIdx(2)]);
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        assert_eq!(expired(&s, 5_000), vec![]);
    }

    #[test]
    fn away_members_drop_when_their_time_runs_out() {
        let mut s = room(3);
        enqueue(&mut s, 2, "t");
        promote(&mut s, MemberIdx(1), 0, 1_000).unwrap();
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        // Member 2 came back; nothing expires at the deadline.
        let epoch = s.epoch;
        assert!(!tick(&mut s, 1_000));
        assert_eq!(s.epoch, epoch);
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(2_000);
        assert!(!tick(&mut s, 1_999));
        assert!(tick(&mut s, 2_000));
        assert_eq!(s.epoch, epoch + 1, "one tick is one step");
        assert!(!s.members.contains_key(&MemberIdx(2)));
        assert!(s.queue.is_empty());
    }

    #[test]
    fn an_away_member_keeps_its_name() {
        let mut s = room(2);
        s.members.get_mut(&MemberIdx(1)).unwrap().away_until = Some(1);
        assert_eq!(
            join(&mut s, peer(5), "m1".into(), PeerAddr::default()),
            Err(Reject::NameTaken)
        );
    }

    /// Six members in Elected: 0 and 1 share live, 2 and 3 have a song queued each.
    fn elected_with_queues() -> RoomState {
        let mut s = room(6);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        enqueue(&mut s, 2, "a");
        enqueue(&mut s, 3, "b");
        mode(&mut s, ModeKind::Elected);
        s
    }
    fn votes(s: &mut RoomState, ballot: &[(u8, StreamKey)]) {
        for &(voter, target) in ballot {
            go(s, voter, Intent::Vote(Some(target))).unwrap();
        }
    }
    fn vote_of(s: &RoomState, m: u8) -> Option<StreamKey> {
        s.members[&MemberIdx(m)].vote
    }

    #[test]
    fn in_elected_a_queue_with_songs_wins_the_vote() {
        let mut s = elected_with_queues();
        votes(
            &mut s,
            &[(4, key(0, 0)), (0, queue_of(2)), (1, queue_of(2))],
        );
        assert_eq!(
            s.stage,
            Some(queue_of(2)),
            "it holds the stage before it starts"
        );
        let track = s.current_track().map(|e| e.owner);
        assert_eq!(
            track,
            Some(MemberIdx(2)),
            "its owner's app plays its first song"
        );
        publish(&mut s, 2, SourceId::QUEUE.0);
        assert_eq!(s.stage, Some(queue_of(2)));

        let empty = queue_of(4);
        let before = s.clone();
        let vote = go(&mut s, 0, Intent::Vote(Some(empty)));
        assert_eq!(
            vote,
            Err(Reject::UnknownStream(empty)),
            "an empty queue takes no vote"
        );
        assert_eq!(s, before);
    }

    #[test]
    fn a_winning_queue_that_runs_out_passes_the_stage_down_the_tally() {
        let mut s = elected_with_queues();
        let third = key(1, 0);
        votes(
            &mut s,
            &[(0, queue_of(2)), (1, queue_of(2)), (4, queue_of(2))],
        );
        votes(&mut s, &[(2, queue_of(3)), (5, queue_of(3)), (3, third)]);
        assert_eq!(s.stage, Some(queue_of(2)));

        publish(&mut s, 2, SourceId::QUEUE.0);
        let e = s.current_track().unwrap().clone();
        go(&mut s, 2, ended(e.id, e.played)).unwrap();
        assert_eq!(
            s.stage,
            Some(queue_of(3)),
            "the second most voted plays next"
        );

        let e = s.current_track().unwrap().clone();
        go(&mut s, 3, Intent::RemoveQueued(e.id)).unwrap();
        assert_eq!(s.stage, Some(third), "and then the third");
        assert_eq!(
            vote_of(&s, 0),
            Some(queue_of(2)),
            "the votes for both queues stay"
        );
        assert_eq!(vote_of(&s, 2), Some(queue_of(3)));
    }

    #[test]
    fn a_vote_for_an_empty_queue_counts_for_nothing_and_stays() {
        let mut s = elected_with_queues();
        votes(
            &mut s,
            &[(0, queue_of(2)), (1, queue_of(2)), (4, key(0, 0))],
        );
        let a = s.current_track().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(a)).unwrap();
        assert_eq!(
            s.stage,
            Some(key(0, 0)),
            "one vote beats two that count for nothing"
        );
        assert_eq!(vote_of(&s, 0), Some(queue_of(2)));
        assert_eq!(vote_of(&s, 1), Some(queue_of(2)));
        assert!(!s.can_win(queue_of(2)));
    }

    #[test]
    fn a_kept_vote_counts_again_once_its_owner_queues_a_song() {
        let mut s = elected_with_queues();
        votes(
            &mut s,
            &[(0, queue_of(2)), (1, queue_of(2)), (4, key(0, 0))],
        );
        let a = s.current_track().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(a)).unwrap();
        assert_eq!(s.stage, Some(key(0, 0)));

        enqueue(&mut s, 2, "c");
        assert_eq!(s.stage, Some(queue_of(2)), "its two votes win again");
        assert_eq!(s.current_track().map(|e| e.title.as_str()), Some("c"));
    }

    #[test]
    fn a_vote_for_a_queue_goes_when_its_owner_leaves_or_counts_for_nothing_while_away() {
        let mut s = elected_with_queues();
        votes(
            &mut s,
            &[(0, queue_of(2)), (1, queue_of(2)), (4, key(0, 0))],
        );
        away(&mut s, MemberIdx(2), 5_000);
        go(&mut s, 5, Intent::Vote(Some(key(1, 0)))).unwrap();
        assert_ne!(s.stage, Some(queue_of(2)), "an away owner cannot start it");
        assert_eq!(vote_of(&s, 0), Some(queue_of(2)), "the vote waits for them");

        leave(&mut s, MemberIdx(2));
        assert_eq!(
            vote_of(&s, 0),
            None,
            "a vote for a queue whose owner left goes"
        );
    }

    #[test]
    fn in_elected_a_queue_that_does_not_start_loses_its_votes() {
        let mut s = elected_with_queues();
        votes(&mut s, &[(4, key(0, 0))]);
        let before = s.stage;
        votes(&mut s, &[(0, queue_of(2)), (1, queue_of(2))]);
        let wait = StartWait::after_move(&s, Some(MemberIdx(1)), before, 0).unwrap();
        assert_eq!(wait.key, queue_of(2));
        assert_eq!(check_start(&mut s, wait, wait.due_ms - 1), Start::Waits);

        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(s.stage, Some(key(0, 0)), "the next most voted plays");
        assert_eq!((vote_of(&s, 0), vote_of(&s, 1)), (None, None));
    }

    #[derive(Debug, Clone)]
    enum Op {
        Join(u8, String),
        Leave(u8),
        Apply(u8, Intent),
        Tick,
        MoveHost(u8),
        Promote(u8),
        Away(u8),
        /// The first member puts the second's queue on stage.
        TakeQueue(u8, u8),
        /// The first member votes for the second's queue.
        VoteQueue(u8, u8),
        /// The host checks the wait for a queue a member put on stage, as its actor does each
        /// tick.
        CheckStart,
        /// The owner of the current track ends its play.
        EndCurrent,
        /// The host's engine says the song on stage is over, or its player stayed paused.
        SongOver(Over),
        Stalled,
    }

    fn arb_key() -> impl Strategy<Value = StreamKey> {
        (0u8..4, prop_oneof![0u8..3, Just(255u8)]).prop_map(|(m, s)| key(m, s))
    }

    fn arb_repeat() -> impl Strategy<Value = Repeat> {
        prop_oneof![
            Just(Repeat::Off),
            Just(Repeat::Loop),
            (0u8..=MAX_REPEAT + 1).prop_map(Repeat::Times),
        ]
    }

    /// Mostly valid, sometimes just past a limit.
    fn arb_effects() -> impl Strategy<Value = Effects> {
        (
            prop_oneof![Just(100u16), 45u16..=205],
            prop_oneof![Just(None), (-14i8..=14).prop_map(Some), Just(Some(i8::MIN))],
            0u8..=MAX_BASS_DB + 1,
            prop_oneof![Just(0u8), 0u8..=MAX_REVERB + 1],
        )
            .prop_map(|(speed, pitch, bass_db, reverb)| Effects {
                speed,
                pitch,
                bass_db,
                reverb,
            })
    }

    /// A rule for members 0 to 4, mostly within the limits and sometimes just past them.
    fn arb_rule() -> impl Strategy<Value = TurnRule> {
        let block = (
            0u8..5,
            prop_oneof![8 => 1u8..=9, 1 => Just(0u8), 1 => Just(10u8)],
        )
            .prop_map(|(m, slots)| Block {
                member: MemberIdx(m),
                slots,
            });
        let preset = prop_oneof![
            Just(None),
            Just(Some(Preset::InTurn)),
            Just(Some(Preset::Snake))
        ];
        let slot = prop_oneof![
            Just(Slot::Song),
            (9_000u64..70_000, any::<bool>()).prop_map(|(ms, cut)| Slot::Time { ms, cut }),
        ];
        (
            proptest::collection::vec(block, 0..6),
            preset,
            1u8..=9,
            any::<bool>(),
            slot,
            prop_oneof![9 => 300_000u32..=1_800_000, 1 => Just(1u32)],
        )
            .prop_map(
                |(blocks, follows, each, shuffle, slot, long_song_ms)| TurnRule {
                    sequence: Sequence {
                        blocks,
                        follows,
                        each,
                        shuffle,
                    },
                    slot,
                    long_song_ms,
                },
            )
    }

    fn arb_intent() -> impl Strategy<Value = Intent> {
        let src = prop_oneof![0u8..3, Just(255u8)].prop_map(SourceId);
        let title = "[a-z]{0,3}";
        prop_oneof![
            (src.clone(), "[a-z]{0,3}").prop_map(|(i, l)| Intent::Publish(i, info(&l))),
            src.prop_map(Intent::Unpublish),
            prop_oneof![
                Just(ModeKind::Open),
                Just(ModeKind::Elected),
                Just(ModeKind::Queue),
                (9_000u64..20_000).prop_map(|turn_ms| ModeKind::RoundRobin { turn_ms }),
            ]
            .prop_map(Intent::SetMode),
            arb_key().prop_map(Intent::TakeStage),
            proptest::option::of(arb_key()).prop_map(Intent::Vote),
            title.prop_map(|title| Intent::Enqueue {
                title,
                duration_ms: None
            }),
            (0u32..6).prop_map(Intent::RemoveQueued),
            (0u32..6).prop_map(Intent::Skip),
            (0u32..6, 0u32..3).prop_map(|(id, play)| Intent::TrackEnded { id, play }),
            (0u32..6, arb_repeat()).prop_map(|(id, repeat)| Intent::SetRepeat { id, repeat }),
            (0u32..6, arb_effects()).prop_map(|(id, effects)| Intent::SetEffects { id, effects }),
            proptest::option::of((0u8..5).prop_map(MemberIdx)).prop_map(Intent::SetHeir),
            any::<[u8; 8]>().prop_map(|r| Intent::SetAvatar(Avatar::random(r))),
            (arb_rule(), any::<u64>()).prop_map(|(rule, seed)| Intent::SetTurns { rule, seed }),
            Just(Intent::PassTurn),
        ]
    }

    fn arb_op() -> impl Strategy<Value = (u64, Op)> {
        let op = prop_oneof![
            (0u8..20, "[a-z]{0,3}").prop_map(|(p, n)| Op::Join(p, n)),
            (0u8..5).prop_map(Op::Leave),
            (0u8..5, arb_intent()).prop_map(|(m, i)| Op::Apply(m, i)),
            Just(Op::Tick),
            (0u8..5).prop_map(Op::MoveHost),
            (0u8..5).prop_map(Op::Promote),
            (0u8..5).prop_map(Op::Away),
            (0u8..5, 0u8..5).prop_map(|(by, m)| Op::TakeQueue(by, m)),
            (0u8..5, 0u8..5).prop_map(|(by, m)| Op::VoteQueue(by, m)),
            Just(Op::CheckStart),
            Just(Op::EndCurrent),
            prop_oneof![Just(Over::Ended), Just(Over::Skipped), Just(Over::Limit)]
                .prop_map(Op::SongOver),
            Just(Op::Stalled),
        ];
        (0u64..12_000, op)
    }

    /// Ops that move round robin, after three members join and the host starts it.
    fn arb_round_robin_ops() -> impl Strategy<Value = Vec<(u64, Op)>> {
        let share = (0u8..4, prop_oneof![0u8..3, Just(255u8)]);
        let op = prop_oneof![
            4 => share.clone().prop_map(|(m, i)| Op::Apply(m, Intent::Publish(SourceId(i), info("x")))),
            2 => share.prop_map(|(m, i)| Op::Apply(m, Intent::Unpublish(SourceId(i)))),
            4 => (0u8..4).prop_map(|m| Op::Apply(m, track("t"))),
            3 => Just(Op::EndCurrent),
            2 => (0u8..4, 0u32..8).prop_map(|(m, id)| Op::Apply(m, Intent::Skip(id))),
            2 => (0u8..4, 0u32..8).prop_map(|(m, id)| Op::Apply(m, Intent::RemoveQueued(id))),
            2 => (0u8..4, 0u32..8, arb_repeat()).prop_map(|(m, id, repeat)| Op::Apply(m, Intent::SetRepeat { id, repeat })),
            2 => (0u8..4).prop_map(|m| Op::Apply(m, Intent::PassTurn)),
            3 => prop_oneof![Just(Over::Ended), Just(Over::Skipped), Just(Over::Limit)].prop_map(Op::SongOver),
            1 => Just(Op::Stalled),
            3 => Just(Op::Tick),
            1 => Just(Op::CheckStart),
            2 => (0u8..4).prop_map(Op::Away),
            1 => (0u8..4).prop_map(Op::Leave),
            2 => (0u8..8, "[a-z]{1,2}").prop_map(|(p, n)| Op::Join(p, n)),
            3 => (arb_rule(), any::<u64>()).prop_map(|(rule, seed)| Op::Apply(0, Intent::SetTurns { rule, seed })),
            1 => (9_000u64..20_000).prop_map(|turn_ms| Op::Apply(0, Intent::SetMode(ModeKind::RoundRobin { turn_ms }))),
            1 => arb_intent().prop_map(|i| Op::Apply(0, i)),
            1 => (0u8..4).prop_map(Op::MoveHost),
            1 => (0u8..4).prop_map(Op::Promote),
        ];
        proptest::collection::vec((0u64..12_000, op), 1..120).prop_map(|rest| {
            let start = [
                Op::Join(0, "a".into()),
                Op::Join(1, "b".into()),
                Op::Join(2, "c".into()),
                Op::Apply(0, Intent::SetMode(ModeKind::RoundRobin { turn_ms: 10_000 })),
            ];
            start.into_iter().map(|op| (0, op)).chain(rest).collect()
        })
    }

    /// Half the runs wander over every mode, and half stay in round robin.
    fn arb_ops() -> impl Strategy<Value = Vec<(u64, Op)>> {
        prop_oneof![
            proptest::collection::vec(arb_op(), 1..120),
            arb_round_robin_ops(),
        ]
    }

    proptest! {
        #[test]
        fn invariants_hold_after_every_step(ops in arb_ops()) {
            let mut s = RoomState::default();
            let mut now = 0u64;
            let mut wait: Option<StartWait> = None;
            for (dt, op) in ops {
                now += dt;
                let before = s.clone();
                let enqueuer = match &op {
                    Op::Apply(m, Intent::Enqueue { .. }) => Some(MemberIdx(*m)),
                    _ => None,
                };
                let ender = match &op {
                    Op::Apply(_, Intent::TrackEnded { .. }) | Op::EndCurrent => before.current_track().cloned(),
                    _ => None,
                };
                let claimer = matches!(&op, Op::Apply(_, Intent::TakeStage(_) | Intent::Publish(..)) | Op::TakeQueue(..));
                let mover = match &op {
                    Op::Apply(m, _) | Op::TakeQueue(m, _) | Op::VoteQueue(m, _) => Some(MemberIdx(*m)),
                    _ => None,
                };
                let marked_away = matches!(&op, Op::Away(_));
                let owner_away = match &op {
                    Op::TakeQueue(_, m) => before.members.get(&MemberIdx(*m)).is_some_and(Member::is_away),
                    _ => false,
                };
                let mut start = None;
                let set_fx = match &op {
                    Op::Apply(_, Intent::SetEffects { id, effects }) => Some((*id, *effects)),
                    _ => None,
                };
                let ok = match op {
                    Op::Join(p, n) => join(&mut s, peer(p), n.into(), PeerAddr::default()).is_ok(),
                    Op::Leave(m) => { leave(&mut s, MemberIdx(m)); true }
                    Op::Apply(m, i) => apply(&mut s, MemberIdx(m), i, now).is_ok(),
                    Op::Tick => { tick(&mut s, now); true }
                    Op::TakeQueue(by, m) => apply(&mut s, MemberIdx(by), Intent::TakeStage(key(m, SourceId::QUEUE.0)), now).is_ok(),
                    Op::VoteQueue(by, m) => apply(&mut s, MemberIdx(by), Intent::Vote(Some(key(m, SourceId::QUEUE.0))), now).is_ok(),
                    Op::CheckStart => {
                        start = wait.map(|w| check_start(&mut s, w, now));
                        true
                    }
                    Op::SongOver(how) => match s.stage {
                        Some(k) => {
                            song_over(&mut s, k, how, now);
                            true
                        }
                        None => true,
                    },
                    Op::Stalled => match s.stage {
                        Some(k) => {
                            stalled(&mut s, k, now);
                            true
                        }
                        None => true,
                    },
                    Op::EndCurrent => match s.current_track().cloned() {
                        Some(e) => apply(&mut s, e.owner, Intent::TrackEnded { id: e.id, play: e.played }, now).is_ok(),
                        None => true,
                    },
                    Op::MoveHost(m) => move_host(&mut s, MemberIdx(m)).is_ok(),
                    Op::Promote(m) => promote(&mut s, MemberIdx(m), now, now + 5_000).is_ok(),
                    // The host's actor marks a dropped guest; the reducer has no call for it yet.
                    Op::Away(m) => {
                        let host = s.host;
                        if let Some(member) = s.members.get_mut(&MemberIdx(m)).filter(|_| MemberIdx(m) != host) {
                            member.away_until = Some(now + 5_000);
                            s.epoch += 1;
                        }
                        true
                    }
                };
                let mut same = s.clone();
                same.epoch = before.epoch;
                let changed = same != before;
                prop_assert_eq!(s.epoch, before.epoch + u64::from(changed));
                if !ok {
                    prop_assert!(!changed, "a rejection must not change state");
                }
                prop_assert!(!(ok && owner_away), "a queue whose owner is away took the stage");
                // The host's wait: each move of the stage to a queue its owner has not started
                // starts one, and the stage leaves the queue once it runs out.
                match (start, wait) {
                    (Some(Start::Waits), Some(w)) => {
                        prop_assert!(now < w.due_ms && s.stage == Some(w.key));
                    }
                    (Some(Start::Late), Some(w)) => {
                        prop_assert!(now >= w.due_ms);
                        // In round robin the turn passes, and the same member can come up again.
                        prop_assert!(s.turns.is_some() || s.stage != Some(w.key), "the stage left the queue");
                        let back = w.before.filter(|b| s.is_published(*b));
                        if s.mode == Mode::Open {
                            if let Some(b) = back {
                                prop_assert_eq!(s.stage, Some(b), "and went back to the share it had");
                            } else {
                                prop_assert!(s.stage.is_none() && s.claimable, "else the stage is free");
                            }
                        }
                        if s.mode == Mode::Elected {
                            prop_assert!(s.members.values().all(|m| m.vote != Some(w.key)), "its votes went");
                        }
                        wait = None;
                    }
                    (Some(Start::Over), _) => wait = None,
                    _ => {}
                }
                // As the host's actor does: every move of the stage starts a new wait, or ends it.
                if s.stage != before.stage {
                    wait = StartWait::after_move(&s, mover.filter(|_| ok), before.stage, now);
                }
                // The stage is a published stream, or in Open or Elected mode a member's queue with
                // a track.
                let turn = |k: StreamKey| matches!(s.mode, Mode::Open | Mode::Elected | Mode::RoundRobin { .. }) && k.source == SourceId::QUEUE && s.has_queued(k.member);
                prop_assert!(s.stage.is_none_or(|k| s.is_published(k) || turn(k)));
                // A free stage to claim is Open's and empty. Only a member fills it, by taking the
                // stage or starting a share, and a queue that ran out leaves it free.
                prop_assert!(!s.claimable || (s.mode == Mode::Open && s.stage.is_none()));
                if s.mode == Mode::Open {
                    if s.stage.is_none() && !s.claimable {
                        prop_assert_eq!(first_live_share(&s), None, "an empty stage that is not free fills");
                    }
                    if before.claimable && s.stage.is_some() {
                        prop_assert!(claimer, "a free stage filled by itself");
                    }
                    let late = start == Some(Start::Late);
                    if before.mode == Mode::Open && before.stage.is_some_and(|k| k.source == SourceId::QUEUE) && s.stage.is_none() && !late {
                        prop_assert!(s.claimable, "a queue that ran out left a stage that fills");
                    }
                }
                if matches!(s.mode, Mode::Open | Mode::Elected | Mode::RoundRobin { .. }) {
                    prop_assert_eq!(s.current_track().is_some(), s.stage.is_some_and(|k| k.source == SourceId::QUEUE));
                }
                // Turns exist exactly in round robin, within the limits, and the mode shows the
                // turn on stage as 0.4.0 reads it: its time limit and its deadline.
                prop_assert_eq!(s.turns.is_some(), matches!(s.mode, Mode::RoundRobin { .. }));
                if let (Mode::RoundRobin { turn_ms, next_at_ms }, Some(t)) = (s.mode, &s.turns) {
                    let (limit, deadline) = match (t.turn_ms(), t.deadline_ms()) {
                        (Some(limit), Some(at)) => (limit, at),
                        _ => (idle_turn_ms(&t.rule), u64::MAX),
                    };
                    prop_assert_eq!((turn_ms, next_at_ms), (limit.clamp(MIN_TURN_MS, MAX_TURN_MS), deadline));
                    prop_assert_eq!(t.check(&member_ids(&s)), Ok(()));
                    prop_assert_eq!(s.stage.map(|k| k.member), t.on_stage(), "the stage follows the turn");
                    // The member on turn has something to play, unless they are the one who left.
                    prop_assert!(t.on_stage().is_none_or(|m| turn_share(&s, m).is_some()));
                }
                // The fallback is a published live share, held only in Queue mode, and it is the
                // stage whenever a live share holds the stage there.
                prop_assert!(s.fallback.is_none_or(|k| s.is_published(k) && k.source != SourceId::QUEUE));
                if s.mode != Mode::Queue {
                    prop_assert_eq!(s.fallback, None);
                } else {
                    if let Some(k) = s.stage.filter(|k| k.source != SourceId::QUEUE) {
                        prop_assert_eq!(s.fallback, Some(k));
                    }
                    // With an empty queue, a live share holds the stage whenever a connected
                    // member shares one: the room hears it while nobody queues.
                    let shared = s.members.values().any(|m| {
                        !m.is_away() && m.sources.keys().any(|id| *id != SourceId::QUEUE)
                    });
                    if s.queue.is_empty() && shared {
                        prop_assert!(s.stage.is_some_and(|k| k.source != SourceId::QUEUE), "empty queue, empty stage");
                    }
                }
                // A vote names a live share, or the queue of a member still in the room.
                for m in s.members.values() {
                    prop_assert!(m.vote.is_none_or(|k| s.is_published(k) || (k.source == SourceId::QUEUE && s.members.contains_key(&k.member))));
                }
                // Only the votes for a stream that can win count. Marking a member away moves no
                // stage: the next change does, or the host's wait.
                if s.mode == Mode::Elected && !marked_away {
                    let votes = |k| s.members.values().filter(|m| m.vote == Some(k)).count();
                    let counted = s.members.values().filter_map(|m| m.vote).filter(|k| s.can_win(*k));
                    if let Some(top) = counted.map(votes).max() {
                        prop_assert_eq!(s.stage.map(votes), Some(top), "stage is a plurality leader");
                        prop_assert!(s.stage.is_some_and(|k| s.can_win(k)), "and it can win");
                    }
                }
                prop_assert!(s.members.len() <= MAX_MEMBERS);
                // A guest takes every state the reducer makes. A 0.4.0 guest takes the view its
                // `/20` link gets: 0.4.0 refuses a vote for an unpublished stream, and a stage
                // on one unless it is an Open queue with a track.
                if !s.members.is_empty() {
                    prop_assert_eq!(crate::wire::validate_state(&s), Ok(()));
                    let old = crate::wire::state_for(&s, crate::wire::Version::V20);
                    prop_assert!(old.members.values().all(|m| m.vote.is_none_or(|k| old.is_published(k))));
                    let open_turn = |k: StreamKey| old.mode == Mode::Open && k.source == SourceId::QUEUE && old.has_queued(k.member);
                    prop_assert!(old.stage.is_none_or(|k| old.is_published(k) || open_turn(k)));
                    prop_assert_eq!(crate::wire::validate_state(&old), Ok(()));
                }
                // Effects stay in range, start off, and change only through SetEffects, so a
                // repeat keeps them.
                for e in &s.queue {
                    prop_assert!(e.effects.is_valid());
                    match before.queue.iter().find(|o| o.id == e.id) {
                        Some(o) if o.effects != e.effects => {
                            prop_assert_eq!(set_fx, Some((e.id, e.effects)));
                        }
                        Some(_) => {}
                        None => prop_assert_eq!(e.effects, Effects::NONE),
                    }
                }
                // The host is a member and is never away; terms rise only with a new host.
                prop_assert!(s.members.is_empty() || s.members.get(&s.host).is_some_and(|m| !m.is_away()));
                prop_assert_eq!(s.term, before.term + u64::from(s.host != before.host));
                prop_assert!(s.heir.is_none_or(|h| h != s.host && s.members.contains_key(&h)));
                let line = succession(&s);
                let mut expect: Vec<MemberIdx> = s.members.keys().copied().filter(|&i| i != s.host).collect();
                let mut sorted = line.clone();
                sorted.sort();
                expect.sort();
                prop_assert_eq!(&sorted, &expect, "the line holds every guest once");
                let target = move_target(&s);
                prop_assert_eq!(target, line.iter().copied().find(|i| !s.members[i].is_away()));
                let rest = if s.heir.is_some_and(|h| line.first() == Some(&h)) { &line[1..] } else { &line[..] };
                prop_assert!(rest.windows(2).all(|w| s.members[&w[0]].joined < s.members[&w[1]].joined), "join order");
                let mut joins: Vec<u64> = s.members.values().map(|m| m.joined).collect();
                joins.sort();
                joins.dedup();
                prop_assert_eq!(joins.len(), s.members.len(), "join order is unique");
                if let (true, Some(who)) = (ok, enqueuer) {
                    let at = s.queue.iter().position(|e| e.id == before.next_queue_id).unwrap();
                    let mut rest = s.queue.clone();
                    rest.remove(at);
                    prop_assert_eq!(&rest, &before.queue, "enqueue only inserts");
                    prop_assert!(at > 0 || before.queue.is_empty(), "the head never moves");
                    prop_assert!(s.queue[at + 1..].iter().all(|e| e.owner != who), "own order kept");
                }
                for e in &s.queue {
                    prop_assert!(e.repeat.is_valid());
                }
                // A repeat goes back in where an Enqueue of its owner would leave every slot's
                // owner, plays first of its owner's entries, and leaves everyone's order alone.
                if let Some(head) = ender.filter(|h| s.queue.iter().any(|e| e.id == h.id && e.played != h.played)) {
                    let rest: Vec<QueueEntry> = before.queue.iter().filter(|e| e.id != head.id).cloned().collect();
                    let mut expect = rest.clone();
                    expect.insert(fair_slot(&expect, head.owner), head.clone());
                    let owners = |q: &[QueueEntry]| q.iter().map(|e| e.owner).collect::<Vec<_>>();
                    prop_assert_eq!(owners(&s.queue), owners(&expect), "slots keep their owners");
                    let mine = |q: &[QueueEntry]| q.iter().filter(|e| e.owner == head.owner).map(|e| e.id).collect::<Vec<_>>();
                    let mut order = vec![head.id];
                    order.extend(mine(&rest));
                    prop_assert_eq!(mine(&s.queue), order, "the repeat plays first of its owner's");
                    let others = |q: &[QueueEntry]| q.iter().filter(|e| e.owner != head.owner).map(|e| e.id).collect::<Vec<_>>();
                    prop_assert_eq!(others(&s.queue), others(&rest));
                    let again = s.queue.iter().find(|e| e.id == head.id).unwrap();
                    prop_assert_eq!(again.played, head.played.wrapping_add(1));
                    prop_assert_eq!(Some(again.repeat), head.repeat.after_play());
                }
            }
        }
    }

    /// Round robin that follows the songs: the room's side of `turns.rs`.
    mod turns_in_the_room {
        use super::*;
        use crate::turns::{Block, DEFAULT_LONG_SONG_MS, Mark, Phase, Preset, Sequence};

        /// A Custom row of `(member, slots)` blocks, one song per slot.
        fn row(blocks: &[(u8, u8)]) -> TurnRule {
            TurnRule {
                sequence: Sequence {
                    blocks: blocks
                        .iter()
                        .map(|&(m, slots)| Block {
                            member: MemberIdx(m),
                            slots,
                        })
                        .collect(),
                    follows: None,
                    each: 1,
                    shuffle: false,
                },
                slot: Slot::Song,
                long_song_ms: DEFAULT_LONG_SONG_MS,
            }
        }
        fn play(s: &mut RoomState, rule: TurnRule) {
            go(s, 0, Intent::SetTurns { rule, seed: 7 }).unwrap();
        }
        fn turns(s: &RoomState) -> &Turns {
            s.turns.as_ref().expect("round robin has turns")
        }
        /// The marks of this round's blocks, in play order.
        fn marks(s: &RoomState) -> Vec<Vec<Mark>> {
            turns(s).now.iter().map(|p| p.marks.clone()).collect()
        }
        fn queue_of(m: u8) -> StreamKey {
            key(m, SourceId::QUEUE.0)
        }
        /// Member `who` joins again on a connection that speaks `audiomosh/20`.
        fn legacy(s: &mut RoomState, who: u8) {
            let name = format!("m{who}");
            join_as(s, peer(who), name.into(), PeerAddr::default(), true).unwrap();
        }
        /// The owner of the song on stage plays it to its end.
        fn end_song(s: &mut RoomState) {
            let e = s.current_track().cloned().expect("a song is on stage");
            go(s, e.owner.0, ended(e.id, e.played)).unwrap();
        }
        fn title_on_stage(s: &RoomState) -> Option<String> {
            s.current_track().map(|e| e.title.clone())
        }

        #[test]
        fn a_round_robin_of_queues_follows_the_songs() {
            use Mark::Ended;
            let mut s = room(2);
            for t in ["a1", "a2", "a3"] {
                enqueue(&mut s, 0, t);
            }
            for t in ["b1", "b2"] {
                enqueue(&mut s, 1, t);
            }
            // A plays 2 songs, then B plays 1.
            play(&mut s, row(&[(0, 2), (1, 1)]));
            assert!(matches!(s.mode, Mode::RoundRobin { .. }));
            assert_eq!(s.stage, Some(queue_of(0)));
            assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));

            end_song(&mut s);
            assert_eq!(marks(&s), [vec![Ended], vec![]]);
            assert_eq!(s.stage, Some(queue_of(0)), "A has a slot left");
            assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));

            end_song(&mut s);
            assert_eq!(marks(&s), [vec![Ended, Ended], vec![]]);
            assert_eq!(s.stage, Some(queue_of(1)), "A's block is over");
            assert_eq!(title_on_stage(&s).as_deref(), Some("b1"));

            // B's one song ends the round, and the next round starts with A's next song.
            end_song(&mut s);
            let t = turns(&s);
            assert_eq!(t.round, 2);
            assert_eq!(
                t.past[0]
                    .iter()
                    .map(|p| p.marks.clone())
                    .collect::<Vec<_>>(),
                [vec![Ended, Ended], vec![Ended]]
            );
            assert_eq!(s.stage, Some(queue_of(0)));
            assert_eq!(title_on_stage(&s).as_deref(), Some("a3"));
            assert_eq!(
                (
                    s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count(),
                    s.queue.len()
                ),
                (1, 2),
                "only the songs that have not played are left"
            );
        }

        #[test]
        fn a_repeating_song_counts_each_play() {
            use Mark::Ended;
            let mut s = room(2);
            let a = enqueue(&mut s, 0, "a");
            enqueue(&mut s, 1, "b");
            set_repeat(&mut s, 0, a, Repeat::Times(1)).unwrap();
            play(&mut s, row(&[(0, 2), (1, 1)]));
            assert_eq!(title_on_stage(&s).as_deref(), Some("a"));
            end_song(&mut s);
            assert_eq!(marks(&s)[0], [Ended]);
            assert_eq!(
                s.stage,
                Some(queue_of(0)),
                "the repeat plays in the same turn"
            );
            assert_eq!(s.current_track().map(|e| (e.id, e.played)), Some((a, 1)));
            end_song(&mut s);
            assert_eq!(marks(&s)[0], [Ended, Ended]);
            assert_eq!(s.stage, Some(queue_of(1)));

            // A loop fills every slot of the block, and the next round starts it over.
            let mut s = room(2);
            let a = enqueue(&mut s, 0, "a");
            set_repeat(&mut s, 0, a, Repeat::Loop).unwrap();
            play(&mut s, row(&[(0, 2)]));
            end_song(&mut s);
            end_song(&mut s);
            assert_eq!(turns(&s).round, 2);
            assert_eq!(s.stage, Some(queue_of(0)));
            assert!(marks(&s)[0].is_empty());
        }

        #[test]
        fn skip_ends_the_song_on_stage_and_remove_does_too() {
            use Mark::Skipped;
            let mut s = room(3);
            for (who, t) in [(0, "a1"), (0, "a2"), (1, "b1"), (2, "c1")] {
                enqueue(&mut s, who, t);
            }
            play(&mut s, row(&[(0, 2), (1, 1), (2, 1)]));
            let on = s.current_track().unwrap().id;
            // A skip of a song that is not on stage changes nothing.
            let before = s.clone();
            go(&mut s, 1, Intent::Skip(on + 99)).unwrap();
            assert_eq!(s, before);
            // Anyone may skip the song on stage.
            go(&mut s, 2, Intent::Skip(on)).unwrap();
            assert_eq!(marks(&s)[0], [Skipped]);
            assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));
            assert!(!s.queue.iter().any(|e| e.id == on), "the song is gone");

            // The host removing the song on stage skips it too.
            let on = s.current_track().unwrap().id;
            go(&mut s, 0, Intent::RemoveQueued(on)).unwrap();
            assert_eq!(marks(&s)[0], [Skipped, Skipped]);
            assert_eq!(s.stage, Some(queue_of(1)));
            // A song waiting behind the one on stage leaves without a mark.
            let b2 = enqueue(&mut s, 1, "b2");
            go(&mut s, 1, Intent::RemoveQueued(b2)).unwrap();
            assert_eq!(marks(&s)[1], Vec::<Mark>::new());

            // Its owner removing the song on stage, with nothing else to play, passes the turn.
            let on = s.current_track().unwrap().id;
            go(&mut s, 1, Intent::RemoveQueued(on)).unwrap();
            assert_eq!(marks(&s)[1], [Skipped]);
            assert_eq!(s.stage, Some(queue_of(2)));
            let on = s.current_track().unwrap().id;
            go(&mut s, 2, Intent::RemoveQueued(on)).unwrap();
            let t = turns(&s);
            assert_eq!(t.round, 2, "the round is over");
            assert_eq!(t.past[0][2].marks, [Skipped]);
            assert_eq!(s.stage, None, "nobody has a song left");
            assert!(matches!(t.phase, Phase::Idle));
        }

        #[test]
        fn pass_is_for_the_member_on_turn_and_the_host() {
            let mut s = room(3);
            for who in 0..3 {
                enqueue(&mut s, who, "x");
            }
            assert_eq!(
                go(&mut s, 0, Intent::PassTurn),
                Err(Reject::WrongMode),
                "outside round robin"
            );
            go(&mut s, 0, Intent::SetMode(ModeKind::Elected)).unwrap();
            assert_eq!(go(&mut s, 1, Intent::PassTurn), Err(Reject::WrongMode));
            play(&mut s, row(&[(1, 2), (2, 1), (0, 1)]));
            assert_eq!(s.stage, Some(queue_of(1)));
            let before = s.clone();
            assert_eq!(go(&mut s, 2, Intent::PassTurn), Err(Reject::NotYours));
            assert_eq!(s, before, "a refusal changes nothing");
            // The member on turn passes: both their slots are marked passed.
            go(&mut s, 1, Intent::PassTurn).unwrap();
            assert_eq!(marks(&s)[0], [Mark::Passed, Mark::Passed]);
            assert_eq!(s.stage, Some(queue_of(2)));
            // The host passes a turn that is not theirs.
            go(&mut s, 0, Intent::PassTurn).unwrap();
            assert_eq!(marks(&s)[1], [Mark::Passed]);
            assert_eq!(s.stage, Some(queue_of(0)));
            // A song that Pass stopped stays first in its owner's queue.
            assert_eq!(
                s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count(),
                1
            );
        }

        #[test]
        fn a_queue_that_runs_out_hands_the_block_to_the_live_share() {
            use Mark::{Absent, Ended};
            let mut s = room(3);
            mode(&mut s, ModeKind::Elected);
            publish(&mut s, 0, 1);
            publish(&mut s, 1, 0);
            enqueue(&mut s, 0, "a1");
            enqueue(&mut s, 1, "b1");
            play(&mut s, row(&[(0, 3), (1, 2), (2, 1)]));
            assert_eq!(s.stage, Some(queue_of(0)), "the queue plays first");
            end_song(&mut s);
            assert_eq!(marks(&s)[0], [Ended]);
            assert_eq!(s.stage, Some(key(0, 1)), "then A's live share");
            assert_eq!(s.current_track(), None);
            // A queues another song during the turn: it plays once this song is over.
            enqueue(&mut s, 0, "a2");
            assert_eq!(
                s.stage,
                Some(key(0, 1)),
                "the song in flight is not cut short"
            );
            assert!(song_over(&mut s, key(0, 1), Over::Ended, 10));
            assert_eq!(marks(&s)[0], [Ended, Ended]);
            assert_eq!(s.stage, Some(queue_of(0)), "the new song, in the same turn");
            end_song(&mut s);
            assert_eq!(marks(&s)[0], [Ended, Ended, Ended]);
            assert_eq!(s.stage, Some(queue_of(1)));

            // B has a song and a live share. Their second slot plays the share.
            end_song(&mut s);
            assert_eq!(s.stage, Some(key(1, 0)));
            assert!(song_over(&mut s, key(1, 0), Over::Ended, 20));
            // C has neither: the turn passes at once, marked as skipped.
            let t = turns(&s);
            assert_eq!(t.round, 2);
            assert_eq!(t.past[0][2].marks, [Absent]);
        }

        #[test]
        fn a_member_with_nothing_left_to_play_passes_at_once() {
            use Mark::{Absent, Ended};
            let mut s = room(2);
            enqueue(&mut s, 0, "a1");
            enqueue(&mut s, 1, "b1");
            play(&mut s, row(&[(0, 3), (1, 1)]));
            end_song(&mut s);
            let t = turns(&s);
            assert_eq!(t.past.len(), 0);
            assert_eq!(
                t.now[0].marks,
                [Ended, Absent, Absent],
                "A has no more songs and no share"
            );
            assert_eq!(s.stage, Some(queue_of(1)), "B is on stage at once");
        }

        #[test]
        fn a_live_shares_turn_moves_only_through_the_engine() {
            use Mark::{Ended, Paused};
            let mut s = room(3);
            publish(&mut s, 0, 1);
            publish(&mut s, 1, 0);
            publish(&mut s, 2, 0);
            play(&mut s, row(&[(0, 2), (1, 1), (2, 1)]));
            assert_eq!(s.stage, Some(key(0, 1)));
            // Time passing, and a song that ends elsewhere, do not move it.
            let before = s.clone();
            assert!(!tick(&mut s, 60_000));
            assert!(
                !song_over(&mut s, key(1, 0), Over::Ended, 60_000),
                "not the stage"
            );
            assert!(!stalled(&mut s, key(1, 0), 60_000));
            assert!(!song_over(&mut s, key(0, 9), Over::Ended, 60_000));
            assert_eq!(s, before);
            // A queue's songs end through the room, not through the engine.
            assert!(!song_over(&mut s, queue_of(0), Over::Ended, 60_000));
            // The engine sees a song end: one slot done, the turn goes on.
            assert!(song_over(&mut s, key(0, 1), Over::Ended, 61_000));
            assert_eq!(marks(&s)[0], [Ended]);
            assert_eq!(s.stage, Some(key(0, 1)));
            // The player stayed paused: the turn passes.
            assert!(stalled(&mut s, key(0, 1), 100_000));
            assert_eq!(marks(&s)[0], [Ended, Paused]);
            assert_eq!(s.stage, Some(key(1, 0)));
            // A song that ran past the limit ends the block.
            assert!(song_over(&mut s, key(1, 0), Over::Limit, 200_000));
            assert_eq!(marks(&s)[1], [Mark::Limit]);
            assert_eq!(s.stage, Some(key(2, 0)));
            // Outside round robin the engine's word changes nothing.
            mode(&mut s, ModeKind::Open);
            let before = s.clone();
            let stage = s.stage.unwrap();
            assert!(!song_over(&mut s, stage, Over::Ended, 300_000));
            assert_eq!(s, before);
        }

        #[test]
        fn a_queue_on_stage_ends_its_block_at_the_limit() {
            use Mark::Limit;
            let mut s = room(2);
            enqueue(&mut s, 0, "a1");
            enqueue(&mut s, 0, "a2");
            enqueue(&mut s, 1, "b1");
            play(&mut s, row(&[(0, 2), (1, 1)]));
            assert_eq!(s.stage, Some(queue_of(0)));
            // A song that has played to the limit ends the block, and the song with it.
            assert!(song_over(&mut s, queue_of(0), Over::Limit, 600_000));
            assert_eq!(marks(&s)[0], [Limit, Limit]);
            assert_eq!(s.stage, Some(queue_of(1)));
            assert_eq!(title_on_stage(&s).as_deref(), Some("b1"));
        }

        #[test]
        fn a_queued_song_that_reaches_the_limit_counts_as_played() {
            let mut s = room(2);
            let a = enqueue(&mut s, 0, "a1");
            enqueue(&mut s, 0, "a2");
            enqueue(&mut s, 1, "b1");
            set_repeat(&mut s, 0, a, Repeat::Times(1)).unwrap();
            play(&mut s, row(&[(0, 1), (1, 1)]));
            assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));
            assert!(song_over(&mut s, queue_of(0), Over::Limit, 600_000));
            // The song counted as played, and its repeat is the next play.
            assert_eq!(s.stage, Some(queue_of(1)));
            let a_queue: Vec<_> = s
                .queue
                .iter()
                .filter(|e| e.owner == MemberIdx(0))
                .map(|e| (e.title.as_str(), e.played))
                .collect();
            assert_eq!(a_queue, [("a1", 1), ("a2", 0)]);
            // Its last play is gone for good, so A's turn after plays what follows.
            end_song(&mut s);
            assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));
            assert!(song_over(&mut s, queue_of(0), Over::Limit, 1_200_000));
            assert_eq!(
                s.queue
                    .iter()
                    .filter(|e| e.owner == MemberIdx(0))
                    .map(|e| e.title.as_str())
                    .collect::<Vec<_>>(),
                ["a2"]
            );
        }

        #[test]
        fn the_share_on_stage_stopping_ends_the_turn() {
            let mut s = room(3);
            publish(&mut s, 0, 1);
            publish(&mut s, 0, 2);
            publish(&mut s, 1, 0);
            play(&mut s, row(&[(0, 2), (1, 1)]));
            assert_eq!(s.stage, Some(key(0, 1)));
            // A share that is not on stage stopping changes nothing.
            go(&mut s, 0, Intent::Unpublish(SourceId(2))).unwrap();
            assert_eq!(s.stage, Some(key(0, 1)));
            assert!(marks(&s)[0].is_empty());
            go(&mut s, 0, Intent::Unpublish(SourceId(1))).unwrap();
            assert_eq!(marks(&s)[0], [Mark::Stopped, Mark::Stopped]);
            assert_eq!(s.stage, Some(key(1, 0)));
        }

        #[test]
        fn a_member_who_leaves_ends_their_turn_and_their_blocks() {
            let mut s = room(3);
            for who in 0..3 {
                publish(&mut s, who, 0);
            }
            go(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: row(&[(0, 1), (1, 2), (2, 1), (1, 1)]),
                    seed: 1,
                },
            )
            .unwrap();
            assert_eq!(s.stage, Some(key(0, 0)));
            assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
            assert_eq!(s.stage, Some(key(1, 0)));
            leave(&mut s, MemberIdx(1));
            let t = turns(&s);
            assert_eq!(t.now[1].member, None, "the leaver's block has no member");
            assert_eq!(t.now[1].marks, [Mark::Left, Mark::Left]);
            assert_eq!(t.now[3].member, None);
            assert_eq!(s.stage, Some(key(2, 0)), "the next block starts at once");
            assert!(
                t.rule
                    .sequence
                    .blocks
                    .iter()
                    .all(|b| b.member != MemberIdx(1))
            );
        }

        #[test]
        fn a_dropped_connection_ends_the_turn_as_dropped() {
            let mut s = room(3);
            for who in 0..3 {
                publish(&mut s, who, 0);
            }
            play(&mut s, row(&[(1, 2), (2, 1), (1, 1)]));
            assert_eq!(s.stage, Some(key(1, 0)));
            // A member who is not on turn dropping moves nothing, but their block is skipped.
            away(&mut s, MemberIdx(2), 5_000);
            assert_eq!(s.stage, Some(key(1, 0)));
            let old = s.epoch;
            away(&mut s, MemberIdx(1), 5_000);
            assert_eq!(s.epoch, old + 1);
            let last = &turns(&s).past[0];
            assert_eq!(last[0].marks, [Mark::Dropped, Mark::Dropped]);
            assert_eq!(last[1].marks, [Mark::Absent], "C is away, so skipped");
            assert_eq!(last[2].marks, [Mark::Absent], "and so is B's other block");
            assert_eq!(s.stage, None, "nobody in the row is here");
            // A member back from away plays: the next round starts at once.
            join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
            assert_eq!(turns(&s).round, 2);
            assert_eq!(s.stage, Some(key(1, 0)));
        }

        #[test]
        fn a_member_who_joins_gets_a_block_at_the_end_of_a_custom_row() {
            let mut s = room(2);
            publish(&mut s, 0, 0);
            publish(&mut s, 1, 0);
            play(&mut s, row(&[(0, 1), (1, 1)]));
            join(&mut s, peer(5), "new".into(), PeerAddr::default()).unwrap();
            let t = turns(&s);
            assert_eq!(
                t.rule.sequence.blocks.last().map(|b| (b.member, b.slots)),
                Some((MemberIdx(2), 1))
            );
            assert_eq!(t.now.last().and_then(|p| p.member), Some(MemberIdx(2)));
            // They play when they share: their block is reached after the others'.
            publish(&mut s, 2, 0);
            assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
            assert!(song_over(&mut s, key(1, 0), Over::Ended, 2));
            assert_eq!(s.stage, Some(key(2, 0)));
        }

        #[test]
        fn a_preset_follows_the_room_as_friends_join() {
            let mut s = room(2);
            publish(&mut s, 0, 0);
            publish(&mut s, 1, 0);
            let rule = TurnRule {
                sequence: Sequence::preset(Preset::Snake, &[MemberIdx(0), MemberIdx(1)], 1, false),
                ..row(&[(0, 1)])
            };
            play(&mut s, rule);
            let order = |s: &RoomState| {
                turns(s)
                    .now
                    .iter()
                    .map(|p| p.member.unwrap().0)
                    .collect::<Vec<_>>()
            };
            assert_eq!(order(&s), [0, 1, 1, 0]);
            join(&mut s, peer(5), "new".into(), PeerAddr::default()).unwrap();
            assert_eq!(
                order(&s),
                [0, 1, 1, 0, 2],
                "a block at the end of this round"
            );
            // The next round is rebuilt from the room: both halves of the snake.
            for k in [key(0, 0), key(1, 0), key(1, 0), key(0, 0)] {
                assert!(song_over(&mut s, k, Over::Ended, 1));
            }
            assert_eq!(turns(&s).round, 2);
            assert_eq!(order(&s), [0, 1, 2, 2, 1, 0]);
        }

        #[test]
        fn only_the_host_sets_turns_and_they_must_fit_the_room() {
            let mut s = room(3);
            let before = s.clone();
            let set = |rule| Intent::SetTurns { rule, seed: 1 };
            assert_eq!(go(&mut s, 1, set(row(&[(0, 1)]))), Err(Reject::NotHost));
            assert_eq!(s, before);
            // A member who is not in the room, a block of 0 slots or of 10, too many slots, an
            // empty row, and a time or long-song limit out of range.
            let mut bad = vec![
                row(&[(0, 1), (7, 1)]),
                row(&[(0, 0)]),
                row(&[(0, 10)]),
                row(&[]),
            ];
            bad.push(row(&[(0, 9); 8]));
            let mut r = row(&[(0, 1)]);
            r.slot = Slot::Time {
                ms: MIN_TURN_MS - 1,
                cut: true,
            };
            bad.push(r);
            let mut r = row(&[(0, 1)]);
            r.long_song_ms = crate::turns::MAX_LONG_SONG_MS + 1;
            bad.push(r);
            for rule in bad {
                assert_eq!(
                    go(&mut s, 0, set(rule.clone())),
                    Err(Reject::BadTurns),
                    "{rule:?}"
                );
                assert_eq!(s, before);
            }
            // A member who left while the host edited: the rule names a stale index.
            leave(&mut s, MemberIdx(2));
            assert_eq!(
                go(&mut s, 0, set(row(&[(0, 1), (2, 1)]))),
                Err(Reject::BadTurns)
            );
            assert_eq!(go(&mut s, 0, set(row(&[(0, 1), (1, 1)]))), Ok(()));
        }

        #[test]
        fn set_turns_outside_round_robin_enters_it() {
            for from in [ModeKind::Open, ModeKind::Elected, ModeKind::Queue] {
                let mut s = room(2);
                publish(&mut s, 1, 0);
                mode(&mut s, from);
                go(
                    &mut s,
                    0,
                    Intent::SetTurns {
                        rule: row(&[(1, 2), (0, 1)]),
                        seed: 9,
                    },
                )
                .unwrap();
                assert!(matches!(s.mode, Mode::RoundRobin { .. }), "{from:?}");
                assert_eq!(turns(&s).seed, 9);
                assert_eq!(s.stage, Some(key(1, 0)), "{from:?}");
                assert_eq!(s.fallback, None);
            }
        }

        #[test]
        fn set_turns_in_round_robin_plays_from_the_next_round() {
            use Mark::Ended;
            let mut s = room(3);
            for who in 0..3 {
                enqueue(&mut s, who, "x");
                enqueue(&mut s, who, "y");
            }
            play(&mut s, row(&[(0, 1), (1, 1)]));
            end_song(&mut s);
            let saved = row(&[(2, 1), (1, 2)]);
            go(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: saved.clone(),
                    seed: 5,
                },
            )
            .unwrap();
            let t = turns(&s);
            assert_eq!(t.next.as_ref(), Some(&saved));
            assert_eq!((t.seed, t.round), (5, 1));
            assert_eq!(
                marks(&s),
                [vec![Ended], vec![]],
                "the round on stage keeps its marks"
            );
            assert_eq!(s.stage, Some(queue_of(1)), "and its order");
            end_song(&mut s);
            let t = turns(&s);
            assert_eq!(t.round, 2);
            assert_eq!(t.rule, saved);
            assert_eq!(s.stage, Some(queue_of(2)), "the saved row plays now");
            assert_eq!(t.now.iter().map(|p| p.slots).collect::<Vec<_>>(), [1, 2]);
        }

        #[test]
        fn set_mode_round_robin_gives_todays_timed_turns() {
            let mut s = room(4);
            publish(&mut s, 1, 0);
            publish(&mut s, 2, 0);
            publish(&mut s, 3, 0);
            apply(&mut s, MemberIdx(0), Intent::SetMode(rr()), 1_000).unwrap();
            let want = TurnRule::in_turn(
                Slot::Time { ms: T, cut: true },
                &(0..4).map(MemberIdx).collect::<Vec<_>>(),
            );
            assert_eq!(turns(&s).rule, want);
            assert_eq!(s.stage, Some(key(1, 0)));
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: T,
                    next_at_ms: 11_000
                }
            );
            assert!(!tick(&mut s, 10_999));
            assert!(tick(&mut s, 11_000));
            assert_eq!(s.stage, Some(key(2, 0)));
            assert_eq!(marks(&s)[1], [Mark::Cut], "the time was up");
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: T,
                    next_at_ms: 21_000
                }
            );
            // A saved length plays from the next round.
            apply(
                &mut s,
                MemberIdx(0),
                Intent::SetMode(ModeKind::RoundRobin { turn_ms: 2 * T }),
                12_000,
            )
            .unwrap();
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: T,
                    next_at_ms: 21_000
                }
            );
            assert!(tick(&mut s, 21_000));
            assert!(tick(&mut s, 31_000));
            assert_eq!(turns(&s).round, 2);
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: 2 * T,
                    next_at_ms: 51_000
                }
            );
        }

        #[test]
        fn a_new_host_keeps_the_turns_and_restarts_the_clock() {
            let mut s = room(3);
            for who in 0..3 {
                enqueue(&mut s, who, "x");
                enqueue(&mut s, who, "y");
            }
            go(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: row(&[(0, 2), (1, 2), (2, 1)]),
                    seed: 3,
                },
            )
            .unwrap();
            end_song(&mut s);
            end_song(&mut s);
            let kept = turns(&s).clone();
            assert_eq!(s.stage, Some(queue_of(1)));
            move_host(&mut s, MemberIdx(1)).unwrap();
            let t = turns(&s);
            assert_eq!(t.now[0].member, None, "the old host left its blocks");
            promote(&mut s, MemberIdx(1), 40_000, 70_000).unwrap();
            let t = turns(&s);
            assert_eq!(t.round, kept.round);
            assert_eq!(t.seed, 3);
            assert_eq!(t.since_ms(), Some(40_000), "the clock restarted");
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: DEFAULT_LONG_SONG_MS as u64 * 2,
                    next_at_ms: 40_000 + DEFAULT_LONG_SONG_MS as u64 * 2
                }
            );
        }

        #[test]
        fn a_state_from_a_0_4_0_host_gets_in_turn_time_slots() {
            let mut s = room(3);
            publish(&mut s, 1, 0);
            publish(&mut s, 2, 0);
            // What a 0.4.0 host sends: round robin, no turns, a deadline on its own clock.
            s.mode = Mode::RoundRobin {
                turn_ms: 20_000,
                next_at_ms: 777,
            };
            s.stage = Some(key(2, 0));
            move_host(&mut s, MemberIdx(1)).unwrap();
            promote(&mut s, MemberIdx(1), 1_000, 31_000).unwrap();
            let t = turns(&s);
            let slot = Slot::Time {
                ms: 20_000,
                cut: true,
            };
            assert_eq!(t.rule.slot, slot);
            assert_eq!(t.rule.sequence.follows, Some(Preset::InTurn));
            assert_eq!(t.rule.sequence.each, 1);
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms: 20_000,
                    next_at_ms: 21_000
                }
            );
            assert_eq!(
                s.stage,
                Some(key(1, 0)),
                "the new host's own turn: the others are away"
            );
        }

        #[test]
        fn a_queue_that_does_not_start_passes_the_turn() {
            let mut s = room(3);
            enqueue(&mut s, 1, "b");
            publish(&mut s, 2, 0);
            let at = |s: &mut RoomState, who, i| apply(s, MemberIdx(who), i, 100).unwrap();
            at(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: row(&[(1, 1), (2, 1)]),
                    seed: 0,
                },
            );
            // B's queue holds the stage before B publishes its source, and the host waits.
            let wait = StartWait::after_move(&s, Some(MemberIdx(0)), None, 100).unwrap();
            assert_eq!(wait.key, queue_of(1));
            assert_eq!(
                check_start(&mut s, wait, 100 + START_WAIT_MS - 1),
                Start::Waits
            );
            assert_eq!(s.stage, Some(queue_of(1)));
            // B never starts it: the turn passes to C, marked as skipped.
            assert_eq!(check_start(&mut s, wait, 100 + START_WAIT_MS), Start::Late);
            assert_eq!(marks(&s)[0], [Mark::Absent]);
            assert_eq!(s.stage, Some(key(2, 0)));
            assert_eq!(crate::wire::validate_state(&s), Ok(()));
        }

        #[test]
        fn a_0_4_0_members_queue_is_no_turn_but_its_live_share_is() {
            let mut s = room(3);
            enqueue(&mut s, 1, "b");
            enqueue(&mut s, 2, "c");
            publish(&mut s, 1, 0);
            legacy(&mut s, 1);
            go(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: row(&[(1, 1), (2, 1)]),
                    seed: 0,
                },
            )
            .unwrap();
            // B has a queued song and a live share: its turn plays the share, not the queue.
            assert_eq!(s.stage, Some(key(1, 0)));
            // B unpublishes: with only a queue it has nothing to play, so C has the turn.
            apply(&mut s, MemberIdx(1), Intent::Unpublish(SourceId(0)), 10).unwrap();
            assert_eq!(s.stage, Some(queue_of(2)));
            assert_eq!(marks(&s)[0], [Mark::Stopped]);
            // The mark never travels.
            let back: RoomState = postcard::from_bytes(&postcard::to_stdvec(&s).unwrap()).unwrap();
            assert!(!back.members[&MemberIdx(1)].legacy_queue);
        }

        #[test]
        fn a_member_the_host_left_out_stays_out_when_it_comes_back_from_away() {
            let mut s = room(3);
            publish(&mut s, 2, 0);
            play(&mut s, row(&[(0, 1), (1, 1)]));
            away(&mut s, MemberIdx(2), 50_000);
            join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
            let t = turns(&s);
            assert_eq!(t.rule.sequence.blocks.len(), 2, "no block ×1 for C");
            assert!(t.now.iter().all(|p| p.member != Some(MemberIdx(2))));
            assert_eq!(s.stage, None, "C has no turn");
        }

        #[test]
        fn a_hand_off_keeps_the_rule_on_a_guest_and_the_new_host_plays_it() {
            use Mark::Ended;
            let mut host = room(3);
            enqueue(&mut host, 1, "b1");
            enqueue(&mut host, 1, "b2");
            enqueue(&mut host, 2, "c1");
            let rule = TurnRule {
                sequence: Sequence::preset(
                    Preset::Snake,
                    &[MemberIdx(0), MemberIdx(1), MemberIdx(2)],
                    2,
                    false,
                ),
                slot: Slot::Song,
                long_song_ms: 7 * 60_000,
            };
            play(&mut host, rule.clone());
            end_song(&mut host);
            // The guest holds the turns the host sent, then reads the hand-off's state, which has
            // no turns and lacks the old host.
            let guest = host.clone();
            move_host(&mut host, MemberIdx(1)).unwrap();
            let mut state = host.clone();
            state.turns = None;
            state.keep_turns_of(&guest, 90);
            let kept = state
                .turns
                .as_ref()
                .expect("the guest keeps the round robin");
            assert_eq!(kept.rule.sequence.follows, Some(Preset::Snake));
            assert_eq!(kept.rule.sequence.each, 2);
            assert_eq!(kept.rule.slot, Slot::Song);
            assert_eq!(kept.rule.long_song_ms, 7 * 60_000);
            assert_eq!(kept.round, 1);
            assert_eq!(kept.now[1].marks, [Ended]);
            assert_eq!(state.turns, host.turns);
            // It promotes and plays the rule: B's second song, then the rest of the round.
            promote(&mut state, MemberIdx(1), 500, 5_500).unwrap();
            let t = turns(&state);
            assert_eq!(t.rule.sequence.follows, Some(Preset::Snake));
            assert_eq!(t.rule.long_song_ms, 7 * 60_000);
            assert_eq!(state.stage, Some(queue_of(1)));
            assert_eq!(title_on_stage(&state).as_deref(), Some("b2"));
        }

        #[test]
        fn the_stage_leaves_the_queue_of_a_0_4_0_member_when_round_robin_starts() {
            let mut s = room(2);
            legacy(&mut s, 1);
            enqueue(&mut s, 1, "b");
            publish(&mut s, 1, 0);
            // In Open, B's queue holds the stage.
            go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
            assert_eq!(s.stage, Some(queue_of(1)));
            play(&mut s, row(&[(1, 1)]));
            assert_eq!(s.stage, Some(key(1, 0)), "its live share is its turn");
        }

        #[test]
        fn a_member_who_rejoins_on_0_4_0_leaves_its_queue_in_the_same_step() {
            let mut s = room(2);
            enqueue(&mut s, 1, "b");
            enqueue(&mut s, 0, "a");
            play(&mut s, row(&[(1, 1), (0, 1)]));
            assert_eq!(s.stage, Some(queue_of(1)));
            let epoch = s.epoch;
            legacy(&mut s, 1);
            assert_eq!(s.epoch, epoch + 1, "one step, with no turn started between");
            assert_eq!(s.stage, Some(queue_of(0)), "B has nothing to play on 0.4.0");
            assert_eq!(marks(&s)[0], [Mark::Absent]);
        }

        #[test]
        fn a_following_rule_fills_its_row_from_the_room() {
            let mut s = room(3);
            publish(&mut s, 1, 0);
            let rule =
                TurnRule::following(Preset::Snake, 2, false, Slot::Song, DEFAULT_LONG_SONG_MS);
            assert_eq!(rule.check(&[]), Ok(()));
            play(&mut s, rule);
            let t = turns(&s);
            assert_eq!(t.rule.sequence.follows, Some(Preset::Snake));
            assert_eq!(t.now.len(), 6, "each of the three members, there and back");
            assert_eq!(s.stage, Some(key(1, 0)));
        }

        #[test]
        fn a_guest_takes_the_turns_the_host_sent_on_its_own_clock() {
            let mut host = room(2);
            publish(&mut host, 1, 0);
            apply(&mut host, MemberIdx(0), Intent::SetMode(rr()), 5_000).unwrap();
            // The guest reads a state, which holds no turns, then the turns, at its own time 90.
            let mut guest = host.clone();
            guest.turns = None;
            assert!(!accept_turns(&mut guest, None, 90) || guest.turns.is_none());
            let sent = host.turns_at(9_000).unwrap();
            assert_eq!(sent.ran_ms, 4_000);
            assert!(accept_turns(&mut guest, Some(sent.clone()), 90));
            let t = guest.turns.as_ref().unwrap();
            assert_eq!(
                t.since_ms(),
                Some(0),
                "90 less the 4 s that had run: before its time 0"
            );
            assert_eq!(
                t.deadline_ms(),
                Some(T),
                "the turn ends 10 s in, 6 s from now"
            );
            // A later state of the same round keeps them.
            let mut next = host.clone();
            next.turns = None;
            next.keep_turns_of(&guest, 90);
            assert_eq!(next.turns, guest.turns);
            // Turns that name a member the guest lacks, or arrive outside round robin, are dropped.
            let mut lost = guest.clone();
            leave(&mut lost, MemberIdx(1));
            lost.turns = None;
            assert!(!accept_turns(&mut lost, Some(sent.clone()), 90));
            assert_eq!(lost.turns, None);
            let mut open = guest.clone();
            mode(&mut open, ModeKind::Open);
            assert!(!accept_turns(&mut open, Some(sent), 90));
            assert_eq!(open.turns, None);
            // A guest that becomes host keeps the turns, on its own clock.
            let mut me = guest.clone();
            move_host(&mut me, MemberIdx(1)).unwrap();
            promote(&mut me, MemberIdx(1), 500, 5_500).unwrap();
            assert_eq!(me.turns.as_ref().unwrap().since_ms(), Some(500));
        }
    }
}

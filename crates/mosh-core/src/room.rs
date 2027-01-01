//! Room state and its reducer: join, leave, apply, tick.
//!
//! The host owns a [`RoomState`] and changes it only through [`join`], [`leave`], [`apply`],
//! [`tick`], [`move_host`], [`transfer`] and [`promote`]. Each call is atomic (an `Err` leaves the state
//! untouched), bumps `epoch` by exactly one when the state changed and not at all otherwise, and
//! ends with [`repair`] so every seat in `stage`, `fallback` and every vote point at a published
//! stream or at nothing. The exceptions are members' queues. A queue on a seat in Open, Elected or
//! Multi mode holds while it has a track, before its owner publishes the queue source
//! ([`StartWait`] bounds how long), and a vote for a queue stays while its owner is in the room.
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
use crate::pass::Pass;
use crate::remote::Remote;
use crate::turns::{Event, MAX_SEQUENCE_SLOTS, Over, Slot, Step, TurnRule, Turns, TurnsAt};
mod pace;
pub use pace::{MODE_PACE_MS, ModePace};
mod round_robin;
pub use round_robin::{accept_turns, roster, song_over, stalled, turn_share};
use round_robin::{
    ensure_turns, live_share, play_out_at_deadline, play_rule, round_robin_stage, step,
};

use crate::wire::{
    MAX_BASS_DB, MAX_FORMER, MAX_MEMBERS, MAX_PITCH, MAX_QUEUE, MAX_REPEAT, MAX_REVERB,
    MAX_SEAT_LEVEL, MAX_SOURCES_PER_MEMBER, MAX_STAGE, MAX_TITLE_CHARS, MAX_TURN_MS, MIN_TURN_MS,
    SPEEDS, name_key, text_ok, valid_label, valid_name,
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
    /// The member only listens, so the line of succession leaves it out. Its
    /// `Hello` says so, and a member before `audiomosh/31` neither says it nor reads it
    /// ([`crate::wire::v30`]).
    pub listen_only: bool,
    /// The host checked a pass for this member's device key, so a Discord account holds it
    /// ([`crate::pass`]). It is the host's word: the state never says which account, and a member
    /// before `audiomosh/32` neither sends a pass nor reads the mark ([`crate::wire::v31`]).
    pub verified: bool,
    /// The seat whose play `loves_current` is for, while it is on. [`crate::love::Fans`] sets it,
    /// so a member before `audiomosh/26`, shown one seat, sees only that seat's fans
    /// ([`crate::wire::v20`]). The state's bytes never carry it.
    #[serde(skip)]
    pub loves_seat: Option<StreamKey>,
    /// The member speaks a version before `audiomosh/27`, whose queue task never publishes in
    /// round robin: its queue is not a turn to play, its live shares still are. The host's engine sets it when the
    /// member joins ([`join_as`]); the state's bytes never carry it.
    #[serde(skip)]
    pub legacy_queue: bool,
}

impl Member {
    pub fn is_away(&self) -> bool {
        self.away_until.is_some()
    }
}

/// What a member brings to the room about itself: the name it asks for, its alien, whether it
/// only listens, and its pass when it has signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub avatar: Avatar,
    pub listen_only: bool,
    /// Unchecked. A host believes only what [`Pass::verify`] gives, which reaches the room as
    /// [`Checked::verified`].
    pub pass: Option<Pass>,
}

/// What the host itself learned about a joining member from its connection, never the member's
/// word. The state's bytes carry `verified` and never `legacy_queue`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    /// The member speaks a version before `audiomosh/27` ([`Member::legacy_queue`]).
    pub legacy_queue: bool,
    /// The member's pass passed [`Pass::verify`] for the connection's own key
    /// ([`Member::verified`]).
    pub verified: bool,
}

impl Profile {
    pub fn new(name: impl Into<String>, avatar: Avatar) -> Profile {
        Profile {
            name: name.into(),
            avatar,
            listen_only: false,
            pass: None,
        }
    }

    /// A member that only listens, so the line of succession leaves it out.
    pub fn listener(name: impl Into<String>, avatar: Avatar) -> Profile {
        Profile {
            listen_only: true,
            ..Profile::new(name, avatar)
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
    /// Up to [`MAX_STAGE`] members are on stage at once, one seat each.
    Multi,
}

/// The mode a member asks for. `SetMode` turns it into a [`Mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeKind {
    Open,
    Elected,
    RoundRobin { turn_ms: u64 },
    Queue,
    Multi,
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

/// One stream on stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub key: StreamKey,
    /// The share of the stream's own volume everyone hears, in percent, 0 to
    /// [`MAX_SEAT_LEVEL`]. Always [`MAX_SEAT_LEVEL`] outside Multi.
    pub level: u8,
    /// The member who set `level` on another member's seat. `None` when the seat's own member
    /// set it last, or nobody did. Always `None` outside Multi.
    pub set_by: Option<MemberIdx>,
}

impl Seat {
    /// A seat at full level that nobody has set.
    pub fn new(key: StreamKey) -> Seat {
        Seat {
            key,
            level: MAX_SEAT_LEVEL,
            set_by: None,
        }
    }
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
    /// Only the host changes the mode and the turns while this is set. Any member does while it
    /// is not, as in a new room. A state from a host before `audiomosh/38` reads it as set,
    /// because only that host can change its mode ([`crate::wire::v35`]).
    pub mode_locked: bool,
    /// The member whose `SetMode` or `SetTurns` last changed the mode or the turns. Always a
    /// member: it clears when that one is removed, because another may take its index. `None`
    /// before any change and from a host before `audiomosh/38`.
    pub mode_by: Option<MemberIdx>,
    /// The streams on stage, in the order they took their seats: at most one outside Multi, at
    /// most [`MAX_STAGE`] in Multi, one per member. Everyone hears them by default. The first seat
    /// colors the room and keeps the stage when the host leaves Multi.
    pub stage: Vec<Seat>,
    /// In Queue mode, the live share that gets the stage when the queue runs out: the last live
    /// share that held the stage, while it stays published. `None` once it unpublishes, until an
    /// empty queue picks another, and always `None` outside Queue mode. Always a published
    /// non-queue stream or `None`.
    pub fallback: Option<StreamKey>,
    /// In Open mode, the stage was left empty when the queue on it ran out, for anyone to claim: a
    /// share that is already live does not fill it on its own. Taking the stage, or starting a new
    /// share, ends it. Always `false` outside Open mode and while any seat is taken.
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
    /// follow it: the view of the turn on stage a peer before `audiomosh/27` gets. The state's bytes
    /// do not carry it: it travels in [`crate::wire::HostMsg::Turns`], to the peers that speak
    /// `audiomosh/27`.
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

    /// The stream on the first seat, which colors the room.
    pub fn first_seat(&self) -> Option<StreamKey> {
        self.stage.first().map(|s| s.key)
    }

    pub fn seat(&self, key: StreamKey) -> Option<&Seat> {
        self.stage.iter().find(|s| s.key == key)
    }

    pub fn on_stage(&self, key: StreamKey) -> bool {
        self.seat(key).is_some()
    }

    /// The seat `member` holds, if any. A member holds at most one.
    pub fn seat_of(&self, member: MemberIdx) -> Option<&Seat> {
        self.stage.iter().find(|s| s.key.member == member)
    }

    fn can_seat(&self, key: StreamKey) -> bool {
        if key.source == SourceId::QUEUE {
            self.has_queued(key.member)
        } else {
            self.is_published(key)
        }
    }

    /// The queue entry that plays now for `owner`, or as soon as `owner` publishes the queue
    /// source. In Queue mode it is the head of the room's queue, if `owner` owns it. In Open,
    /// Elected, Multi and Round robin each member's queue is their own: while `owner`'s queue
    /// holds a seat, it is `owner`'s first entry. In Round robin a queue holds the stage on its
    /// owner's turn.
    pub fn playing_track(&self, owner: MemberIdx) -> Option<&QueueEntry> {
        match self.mode {
            Mode::Queue => self.queue.first().filter(|e| e.owner == owner),
            Mode::Open | Mode::Elected | Mode::Multi | Mode::RoundRobin { .. } => {
                self.seat_of(owner)
                    .filter(|s| s.key.source == SourceId::QUEUE)?;
                self.queue.iter().find(|e| e.owner == owner)
            }
        }
    }

    /// Every entry that plays now: at most one outside Multi, one per seated queue in Multi.
    pub fn playing_tracks(&self) -> impl Iterator<Item = &QueueEntry> {
        let head = self.queue.first().filter(|_| self.mode == Mode::Queue);
        let seated = matches!(
            self.mode,
            Mode::Open | Mode::Elected | Mode::Multi | Mode::RoundRobin { .. }
        );
        head.into_iter().chain(
            self.stage
                .iter()
                .filter(move |_| seated)
                .filter_map(|s| self.playing_track(s.key.member)),
        )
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
    /// with a track that plays or can start.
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
    /// How entry `id` sounds, from its next frame on. Every member for an entry that plays now,
    /// the owner or the host for one that waits.
    SetEffects {
        id: u32,
        effects: Effects,
    },
    /// Host only: who takes over when the host leaves. `None` means the member who joined first.
    SetHeir(Option<MemberIdx>),
    /// The sender's new alien. The host paces these (see [`crate::avatar::Pace`]).
    SetAvatar(Avatar),
    /// Multi only: the stream's member or the host takes its seat off stage.
    LeaveStage(StreamKey),
    /// Multi only: any member sets the level of any seat, in percent. A level over
    /// [`MAX_SEAT_LEVEL`] is cut to it.
    SetSeatLevel {
        key: StreamKey,
        level: u8,
    },
    /// Only on `audiomosh/27`: round robin plays `rule`. Outside round robin it enters it; in
    /// round robin the rule plays from the next round. Any member sends it until the host locks
    /// the mode. The host's engine draws `seed`, the random value Shuffle needs, over whatever a
    /// guest sent, and the reducer only takes it.
    SetTurns {
        rule: TurnRule,
        seed: u64,
    },
    /// The member on turn or the host ends the turn, in round robin. Only on `audiomosh/27`.
    PassTurn,
    /// The host, or the owner onto one of their own entries, from `audiomosh/29`: entry `id`
    /// takes the place entry `to` holds now.
    MoveQueued {
        id: u32,
        to: u32,
    },
    /// Host only, and only on `audiomosh/38`: whether the host alone changes the mode.
    SetModeLock(bool),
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
    #[error("only its owner or the host may change that")]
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
    #[error("the stage is full")]
    StageFull,
    #[error("that stream has no seat on stage")]
    NotSeated,
    #[error("those turns do not fit the room")]
    BadTurns,
    #[error("the song that plays stays where it is")]
    EntryPlaying(u32),
    /// Only on `audiomosh/38`: an older member reads [`Reject::NotHost`].
    #[error("the host locked the mode")]
    ModeLocked,
    /// A guest's mode change inside [`MODE_PACE_MS`] of the last one ([`ModePace`]). Only on
    /// `audiomosh/38`: an older member reads [`Reject::NotHost`].
    #[error("the mode just changed. Try again in a few seconds")]
    ModeTooSoon,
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
    join_as(state, peer, profile, addr, Checked::default())
}

/// [`join`] for a member that speaks a version before `audiomosh/27` when `legacy_queue` is set,
/// whose queue task never publishes in round robin: its queue is no turn to play, its live shares still are. It is
/// part of the join, so no turn starts on that queue before the room knows. The host reads it off
/// the connection at every join; the state's bytes never carry it.
pub fn join_as(
    state: &mut RoomState,
    peer: PeerId,
    profile: Profile,
    addr: PeerAddr,
    checked: Checked,
) -> Result<MemberIdx, Reject> {
    let Profile {
        name,
        avatar,
        listen_only,
        pass: _,
    } = profile;
    let Checked {
        legacy_queue,
        verified,
    } = checked;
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
            m.listen_only = listen_only;
            m.verified = verified;
            m.legacy_queue = legacy_queue;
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
                listen_only,
                verified,
                loves_seat: None,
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
/// Leaves out the host and every member that only listens, the heir included. Away marks do not
/// change it, and joins and leaves never reorder the rest, so two snapshots of one room order any
/// two members the same way unless their heirs differ.
pub fn succession(s: &RoomState) -> Vec<MemberIdx> {
    let eligible = |i: MemberIdx| i != s.host && s.members.get(&i).is_some_and(|m| !m.listen_only);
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

/// Whether `who` may host next, as heir, as the target of a hand-off or as the target of a
/// transfer: another member who is present, not away and not only listening. `Reject::BadHeir`
/// otherwise.
fn may_host_next(s: &RoomState, who: MemberIdx) -> Result<(), Reject> {
    let cannot = |m: &Member| m.is_away() || m.listen_only;
    if who == s.host || s.members.get(&who).is_none_or(cannot) {
        return Err(Reject::BadHeir);
    }
    Ok(())
}

/// The host leaves and `to` takes over: `term` rises, and the old host goes with its sources and
/// queue entries, its key kept in `former`. `to` must be another member who is not away and does
/// not only listen.
pub fn move_host(state: &mut RoomState, to: MemberIdx) -> Result<(), Reject> {
    transact(state, |s| {
        may_host_next(s, to)?;
        let old = std::mem::replace(&mut s.host, to);
        s.term = s.term.saturating_add(1);
        retire(s, old);
        Ok(())
    })
}

/// The host gives the room to `to`, a connected member who may host next, and stays a member with
/// its sources, queue entries, vote and join order. `term` rises, and an heir equal to `to` clears.
/// Nothing goes to `former`: the old host is not leaving. `Reject::BadHeir` when `to` is the host,
/// absent, away, or only listening.
pub fn transfer(state: &mut RoomState, to: MemberIdx) -> Result<(), Reject> {
    transact(state, |s| {
        may_host_next(s, to)?;
        s.host = to;
        s.term = s.term.saturating_add(1);
        repair(s);
        Ok(())
    })
}

/// `me` starts hosting `state` at `now_ms` on its own clock. Nobody is connected to it yet, so
/// every other member is away until it reconnects or `away_until` passes. A round-robin turn
/// restarts its clock, because its deadline was on the old host's clock, and keeps its turns. A
/// state from a 0.4.0 host holds none: they start as In turn with time slots of its `turn_ms`.
/// When the state still names another host (that host vanished instead of handing off), the old
/// host is removed, its key kept in `former`, and `term` rises. A verified mark is its host's
/// word, and this host has checked nobody's pass yet, so every other member's mark drops until
/// its next `Hello`, and `me` keeps a mark only when `verified`, which the host's engine reads
/// off its own pass.
pub fn promote(
    state: &mut RoomState,
    me: MemberIdx,
    verified: bool,
    now_ms: u64,
    away_until: u64,
) -> Result<(), Reject> {
    transact(state, |s| {
        if !s.members.contains_key(&me) {
            return Err(Reject::NotInRoom);
        }
        s.clock = Clock(now_ms);
        for (&i, m) in s.members.iter_mut() {
            m.verified = i == me && verified;
        }
        // Away first: no turn below may start on a member who has not reconnected, since this host
        // does not know yet whose queue its build can play.
        for (&i, m) in s.members.iter_mut() {
            m.away_until = (i != me).then_some(away_until);
        }
        // A 0.4.0 host's round robin has no turns yet: it plays In turn from here on.
        ensure_turns(s);
        if let Some(turns) = &mut s.turns {
            turns.restart_clock(now_ms);
        }
        if s.host != me {
            let old = std::mem::replace(&mut s.host, me);
            s.term = s.term.saturating_add(1);
            retire(s, old);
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

/// The host always changes the mode. Any other member does until the host locks it.
fn may_set_mode(s: &RoomState, from: MemberIdx) -> Result<(), Reject> {
    if s.mode_locked && from != s.host {
        return Err(Reject::ModeLocked);
    }
    Ok(())
}

/// Runs `change` as `from`'s change of the mode, and names `from` if the mode or the turns are
/// other than before.
fn change_mode(
    s: &mut RoomState,
    from: MemberIdx,
    change: impl FnOnce(&mut RoomState) -> Result<(), Reject>,
) -> Result<(), Reject> {
    may_set_mode(s, from)?;
    let before = (s.mode, s.turns.clone());
    change(s)?;
    if (s.mode, &s.turns) != (before.0, &before.1) {
        s.mode_by = Some(from);
    }
    Ok(())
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
                    s.stage = vec![Seat::new(StreamKey {
                        member: from,
                        source: id,
                    })];
                }
                if new
                    && s.mode == Mode::Multi
                    && id != SourceId::QUEUE
                    && s.stage.len() < MAX_STAGE
                    && s.seat_of(from).is_none()
                {
                    s.stage.push(Seat::new(StreamKey {
                        member: from,
                        source: id,
                    }));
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
                if s.first_seat() == Some(key) {
                    step(s, Event::Stopped);
                }
            }
            Intent::SetMode(kind) => change_mode(s, from, |s| {
                match kind {
                    ModeKind::Open => set_mode(s, Next::Open),
                    ModeKind::Elected => set_mode(s, Next::Elected),
                    ModeKind::Queue => set_mode(s, Next::Queue),
                    ModeKind::Multi => set_mode(s, Next::Multi),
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
                Ok(())
            })?,
            Intent::TakeStage(key) => {
                match s.mode {
                    Mode::Open => {}
                    Mode::Multi if key.member != from => return Err(Reject::WrongMode),
                    Mode::Multi => {}
                    _ => return Err(Reject::WrongMode),
                }
                let ok = if key.source == SourceId::QUEUE {
                    s.queue_ready(key)
                } else {
                    s.is_published(key)
                };
                if !ok {
                    return Err(Reject::UnknownStream(key));
                }
                if s.mode == Mode::Open {
                    s.stage = vec![Seat::new(key)];
                } else if let Some(seat) = s.stage.iter_mut().find(|t| t.key.member == from) {
                    seat.key = key;
                } else if s.stage.len() < MAX_STAGE {
                    s.stage.push(Seat::new(key));
                } else {
                    return Err(Reject::StageFull);
                }
            }
            Intent::LeaveStage(key) => {
                multi_seat(s, key)?;
                if from != key.member && from != s.host {
                    return Err(Reject::NotYours);
                }
                s.stage.retain(|t| t.key != key);
            }
            Intent::SetSeatLevel { key, level } => {
                multi_seat(s, key)?;
                if let Some(seat) = s.stage.iter_mut().find(|t| t.key == key) {
                    seat.level = level.min(MAX_SEAT_LEVEL);
                    seat.set_by = (from != key.member).then_some(from);
                }
            }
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
                let playing = s.playing_tracks().any(|e| e.id == id);
                s.queue.remove(at);
                if playing {
                    step(s, Event::SongOver(Over::Skipped));
                }
            }
            // A Skip that crossed a TrackEnded or another Skip names a gone head, so it is a no-op.
            Intent::Skip(id) => {
                // In Open, Elected, Multi and RoundRobin a member's queue plays while it holds a seat.
                if s.playing_tracks().any(|e| e.id == id) {
                    s.queue.retain(|e| e.id != id);
                    step(s, Event::SongOver(Over::Skipped));
                }
            }
            // Stale ends arrive after skips, and a resent end after its entry played again, so
            // anything but the owner's own playing track at the play it names is a no-op.
            Intent::TrackEnded { id, play } => {
                if s.playing_track(from)
                    .is_some_and(|e| e.id == id && e.played == play)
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
                // Every member may retune what plays now, as every member may skip it.
                let playing = s.playing_tracks().any(|e| e.id == id);
                let entry = s.queue.iter_mut().find(|e| e.id == id);
                let entry = entry.ok_or(Reject::UnknownQueueEntry(id))?;
                if entry.owner != from && from != s.host && !playing {
                    return Err(Reject::NotYours);
                }
                entry.effects = effects;
            }
            Intent::SetHeir(heir) => {
                if from != s.host {
                    return Err(Reject::NotHost);
                }
                if let Some(h) = heir {
                    may_host_next(s, h)?;
                }
                s.heir = heir;
            }
            Intent::SetAvatar(avatar) => member.avatar = avatar,
            Intent::SetTurns { rule, seed } => change_mode(s, from, |s| {
                let members = member_ids(s);
                rule.check(&members).map_err(|_| Reject::BadTurns)?;
                play_rule(s, rule, seed);
                Ok(())
            })?,
            Intent::PassTurn => {
                let turns = s.turns.as_ref().ok_or(Reject::WrongMode)?;
                if from != s.host && turns.on_stage() != Some(from) {
                    return Err(Reject::NotYours);
                }
                step(s, Event::Pass);
            }
            Intent::MoveQueued { id, to } => {
                // The clock may have ended a turn since the last repair: judge the move by what
                // plays now, as the repair below would leave it.
                repair(s);
                move_queued(s, from, id, to)?;
            }
            Intent::SetModeLock(locked) => {
                if from != s.host {
                    return Err(Reject::NotHost);
                }
                s.mode_locked = locked;
            }
        }
        repair(s);
        Ok(())
    })
}

fn move_queued(s: &mut RoomState, from: MemberIdx, id: u32, to: u32) -> Result<(), Reject> {
    let at = s.queue.iter().position(|e| e.id == id);
    let at = at.ok_or(Reject::UnknownQueueEntry(id))?;
    let dest = s.queue.iter().position(|e| e.id == to);
    let dest = dest.ok_or(Reject::UnknownQueueEntry(to))?;
    let owner = s.queue[at].owner;
    let same_owner = owner == s.queue[dest].owner;
    let may = if same_owner {
        from == owner || from == s.host
    } else {
        from == s.host
    };
    if !may {
        return Err(Reject::NotYours);
    }
    let mut playing: Vec<u32> = s.playing_tracks().map(|e| e.id).collect();
    if let Some(&p) = playing.iter().find(|&&p| p == id || p == to) {
        return Err(Reject::EntryPlaying(p));
    }
    let mut moved = s.queue.clone();
    if same_owner {
        move_among_owners_places(&mut moved, at, dest);
    } else {
        let entry = moved.remove(at);
        moved.insert(dest, entry);
    }
    let old = std::mem::replace(&mut s.queue, moved);
    let mut after: Vec<u32> = s.playing_tracks().map(|e| e.id).collect();
    after.sort_unstable();
    playing.sort_unstable();
    if after != playing {
        s.queue = old;
        return Err(Reject::EntryPlaying(playing.first().copied().unwrap_or(id)));
    }
    Ok(())
}

fn move_among_owners_places(queue: &mut [QueueEntry], at: usize, dest: usize) {
    let owner = queue[at].owner;
    let places: Vec<usize> = (0..queue.len())
        .filter(|&i| queue[i].owner == owner)
        .collect();
    let rank = |at: usize| places.iter().filter(|&&i| i < at).count();
    let mut mine: Vec<QueueEntry> = places.iter().map(|&i| queue[i].clone()).collect();
    let entry = mine.remove(rank(at));
    mine.insert(rank(dest), entry);
    for (&i, e) in places.iter().zip(mine) {
        queue[i] = e;
    }
}

fn multi_seat(s: &RoomState, key: StreamKey) -> Result<(), Reject> {
    if s.mode != Mode::Multi {
        return Err(Reject::WrongMode);
    }
    if !s.on_stage(key) {
        return Err(Reject::NotSeated);
    }
    Ok(())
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

fn played_out(queue: &mut Vec<QueueEntry>, at: usize) {
    let mut ended = queue.remove(at);
    if let Some(left) = ended.repeat.after_play() {
        ended.repeat = left;
        ended.played = ended.played.wrapping_add(1);
        play_again(queue, ended);
    }
}

/// Puts an entry that ended and repeats back in as its owner's next track, without taking a
/// friend's turn. It goes where a new entry of its owner would go, then the owner's entries shift
/// one slot of the owner's along, so it takes the owner's first slot, the new head included when
/// that is the owner's. Every slot keeps its owner, as after an `Enqueue`, so a loop gives friends
/// their turns, and alone it plays again at once.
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

/// The one place that restores the stage invariants. Every mutation ends here.
///
/// Votes for streams that no longer exist are cleared, and votes for a queue once its owner leaves,
/// then the stage is recomputed per mode: Open keeps a still-published stage, and a queue while it
/// has a track, else moves to the lowest published non-queue stream, so a friend who starts
/// sharing in an empty room is heard. When a queue on stage runs out, Open leaves the stage empty
/// and `claimable` instead. Elected takes the plurality winner among the streams that can win
/// ([`RoomState::can_win`]), so a queue that runs out passes the stage to the next most voted; a
/// tie keeps the stage only if it is one of the tied leaders (else the lowest leader wins), and no
/// votes keeps a stage that can win. Queue follows the head's queue source, and with an empty
/// queue a live share holds the stage ([`queue_stage`]). Multi drops the seats whose stream is
/// gone, keeps the order and fills none. Only Queue keeps a `fallback`. An heir who left, who
/// became the host, or who came back only to listen, is cleared, and so is a `mode_by` who left. Outside Multi at most the first
/// seat stays, at full level.
fn repair(s: &mut RoomState) {
    if s.heir
        .is_some_and(|h| h == s.host || s.members.get(&h).is_none_or(|m| m.listen_only))
    {
        s.heir = None;
    }
    if s.mode_by.is_some_and(|m| !s.members.contains_key(&m)) {
        s.mode_by = None;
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

    if s.mode == Mode::Multi {
        keep_seats(s);
        s.claimable = false;
        s.fallback = None;
        return;
    }
    let first = s.first_seat();
    let current = first.filter(|k| s.is_published(*k));
    let (stage, fallback) = match s.mode {
        Mode::Open => {
            let (stage, claimable) = open_stage(s, first);
            s.claimable = claimable;
            (stage, None)
        }
        Mode::Elected => (elect(s, first.filter(|k| s.can_win(*k))), None),
        Mode::RoundRobin { .. } => {
            play_out_at_deadline(s);
            step(s, Event::Tick);
            (round_robin_stage(s), None)
        }
        Mode::Queue => queue_stage(s, current),
        Mode::Multi => unreachable!("Multi returned above"),
    };
    if s.mode != Mode::Open {
        s.claimable = false;
    }
    s.stage = stage.map(Seat::new).into_iter().collect();
    s.fallback = fallback;
    ensure_turns(s);
}

enum Next {
    Open,
    Elected,
    Queue,
    Multi,
    RoundRobin(Box<Turns>),
}

fn set_mode(s: &mut RoomState, next: Next) {
    let (mode, turns) = match next {
        Next::Open => (Mode::Open, None),
        Next::Elected => (Mode::Elected, None),
        Next::Queue => (Mode::Queue, None),
        Next::Multi => (Mode::Multi, None),
        Next::RoundRobin(turns) => (round_robin::mode_of(&turns), Some(turns)),
    };
    s.mode = mode;
    s.turns = turns;
}

fn member_ids(s: &RoomState) -> Vec<MemberIdx> {
    s.members.keys().copied().collect()
}

fn keep_seats(s: &mut RoomState) {
    let mut seats = std::mem::take(&mut s.stage);
    seats.retain(|t| s.can_seat(t.key));
    for t in &mut seats {
        t.set_by = t.set_by.filter(|h| s.members.contains_key(h));
    }
    s.stage = seats;
}

/// Open mode's stage and whether it is free to claim. A live share holds the stage while it is
/// published, and a queue while it has a track. When a queue on stage runs out, the stage stays
/// empty for anyone to claim, and so does a claimable one: only `TakeStage` or a new share fills
/// it. Any other empty stage goes to the lowest live share, as it always has.
fn open_stage(s: &RoomState, first: Option<StreamKey>) -> (Option<StreamKey>, bool) {
    match first.filter(|k| s.can_seat(*k)) {
        Some(k) => (Some(k), false),
        None if s.claimable || first.is_some_and(|k| k.source == SourceId::QUEUE) => (None, true),
        None => (first_live_share(s), false),
    }
}

/// How long a queue may hold the stage before its owner's app starts it: publishes its source.
pub const START_WAIT_MS: u64 = 5_000;

/// A queue on stage whose owner has not published it yet, on the host's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartWait {
    pub key: StreamKey,
    /// Who put the queue on stage: the host tells them when it does not start.
    pub by: Option<MemberIdx>,
    /// What held the stage before, which gets it back. `None` was an empty stage.
    pub before: Option<StreamKey>,
    pub due_ms: u64,
}

impl StartWait {
    /// The wait after the stage moved from `before`, by `by`'s action if one did it: for the queue
    /// now on stage, if its owner has not published it. Multi has no wait: a seated queue holds its
    /// seat while it has a track.
    pub fn after_move(
        state: &RoomState,
        by: Option<MemberIdx>,
        before: Option<StreamKey>,
        now_ms: u64,
    ) -> Option<StartWait> {
        let key = state
            .first_seat()
            .filter(|k| k.source == SourceId::QUEUE && !state.is_published(*k))
            .filter(|_| state.mode != Mode::Multi)?;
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
    Late,
}

/// Ends `wait` once its queue started or lost the stage, or the room turned to Multi. Once it is
/// due, the stage goes back to what held it before, if that plays, and else an Open stage is left
/// free to claim. A stage whose stream went meanwhile goes where the mode sends it. In Elected the
/// votes for the queue go too, so the tally moves on from it. In round robin the turn passes, as
/// if its member had nothing to play.
pub fn check_start(state: &mut RoomState, wait: StartWait, now_ms: u64) -> Start {
    if state.mode == Mode::Multi
        || state.first_seat() != Some(wait.key)
        || state.is_published(wait.key)
    {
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
            s.stage = wait
                .before
                .filter(|b| s.is_published(*b))
                .map(Seat::new)
                .into_iter()
                .collect();
            s.claimable = s.stage.is_empty();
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

/// In Queue mode, what takes the stage once the stream on it ends, by the rule `apply` follows
/// then: the head of the queue after the song on stage plays out, a repeat put back included, or
/// with the queue spent, the share the stage falls back to. A share on stage gives way to the
/// head. `None` in any other mode, or while nothing would change.
pub fn queue_next(s: &RoomState) -> Option<StreamKey> {
    if s.mode != Mode::Queue {
        return None;
    }
    let playing = s.first_seat().is_some_and(|k| k.source == SourceId::QUEUE);
    let mut queue = s.queue.clone();
    if playing && !queue.is_empty() {
        played_out(&mut queue, 0);
    }
    if let Some(head) = queue.first() {
        return Some(StreamKey {
            member: head.owner,
            source: SourceId::QUEUE,
        });
    }
    playing
        .then(|| (s.fallback.filter(|k| s.is_published(*k))).or_else(|| first_live_share(s)))
        .flatten()
}

fn stale_vote(s: &RoomState, v: StreamKey) -> bool {
    if v.source == SourceId::QUEUE {
        !s.members.contains_key(&v.member)
    } else {
        !s.is_published(v)
    }
}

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

    pub(super) const T: u64 = 10_000;

    pub(super) fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }
    pub(super) fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }
    pub(super) fn info(label: &str) -> SourceInfo {
        SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        }
    }
    /// A room with members 0..n named m0.., in `Open` mode.
    pub(super) fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(&mut s, peer(i), format!("m{i}").into(), PeerAddr::default()).unwrap();
        }
        s
    }
    pub(super) fn publish(s: &mut RoomState, who: u8, src: u8) {
        apply(
            s,
            MemberIdx(who),
            Intent::Publish(SourceId(src), info("x")),
            0,
        )
        .unwrap();
    }
    pub(super) fn go(s: &mut RoomState, who: u8, i: Intent) -> Result<(), Reject> {
        apply(s, MemberIdx(who), i, 0)
    }
    pub(super) fn mode(s: &mut RoomState, k: ModeKind) {
        go(s, 0, Intent::SetMode(k)).unwrap();
    }
    pub(super) fn ended(id: u32, play: u32) -> Intent {
        Intent::TrackEnded { id, play }
    }
    pub(super) fn set_repeat(
        s: &mut RoomState,
        who: u8,
        id: u32,
        repeat: Repeat,
    ) -> Result<(), Reject> {
        go(s, who, Intent::SetRepeat { id, repeat })
    }
    /// The head's owner ends its current play.
    pub(super) fn end_head(s: &mut RoomState) {
        let e = s.queue[0].clone();
        go(s, e.owner.0, ended(e.id, e.played)).unwrap();
    }
    pub(super) fn track(title: &str) -> Intent {
        Intent::Enqueue {
            title: title.into(),
            duration_ms: None,
        }
    }
    pub(super) fn enqueue(s: &mut RoomState, who: u8, title: &str) -> u32 {
        let id = s.next_queue_id;
        go(s, who, track(title)).unwrap();
        id
    }
    pub(super) fn ids(s: &RoomState) -> Vec<u32> {
        s.queue.iter().map(|e| e.id).collect()
    }
    pub(super) fn rr() -> ModeKind {
        ModeKind::RoundRobin { turn_ms: T }
    }
    fn rr_of(turn_ms: u64) -> ModeKind {
        ModeKind::RoundRobin { turn_ms }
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
            s.first_seat(),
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
        assert_eq!(s.first_seat(), None);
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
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
            let stage_before = s.first_seat();
            assert_eq!(
                go(&mut s, 0, Intent::Vote(Some(key(1, 4)))),
                Err(Reject::UnknownStream(key(1, 4)))
            );
            go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
            assert_eq!(s.members[&MemberIdx(0)].vote, Some(key(1, 0)), "{k:?}");
            if k == ModeKind::Elected {
                assert_eq!(s.first_seat(), Some(key(1, 0)));
            } else {
                assert_eq!(s.first_seat(), stage_before, "{k:?}");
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
        assert_eq!(s.first_seat(), None, "no votes and nothing current");
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        go(&mut s, 1, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "tie keeps the current stage"
        );
        go(&mut s, 3, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.first_seat(), Some(key(2, 0)), "plurality wins");
        go(&mut s, 1, Intent::Vote(None)).unwrap();
        go(&mut s, 3, Intent::Vote(None)).unwrap();
        go(&mut s, 0, Intent::Vote(None)).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "no votes keeps a valid stage"
        );
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.first_seat(), None, "no votes and invalid stage");
    }

    #[test]
    fn open_stage_moves_to_lowest_published_stream_when_empty_or_stale() {
        let mut s = room(3);
        assert_eq!(s.first_seat(), None);
        publish(&mut s, 2, 4);
        assert_eq!(
            s.first_seat(),
            Some(key(2, 4)),
            "first publisher takes the empty stage"
        );
        publish(&mut s, 1, 7);
        publish(&mut s, 1, 5);
        assert_eq!(s.first_seat(), Some(key(2, 4)), "a published stage is kept");
        go(&mut s, 2, Intent::Unpublish(SourceId(4))).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 5)), "lowest remaining stream");
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.first_seat(), None);
        publish(&mut s, 0, SourceId::QUEUE.0);
        assert_eq!(s.first_seat(), None, "queue sources never take the stage");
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
        assert_eq!(s.first_seat(), Some(queue_of(1)), "a friend's queue");
        assert_eq!(
            s.playing_tracks().next().map(|e| e.id),
            Some(a),
            "plays its owner's track, not the picker's"
        );
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(queue_of(1)),
            "before the queue source is published"
        );
        assert_eq!(s.playing_tracks().next().map(|e| e.id), Some(a));
        publish(&mut s, 1, 255);
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(0, 0)),
            "anyone can still take the stage from a queue"
        );
        assert_eq!(
            s.playing_tracks().next(),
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
        assert_eq!(s.first_seat(), Some(queue_of(1)), "once its owner is back");
    }

    fn pick(s: &mut RoomState, by: u8, owner: u8, now: u64) -> StartWait {
        let before = s.first_seat();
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
        assert_eq!(s.first_seat(), Some(queue_of(2)));
        let epoch = s.epoch;
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(
            s.first_seat(),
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
        assert!(s.claimable && s.stage.is_empty());
        enqueue(&mut s, 2, "b");
        let wait = pick(&mut s, 0, 2, 0);
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(
            s.first_seat(),
            None,
            "a live share does not take it on its own"
        );
        assert!(s.claimable);
    }

    #[test]
    fn a_late_start_leaves_the_stage_free_when_the_queue_before_it_ran_out() {
        let mut s = room(3);
        go(
            &mut s,
            0,
            Intent::SetMode(ModeKind::RoundRobin { turn_ms: T }),
        )
        .unwrap();
        let a = enqueue(&mut s, 0, "a");
        enqueue(&mut s, 1, "b");
        let before = s.first_seat();
        assert_eq!(before, Some(queue_of(0)));
        go(&mut s, 0, ended(a, 0)).unwrap();
        let wait = StartWait::after_move(&s, None, before, 0).unwrap();
        assert_eq!(
            wait.key,
            queue_of(1),
            "the turn passed to a queue that has not started"
        );
        publish(&mut s, 0, 0);
        go(&mut s, 0, Intent::SetMode(ModeKind::Open)).unwrap();
        publish(&mut s, 0, SourceId::QUEUE.0);
        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(
            s.first_seat(),
            None,
            "the queue before it is published but has no song, and a live share does not take it on its own"
        );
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
            s.playing_tracks().next().map(|e| e.id),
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
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        assert_eq!(s.playing_tracks().next().map(|e| e.id), Some(c));
    }

    #[test]
    fn a_queue_that_runs_out_leaves_the_stage_for_anyone_to_claim() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        let a = enqueue(&mut s, 1, "a");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        publish(&mut s, 1, 255);
        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s.first_seat(), None, "its owner is taken off stage");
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
            s.first_seat(),
            None,
            "a share that was already live does not fill it"
        );
        publish(&mut s, 2, 1);
        assert_eq!(
            s.first_seat(),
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
            (s.first_seat(), s.claimable),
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
            assert_eq!(s.first_seat(), Some(queue_of(1)));
            let now = s.playing_tracks().next().map(|e| (e.id, e.played));
            assert_eq!(now, Some((a, play + 1)));
        }
        set_repeat(&mut s, 1, a, Repeat::Off).unwrap();
        go(&mut s, 1, ended(a, 3)).unwrap();
        assert_eq!((s.first_seat(), s.claimable), (None, true));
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
            assert_eq!((s.first_seat(), s.claimable), (None, true), "{how}");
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
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        mode(&mut s, ModeKind::Open);
        assert_eq!(
            s.first_seat(),
            Some(queue_of(1)),
            "its owner plays on from their own queue"
        );
        assert_eq!(s.playing_tracks().next().map(|e| e.id), Some(a));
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
        assert_eq!(s.first_seat(), Some(x));
        go(&mut s, 1, Intent::Vote(Some(y))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(x),
            "x=2 y=2: x is a tied leader and stays"
        );
        go(&mut s, 2, Intent::Vote(Some(z))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(y),
            "x=1 y=2 z=2: x lost, lowest leader wins"
        );
    }

    #[test]
    fn open_stage_survives_switch_to_elected_without_votes() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        mode(&mut s, ModeKind::Elected);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
    }

    #[test]
    fn round_robin_rotates_in_member_order_skipping_queue_sources() {
        let mut s = room(4);
        publish(&mut s, 0, 7);
        publish(&mut s, 0, 3);
        publish(&mut s, 1, 255); // queue source only: never on the rotation
        publish(&mut s, 3, 1);
        apply(&mut s, MemberIdx(0), Intent::SetMode(rr()), 1_000).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(0, 7)),
            "the open stage is kept on switch"
        );
        let epoch = s.epoch;
        assert!(!tick(&mut s, 10_999));
        assert_eq!(s.epoch, epoch);
        assert!(tick(&mut s, 11_000));
        assert_eq!(s.first_seat(), Some(key(3, 1)));
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
        assert!(tick(&mut s, 25_000));
        assert_eq!(s.first_seat(), Some(key(0, 3)), "wraps");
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        leave(&mut s, MemberIdx(2));
        assert_eq!(s.first_seat(), None);
        assert!(
            !tick(&mut s, 100_000),
            "an idle stage has no deadline to pass"
        );
        assert_eq!(s.first_seat(), None);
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
            s.first_seat(),
            None,
            "head owner has not published the queue source"
        );
        publish(&mut s, 1, 255);
        assert_eq!(s.first_seat(), Some(key(1, 255)));

        // stale or foreign TrackEnded: Ok, no change, no epoch bump
        let before = s.clone();
        go(&mut s, 2, ended(a, 0)).unwrap();
        go(&mut s, 1, ended(b, 0)).unwrap();
        go(&mut s, 1, ended(77, 0)).unwrap();
        go(&mut s, 1, ended(a, 1)).unwrap();
        assert_eq!(s, before);

        go(&mut s, 1, ended(a, 0)).unwrap();
        assert_eq!(s.queue.iter().map(|e| e.id).collect::<Vec<_>>(), [b, c]);
        assert_eq!(s.first_seat(), None, "new head's owner has no queue source");
        go(&mut s, 0, Intent::RemoveQueued(b)).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 255)));
        go(&mut s, 0, Intent::Skip(c)).unwrap();
        assert!(s.queue.is_empty());
        assert_eq!(s.first_seat(), None);
        assert_eq!(enqueue(&mut s, 0, "d"), 3, "ids are never reused");
    }

    #[test]
    fn a_live_share_holds_the_stage_after_the_last_queued_track_ends() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "an empty queue keeps the share"
        );
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        assert_eq!(
            s.first_seat(),
            Some(key(0, 255)),
            "the queue takes the stage"
        );
        assert_eq!(s.fallback, Some(key(1, 0)));
        end_head(&mut s);
        assert!(s.queue.is_empty());
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "the live share holds the stage"
        );
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn the_queue_hands_the_stage_back_to_the_share_it_took_it_from() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 1);
        go(&mut s, 2, Intent::TakeStage(key(2, 1))).unwrap();
        mode(&mut s, ModeKind::Queue);
        assert_eq!(
            s.first_seat(),
            Some(key(2, 1)),
            "not the lowest: the one on stage"
        );
        let a = enqueue(&mut s, 0, "a");
        assert_eq!(
            s.first_seat(),
            Some(key(2, 1)),
            "the share waits for the head"
        );
        publish(&mut s, 0, 255);
        assert_eq!(s.first_seat(), Some(key(0, 255)));
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(
            s.first_seat(),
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        // The owner's queue source is still published while it plays out its last track.
        enqueue(&mut s, 1, "b");
        assert_eq!(s.first_seat(), Some(key(1, 0)), "until b's owner publishes");
        publish(&mut s, 1, 255);
        assert_eq!(
            s.first_seat(),
            Some(key(1, 255)),
            "the head takes the stage"
        );
        let c = enqueue(&mut s, 0, "c");
        end_head(&mut s);
        assert_eq!(
            s.first_seat(),
            Some(key(0, 255)),
            "a published next head plays at once"
        );
        go(&mut s, 0, Intent::Unpublish(SourceId::QUEUE)).unwrap();
        assert_eq!(s.first_seat(), None, "a gap between tracks stays empty");
        assert_eq!(s.fallback, Some(key(1, 0)), "and keeps the fallback");
        go(&mut s, 0, Intent::RemoveQueued(c)).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 0)));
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
        assert_eq!(s.first_seat(), Some(key(0, 255)), "the queue keeps playing");
        end_head(&mut s);
        assert_eq!(s.first_seat(), Some(key(1, 0)), "the lowest live share");
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(2, 0)),
            "the stage share unpublished"
        );
        leave(&mut s, MemberIdx(2));
        assert_eq!(s.first_seat(), None, "nothing is shared");
        assert_eq!(s.fallback, None);
        publish(&mut s, 3, 4);
        assert_eq!(
            s.first_seat(),
            Some(key(3, 4)),
            "a new share starts the stage"
        );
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
        assert_eq!(
            s.first_seat(),
            None,
            "a new pick skips a member who is away"
        );
        join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 0)), "back, and on stage");
    }

    #[test]
    fn queue_next_names_what_takes_the_stage_when_the_song_on_it_ends() {
        let mut s = room(3);
        publish(&mut s, 2, 0);
        go(&mut s, 0, Intent::TakeStage(key(2, 0))).unwrap();
        mode(&mut s, ModeKind::Queue);
        assert_eq!(queue_next(&s), None, "a share plays and nobody queues");
        let a = enqueue(&mut s, 0, "a");
        enqueue(&mut s, 1, "b");
        assert_eq!(
            queue_next(&s),
            Some(key(0, 255)),
            "the head, once it starts"
        );
        publish(&mut s, 0, 255);
        publish(&mut s, 1, 255);
        assert_eq!(s.first_seat(), Some(key(0, 255)));
        assert_eq!(queue_next(&s), Some(key(1, 255)));
        go(
            &mut s,
            0,
            Intent::SetRepeat {
                id: a,
                repeat: Repeat::Loop,
            },
        )
        .unwrap();
        let mut ends = 0;
        while ends < 4 {
            let next = queue_next(&s);
            end_head(&mut s);
            assert_eq!(s.first_seat(), next, "after {ends} ends");
            ends += 1;
        }
        go(
            &mut s,
            0,
            Intent::SetRepeat {
                id: a,
                repeat: Repeat::Off,
            },
        )
        .unwrap();
        while s.queue.len() > 1 {
            end_head(&mut s);
        }
        assert_eq!(
            queue_next(&s),
            Some(key(2, 0)),
            "the share it took the stage from"
        );
        end_head(&mut s);
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        assert_eq!(queue_next(&s), None);
    }

    #[test]
    fn queue_next_falls_back_to_the_first_live_share_and_is_none_outside_queue_mode() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        enqueue(&mut s, 0, "a");
        publish(&mut s, 0, 255);
        publish(&mut s, 2, 0);
        assert_eq!(s.first_seat(), Some(key(0, 255)));
        assert_eq!(
            queue_next(&s),
            Some(key(2, 0)),
            "no fallback: the first live share"
        );
        enqueue(&mut s, 0, "a again");
        assert_eq!(queue_next(&s), Some(key(0, 255)), "its owner's next song");
        mode(&mut s, ModeKind::Open);
        assert_eq!(queue_next(&s), None);
    }

    #[test]
    fn other_modes_keep_their_stage_and_hold_no_fallback() {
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
            assert_eq!(s.first_seat(), Some(key(2, 0)), "{k:?}");
            assert_eq!(s.fallback, None, "{k:?}");
            go(&mut s, 2, Intent::Unpublish(SourceId(0))).unwrap();
            assert_eq!(s.first_seat(), want, "{k:?} re-picks as before");
        }
        // Leaving Queue mode forgets the fallback.
        let mut s = room(2);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.fallback, Some(key(1, 0)));
        mode(&mut s, ModeKind::Open);
        assert_eq!((s.first_seat(), s.fallback), (Some(key(1, 0)), None));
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
            assert_eq!(s.first_seat(), Some(key(1, 255)), "the stage stays on it");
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
    fn the_owner_or_the_host_sets_effects_on_a_waiting_entry_within_the_limits() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        assert_eq!(
            s.queue[0].effects,
            Effects::NONE,
            "a new entry plays as it is"
        );
        let before = s.clone();
        assert_eq!(
            set_effects(&mut s, 2, a, NIGHTCORE),
            Err(Reject::NotYours),
            "a guest may not retune an entry that only waits"
        );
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
    fn every_member_sets_the_effects_of_an_entry_that_plays_now_in_queue_mode() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        publish(&mut s, 1, 255);
        let too_fast = Effects {
            speed: *SPEEDS.end() + 1,
            ..Effects::NONE
        };
        assert_eq!(
            set_effects(&mut s, 2, a, too_fast),
            Err(Reject::BadEffects),
            "the limits hold for a guest on the head"
        );
        set_effects(&mut s, 2, a, NIGHTCORE).unwrap();
        assert_eq!(s.queue[0].effects, NIGHTCORE, "a guest retunes the head");
        let before = s.clone();
        assert_eq!(set_effects(&mut s, 2, b, NIGHTCORE), Err(Reject::NotYours));
        assert_eq!(s, before, "the entry behind the head still waits");
        go(&mut s, 2, Intent::Skip(a)).unwrap();
        set_effects(&mut s, 2, b, NIGHTCORE).unwrap();
        assert_eq!(s.queue[0].effects, NIGHTCORE, "b plays now, so it opens up");
    }

    #[test]
    fn every_member_sets_the_effects_of_a_members_first_track_in_open_mode() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        go(
            &mut s,
            1,
            Intent::TakeStage(StreamKey {
                member: MemberIdx(1),
                source: SourceId::QUEUE,
            }),
        )
        .unwrap();
        assert!(s.playing_tracks().any(|e| e.id == a));
        publish(&mut s, 1, 255);
        set_effects(&mut s, 2, a, NIGHTCORE).unwrap();
        assert_eq!(s.queue[0].effects, NIGHTCORE);
        let before = s.clone();
        assert_eq!(
            set_effects(&mut s, 1, b, NIGHTCORE),
            Err(Reject::NotYours),
            "member 2's queue does not hold the stage"
        );
        assert_eq!(s, before);
    }

    #[test]
    fn in_multi_every_member_sets_the_first_track_of_each_seated_queue_only() {
        let mut s = multi_room(4);
        let a1 = enqueue(&mut s, 1, "a1");
        let a2 = enqueue(&mut s, 1, "a2");
        let b1 = enqueue(&mut s, 2, "b1");
        for who in [1, 2] {
            go(&mut s, who, Intent::TakeStage(key(who, SourceId::QUEUE.0))).unwrap();
        }
        for (id, owner) in [(a1, 1), (b1, 2)] {
            assert!(s.playing_tracks().any(|e| e.id == id), "owner {owner}");
        }
        set_effects(&mut s, 3, a1, NIGHTCORE).unwrap();
        set_effects(&mut s, 3, b1, NIGHTCORE).unwrap();
        let before = s.clone();
        assert_eq!(
            set_effects(&mut s, 3, a2, NIGHTCORE),
            Err(Reject::NotYours),
            "the second track of a seated queue still waits"
        );
        assert_eq!(s, before);
        set_effects(&mut s, 1, a2, NIGHTCORE).unwrap();
        set_effects(&mut s, 0, a2, Effects::NONE).unwrap();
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
        let stage = s.first_seat();
        set_effects(&mut s, 0, a, Effects::NONE).unwrap();
        assert_eq!((s.first_seat(), s.queue[0].played), (stage, 1));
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

    fn move_queued(s: &mut RoomState, who: u8, id: u32, to: u32) -> Result<(), Reject> {
        go(s, who, Intent::MoveQueued { id, to })
    }

    fn owners(s: &RoomState) -> Vec<u8> {
        s.queue.iter().map(|e| e.owner.0).collect()
    }

    fn rounds() -> RoomState {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        for who in [1, 2, 1, 2, 1] {
            enqueue(&mut s, who, "t");
        }
        assert_eq!(ids(&s), [0, 1, 2, 3, 4]);
        assert_eq!(owners(&s), [1, 2, 1, 2, 1]);
        s
    }

    #[test]
    fn an_owner_moves_a_song_among_their_own_places() {
        let mut s = rounds();
        move_queued(&mut s, 1, 4, 2).unwrap();
        assert_eq!(ids(&s), [0, 1, 4, 3, 2]);
        assert_eq!(owners(&s), [1, 2, 1, 2, 1], "every place keeps its owner");
        move_queued(&mut s, 1, 2, 4).unwrap();
        assert_eq!(ids(&s), [0, 1, 2, 3, 4], "and back");
        let epoch = s.epoch;
        move_queued(&mut s, 2, 1, 3).unwrap();
        assert_eq!((ids(&s), s.epoch), (vec![0, 3, 2, 1, 4], epoch + 1));
        assert_eq!(owners(&s), [1, 2, 1, 2, 1]);
    }

    #[test]
    fn the_host_moves_a_song_across_members() {
        let mut s = rounds();
        move_queued(&mut s, 0, 3, 2).unwrap();
        assert_eq!(ids(&s), [0, 1, 3, 2, 4]);
        assert_eq!(owners(&s), [1, 2, 2, 1, 1], "a free move may break a round");
        move_queued(&mut s, 0, 0, 1).expect_err("the head plays");
        move_queued(&mut s, 0, 2, 4).unwrap();
        assert_eq!(ids(&s), [0, 1, 3, 4, 2]);
        assert_eq!(owners(&s), [1, 2, 2, 1, 1]);
    }

    #[test]
    fn the_hosts_move_within_a_friends_songs_keeps_the_rounds() {
        let mut s = rounds();
        move_queued(&mut s, 0, 4, 2).unwrap();
        assert_eq!(ids(&s), [0, 1, 4, 3, 2]);
        assert_eq!(owners(&s), [1, 2, 1, 2, 1]);
    }

    #[test]
    fn a_guest_moves_only_their_own_songs_among_their_own_places() {
        let mut s = rounds();
        let before = s.clone();
        assert_eq!(move_queued(&mut s, 2, 2, 4), Err(Reject::NotYours));
        assert_eq!(move_queued(&mut s, 1, 4, 3), Err(Reject::NotYours));
        assert_eq!(move_queued(&mut s, 1, 3, 4), Err(Reject::NotYours));
        assert_eq!(move_queued(&mut s, 2, 4, 3), Err(Reject::NotYours));
        assert_eq!(s, before);
    }

    #[test]
    fn the_song_that_plays_stays_where_it_is() {
        let mut s = rounds();
        let before = s.clone();
        for who in [0, 1] {
            assert_eq!(move_queued(&mut s, who, 0, 2), Err(Reject::EntryPlaying(0)));
            assert_eq!(move_queued(&mut s, who, 2, 0), Err(Reject::EntryPlaying(0)));
        }
        assert_eq!(move_queued(&mut s, 0, 3, 0), Err(Reject::EntryPlaying(0)));
        assert_eq!(s, before);
    }

    #[test]
    fn a_move_never_puts_an_entry_ahead_of_its_owners_playing_one() {
        let mut s = room(3);
        let c = enqueue(&mut s, 2, "c");
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(ids(&s), [c, a, b]);
        assert_eq!(s.playing_tracks().map(|e| e.id).collect::<Vec<_>>(), [a]);
        let before = s.clone();
        assert_eq!(move_queued(&mut s, 0, b, c), Err(Reject::EntryPlaying(a)));
        assert_eq!(move_queued(&mut s, 1, b, a), Err(Reject::EntryPlaying(a)));
        assert_eq!(s, before);
        move_queued(&mut s, 0, c, b).unwrap();
        assert_eq!(ids(&s), [a, b, c], "behind it is fine");
    }

    #[test]
    fn a_move_that_crossed_a_skip_names_a_gone_entry() {
        let mut s = rounds();
        go(&mut s, 2, Intent::Skip(0)).unwrap();
        let before = s.clone();
        assert_eq!(
            move_queued(&mut s, 1, 0, 4),
            Err(Reject::UnknownQueueEntry(0))
        );
        assert_eq!(
            move_queued(&mut s, 1, 4, 0),
            Err(Reject::UnknownQueueEntry(0))
        );
        assert_eq!(
            move_queued(&mut s, 0, 9, 4),
            Err(Reject::UnknownQueueEntry(9))
        );
        assert_eq!(s, before);
    }

    #[test]
    fn a_move_onto_its_own_place_changes_nothing() {
        let mut s = rounds();
        let before = s.clone();
        move_queued(&mut s, 1, 2, 2).unwrap();
        move_queued(&mut s, 0, 3, 3).unwrap();
        assert_eq!(s, before);
        assert_eq!(move_queued(&mut s, 2, 2, 2), Err(Reject::NotYours));
    }

    #[test]
    fn skip_only_where_a_queue_plays() {
        let mut s = room(2);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        mode(&mut s, ModeKind::Elected);
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        assert_eq!(s, before);

        mode(&mut s, rr());
        assert_eq!(s.first_seat(), Some(key(1, SourceId::QUEUE.0)));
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

    /// One ask for each way a member changes the mode: every mode, and the turns.
    fn mode_changes() -> Vec<Intent> {
        let rule = TurnRule::in_turn(Slot::Song, &[MemberIdx(0), MemberIdx(1)]);
        [
            ModeKind::Queue,
            ModeKind::Elected,
            ModeKind::Multi,
            rr(),
            ModeKind::Open,
        ]
        .map(Intent::SetMode)
        .into_iter()
        .chain([Intent::SetTurns { rule, seed: 1 }])
        .collect()
    }

    #[test]
    fn a_member_changes_the_mode_until_the_host_locks_it() {
        let mut s = room(2);
        assert!(!s.mode_locked, "a new room is not locked");
        for ask in mode_changes() {
            let before = s.mode;
            assert_eq!(go(&mut s, 1, ask.clone()), Ok(()), "{ask:?}");
            assert_ne!(s.mode, before, "{ask:?}");
        }
    }

    #[test]
    fn a_locked_mode_takes_only_the_host() {
        let mut s = room(2);
        go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
        let before = s.clone();
        for ask in mode_changes() {
            assert_eq!(
                go(&mut s, 1, ask.clone()),
                Err(Reject::ModeLocked),
                "{ask:?}"
            );
        }
        assert_eq!(s, before);
        for ask in mode_changes() {
            assert_eq!(go(&mut s, 0, ask.clone()), Ok(()), "{ask:?}");
        }
        assert!(s.mode_locked, "the host's own changes leave it locked");
    }

    #[test]
    fn only_the_host_locks_and_unlocks_the_mode() {
        let mut s = room(2);
        assert_eq!(
            go(&mut s, 1, Intent::SetModeLock(true)),
            Err(Reject::NotHost)
        );
        assert!(!s.mode_locked);
        let epoch = s.epoch;
        for _ in 0..2 {
            go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
            assert_eq!((s.mode_locked, s.epoch), (true, epoch + 1));
        }
        assert_eq!(
            go(&mut s, 1, Intent::SetModeLock(false)),
            Err(Reject::NotHost)
        );
        assert!(s.mode_locked);
        go(&mut s, 0, Intent::SetModeLock(false)).unwrap();
        go(&mut s, 1, Intent::SetMode(ModeKind::Queue)).unwrap();
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn the_mode_names_who_changed_it_last() {
        let mut s = room(2);
        assert_eq!(s.mode_by, None, "nobody yet");
        go(&mut s, 0, Intent::SetMode(ModeKind::Open)).unwrap();
        assert_eq!(s.mode_by, None, "Open is what a new room plays");
        // Each ask in turn changes the room, from one member and then the other.
        for (ask, who) in mode_changes().into_iter().zip([1, 0].into_iter().cycle()) {
            go(&mut s, who, ask.clone()).unwrap();
            assert_eq!(s.mode_by, Some(MemberIdx(who)), "{ask:?}");
        }
        go(&mut s, 1, Intent::SetMode(ModeKind::Queue)).unwrap();
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue)).unwrap();
        go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
        enqueue(&mut s, 0, "a");
        assert_eq!(
            go(&mut s, 0, Intent::SetMode(rr_of(1))),
            Err(Reject::BadTurn)
        );
        assert_eq!(s.mode_by, Some(MemberIdx(1)), "none of those changed it");
    }

    #[test]
    fn a_member_who_goes_takes_their_name_off_the_mode() {
        type Change = fn(&mut RoomState);
        let gone: [(&str, Change); 4] = [
            ("leave", |s| leave(s, MemberIdx(1))),
            ("away too long", |s| {
                away(s, MemberIdx(1), T);
                tick(s, T);
            }),
            ("move_host from them", |s| {
                transfer(s, MemberIdx(1)).unwrap();
                move_host(s, MemberIdx(2)).unwrap();
            }),
            ("promote over them", |s| {
                transfer(s, MemberIdx(1)).unwrap();
                promote(s, MemberIdx(2), false, 0, T).unwrap();
            }),
        ];
        for (how, change) in gone {
            let mut s = room(3);
            go(&mut s, 1, Intent::SetMode(ModeKind::Queue)).unwrap();
            change(&mut s);
            assert!(!s.members.contains_key(&MemberIdx(1)), "{how}");
            assert_eq!(s.mode_by, None, "{how}");
        }
        let mut s = room(2);
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue)).unwrap();
        transfer(&mut s, MemberIdx(1)).unwrap();
        assert_eq!(
            s.mode_by,
            Some(MemberIdx(0)),
            "a member keeps its name there"
        );
    }

    #[test]
    fn the_lock_follows_the_room_to_a_new_host() {
        type Change = fn(&mut RoomState) -> Result<(), Reject>;
        let changes: [(&str, Change); 3] = [
            ("move_host", |s| move_host(s, MemberIdx(1))),
            ("transfer", |s| transfer(s, MemberIdx(1))),
            ("promote", |s| promote(s, MemberIdx(1), false, 0, T)),
        ];
        for (how, change) in changes {
            let mut s = room(3);
            go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
            change(&mut s).unwrap();
            assert_eq!((s.host, s.mode_locked), (MemberIdx(1), true), "{how}");
            go(&mut s, 1, Intent::SetMode(ModeKind::Queue)).unwrap();
            assert_eq!(
                go(&mut s, 2, Intent::SetMode(ModeKind::Open)),
                Err(Reject::ModeLocked),
                "{how}"
            );
            // A transfer keeps the old host as a member. The other two drop it.
            let old = if how == "transfer" {
                Reject::ModeLocked
            } else {
                Reject::NotInRoom
            };
            assert_eq!(
                go(&mut s, 0, Intent::SetMode(ModeKind::Open)),
                Err(old),
                "{how}"
            );
            go(&mut s, 1, Intent::SetModeLock(false)).unwrap();
            assert!(!s.mode_locked, "{how}");
        }
    }

    #[test]
    fn leaving_queue_mode_keeps_a_queue_that_plays_in_round_robin() {
        let mut s = room(1);
        publish(&mut s, 0, 255);
        enqueue(&mut s, 0, "t");
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.first_seat(), Some(key(0, 255)));
        mode(&mut s, rr());
        assert_eq!(
            s.first_seat(),
            Some(key(0, 255)),
            "a queue plays on its owner's turn"
        );
        assert_eq!(s.fallback, None);
        go(&mut s, 0, Intent::Skip(0)).unwrap();
        assert_eq!(
            s.first_seat(),
            None,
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

    fn rejoin_listening(s: &mut RoomState, n: u8) {
        let me = Profile::listener(format!("m{n}"), Avatar::default());
        assert_eq!(join(s, peer(n), me, PeerAddr::default()), Ok(MemberIdx(n)));
    }

    #[test]
    fn a_member_that_only_listens_is_never_picked_to_host() {
        let mut s = room(3);
        rejoin_listening(&mut s, 1);
        assert_eq!(succession(&s), [MemberIdx(2)]);
        assert_eq!(move_target(&s), Some(MemberIdx(2)));
        let before = s.clone();
        let heir = Intent::SetHeir(Some(MemberIdx(1)));
        assert_eq!(go(&mut s, 0, heir), Err(Reject::BadHeir));
        assert_eq!(transfer(&mut s, MemberIdx(1)), Err(Reject::BadHeir));
        assert_eq!(move_host(&mut s, MemberIdx(1)), Err(Reject::BadHeir));
        assert_eq!(s, before);
        rejoin_listening(&mut s, 2);
        assert!(succession(&s).is_empty());
        assert_eq!(
            move_target(&s),
            None,
            "only listeners left, so the room ends"
        );
    }

    #[test]
    fn an_heir_who_comes_back_to_listen_is_cleared_and_the_app_brings_them_back_in_line() {
        let mut s = room(3);
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))).unwrap();
        rejoin_listening(&mut s, 2);
        assert_eq!(s.heir, None);
        assert_eq!(succession(&s), [MemberIdx(1)]);
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        assert_eq!(succession(&s), [MemberIdx(1), MemberIdx(2)]);
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))).unwrap();
        assert_eq!(move_target(&s), Some(MemberIdx(2)));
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(u64::MAX);
        tick(&mut s, T);
        assert_eq!(
            s.first_seat(),
            Some(key(3, 0)),
            "member 2 is away, so 3 is next"
        );
        s.members.get_mut(&MemberIdx(1)).unwrap().away_until = Some(u64::MAX);
        tick(&mut s, 2 * T);
        assert_eq!(
            s.first_seat(),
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
        assert_eq!(
            s.first_seat(),
            Some(key(2, 1)),
            "the stage left the old host"
        );
        assert!(s.members.values().all(|m| m.vote.is_none()));
        let titles: Vec<&str> = s.queue.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["guest's"], "the old host's files go with it");
        // The new host holds the host's powers, and its index did not change.
        go(&mut s, 2, Intent::SetMode(ModeKind::Elected)).unwrap();
        let theirs = s.queue[0].id;
        go(&mut s, 2, Intent::RemoveQueued(theirs)).unwrap();
        go(&mut s, 2, Intent::SetModeLock(true)).unwrap();
        assert_eq!(
            go(&mut s, 1, Intent::SetMode(ModeKind::Open)),
            Err(Reject::ModeLocked)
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

    fn over_the_wire(s: &RoomState) -> RoomState {
        use crate::wire::{FrameDecoder, HostMsg, encode_frame};
        let mut dec = FrameDecoder::<HostMsg>::new();
        dec.push(&encode_frame(&HostMsg::State(s.clone())));
        match dec.next_msg() {
            Ok(Some(HostMsg::State(got))) => got,
            other => panic!("a 0.4.0 guest refuses the snapshot: {other:?}"),
        }
    }

    fn shared_room() -> RoomState {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        enqueue(&mut s, 0, "Glass Harbor");
        enqueue(&mut s, 0, "Lumen Drift");
        go(&mut s, 0, Intent::SetHeir(Some(MemberIdx(2)))).unwrap();
        go(&mut s, 2, Intent::Vote(Some(key(0, 0)))).unwrap();
        s
    }

    #[test]
    fn a_transfer_moves_the_room_and_the_old_host_keeps_everything() {
        let before = shared_room();
        let mut s = before.clone();
        transfer(&mut s, MemberIdx(1)).unwrap();
        assert_eq!(
            (s.host, s.term, s.epoch),
            (MemberIdx(1), before.term + 1, before.epoch + 1)
        );
        assert_eq!(s.members, before.members, "nobody leaves, m0 included");
        assert_eq!(s.queue, before.queue, "m0's songs stay queued");
        assert_eq!(s.stage, before.stage, "m0's share keeps the stage");
        assert_eq!(
            s.heir,
            Some(MemberIdx(2)),
            "the heir stays until the host picks"
        );
        assert!(s.former.is_empty(), "m0 is a member, so no former key");
        assert_eq!(over_the_wire(&s), s);
        assert_eq!(
            go(&mut s, 0, Intent::SetModeLock(true)),
            Err(Reject::NotHost),
            "m0 has no host powers left"
        );
        go(&mut s, 1, Intent::SetModeLock(true)).unwrap();
        assert_eq!(
            go(&mut s, 0, Intent::SetMode(ModeKind::Queue)),
            Err(Reject::ModeLocked)
        );
        go(&mut s, 0, Intent::Vote(None)).unwrap();
        go(&mut s, 1, Intent::SetMode(ModeKind::Queue)).unwrap();
    }

    #[test]
    fn a_transfer_to_the_heir_clears_the_heir() {
        let mut s = shared_room();
        transfer(&mut s, MemberIdx(2)).unwrap();
        assert_eq!((s.host, s.heir), (MemberIdx(2), None));
    }

    #[test]
    fn a_transfer_can_go_to_a_member_who_is_not_first_in_line() {
        let mut s = shared_room();
        assert_eq!(move_target(&s), Some(MemberIdx(2)), "m2 is the heir");
        transfer(&mut s, MemberIdx(1)).unwrap();
        assert_eq!(s.host, MemberIdx(1));
        assert_eq!(over_the_wire(&s), s);
    }

    #[test]
    fn a_transfer_needs_another_connected_member() {
        let mut s = shared_room();
        s.members.get_mut(&MemberIdx(2)).unwrap().away_until = Some(1);
        let before = s.clone();
        for to in [0, 2, 9] {
            assert_eq!(
                transfer(&mut s, MemberIdx(to)),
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
        let stage = s.first_seat();
        // The new host's clock started recently; the old host's was at 0 when it set the mode.
        promote(&mut s, MemberIdx(1), false, 500, 30_500).unwrap();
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
        assert_eq!(s.first_seat(), stage);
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
    fn a_new_host_keeps_no_mark_it_did_not_check() {
        let marked = || {
            let mut s = room(3);
            for m in s.members.values_mut() {
                m.verified = true;
            }
            s
        };
        let marks = |s: &RoomState| s.members.values().filter(|m| m.verified).count();
        let mut s = marked();
        promote(&mut s, MemberIdx(1), false, 0, 1_000).unwrap();
        assert_eq!(marks(&s), 0, "the old host's word is gone");
        let mut s = marked();
        promote(&mut s, MemberIdx(1), true, 0, 1_000).unwrap();
        assert!(s.members[&MemberIdx(1)].verified, "its own pass held");
        assert_eq!(marks(&s), 1);
    }

    #[test]
    fn promoting_from_a_state_that_names_another_host_takes_over() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        assert_eq!(
            promote(&mut s, MemberIdx(7), false, 0, 1),
            Err(Reject::NotInRoom)
        );
        promote(&mut s, MemberIdx(1), false, 0, 1_000).unwrap();
        assert_eq!((s.host, s.term), (MemberIdx(1), 1));
        assert!(
            !s.members.contains_key(&MemberIdx(0)),
            "the vanished host is gone"
        );
        assert_eq!(s.first_seat(), None);
    }

    #[test]
    fn a_vanished_hosts_stage_goes_to_nobody_still_away() {
        for k in [ModeKind::Open, ModeKind::Queue] {
            let mut s = room(3);
            publish(&mut s, 0, 1);
            publish(&mut s, 1, 1);
            mode(&mut s, k);
            let mut own = s.clone();
            promote(&mut s, MemberIdx(2), false, 0, 1_000).unwrap();
            assert_eq!(s.first_seat(), None, "{k:?}: m1 has not reconnected");
            join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
            assert_eq!(s.first_seat(), Some(key(1, 1)), "{k:?}: back, and on stage");
            publish(&mut own, 2, 1);
            promote(&mut own, MemberIdx(2), false, 0, 1_000).unwrap();
            assert_eq!(
                own.first_seat(),
                Some(key(2, 1)),
                "{k:?}: the new host's share"
            );
        }
    }

    #[test]
    fn an_elected_stage_stays_when_the_votes_left_point_at_an_away_queue() {
        let mut s = room(4);
        mode(&mut s, ModeKind::Elected);
        publish(&mut s, 1, 0);
        enqueue(&mut s, 1, "b");
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        go(&mut s, 3, Intent::Vote(Some(queue_of(1)))).unwrap();
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        promote(&mut s, MemberIdx(2), false, 0, 1_000).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "m0's vote went with it, and m3's is for the queue of m1, who is away"
        );
    }

    #[test]
    fn a_host_change_remembers_the_old_host_until_it_joins_again() {
        let mut s = room(3);
        move_host(&mut s, MemberIdx(1)).unwrap();
        promote(&mut s, MemberIdx(2), false, 0, 1_000).unwrap();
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
            promote(&mut s, MemberIdx(to), false, 0, 1_000).unwrap();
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
            promote(&mut s, MemberIdx(1), false, 0, 1_000).unwrap();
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
        promote(&mut s, MemberIdx(1), false, 0, 1_000).unwrap();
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

    fn multi_room(n: u8) -> RoomState {
        let mut s = room(n);
        mode(&mut s, ModeKind::Multi);
        s
    }
    fn seats(s: &RoomState) -> Vec<StreamKey> {
        s.stage.iter().map(|t| t.key).collect()
    }
    fn sit(s: &mut RoomState, who: u8, src: u8) {
        if !s.is_published(key(who, src)) {
            publish(s, who, src);
        }
        if !s.on_stage(key(who, src)) {
            go(s, who, Intent::TakeStage(key(who, src))).unwrap();
        }
    }
    fn set_level(s: &mut RoomState, who: u8, k: StreamKey, level: u8) -> Result<(), Reject> {
        go(s, who, Intent::SetSeatLevel { key: k, level })
    }
    fn seated(n: u8) -> RoomState {
        let mut s = room(n + 1);
        for who in 1..=n {
            publish(&mut s, who, 0);
        }
        mode(&mut s, ModeKind::Multi);
        s.stage.clear();
        for who in 1..=n {
            go(&mut s, who, Intent::TakeStage(key(who, 0))).unwrap();
        }
        s
    }

    #[test]
    fn multi_seats_four_in_the_order_they_join_and_a_fifth_finds_it_full() {
        let mut s = room(6);
        for who in 0..6 {
            publish(&mut s, who, 0);
        }
        assert_eq!(seats(&s), [key(0, 0)], "Open staged the first share");
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), [key(0, 0)], "the one seat stays the first seat");
        for who in [3, 1, 4] {
            go(&mut s, who, Intent::TakeStage(key(who, 0))).unwrap();
        }
        assert_eq!(seats(&s), [key(0, 0), key(3, 0), key(1, 0), key(4, 0)]);
        assert_eq!(
            go(&mut s, 2, Intent::TakeStage(key(2, 0))),
            Err(Reject::StageFull)
        );
        assert_eq!(seats(&s).len(), MAX_STAGE);
        assert_eq!(s.first_seat(), Some(key(0, 0)));
    }

    #[test]
    fn multi_a_member_takes_a_seat_only_with_its_own_stream() {
        let mut s = multi_room(3);
        sit(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        assert_eq!(
            go(&mut s, 1, Intent::TakeStage(key(2, 0))),
            Err(Reject::WrongMode),
            "another member's stream"
        );
        assert_eq!(
            go(&mut s, 0, Intent::TakeStage(key(2, 0))),
            Err(Reject::WrongMode),
            "not even the host's pick"
        );
        assert_eq!(
            go(&mut s, 2, Intent::TakeStage(key(2, 7))),
            Err(Reject::UnknownStream(key(2, 7))),
            "an unpublished share"
        );
        assert_eq!(
            go(&mut s, 2, Intent::TakeStage(queue_of(2))),
            Err(Reject::UnknownStream(queue_of(2))),
            "a queue with no track"
        );
        assert_eq!(
            seats(&s),
            [key(1, 0), key(2, 0)],
            "its own share joined on its own"
        );
    }

    #[test]
    fn multi_a_member_with_a_seat_swaps_it_in_place_and_keeps_its_level() {
        let mut s = seated(3);
        publish(&mut s, 2, 5);
        set_level(&mut s, 2, key(2, 0), 40).unwrap();
        set_level(&mut s, 0, key(2, 0), 30).unwrap();
        go(&mut s, 2, Intent::TakeStage(key(2, 5))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), key(2, 5), key(3, 0)]);
        let seat = s.seat_of(MemberIdx(2)).unwrap();
        assert_eq!((seat.level, seat.set_by), (30, Some(MemberIdx(0))));
        let mut again = s.clone();
        go(&mut again, 2, Intent::TakeStage(key(2, 5))).unwrap();
        assert_eq!(again, s, "taking the seat it holds changes nothing");
    }

    #[test]
    fn multi_a_full_stage_still_lets_a_seated_member_swap() {
        let mut s = seated(4);
        publish(&mut s, 4, 1);
        go(&mut s, 4, Intent::TakeStage(key(4, 1))).unwrap();
        assert_eq!(s.stage.len(), 4);
        assert_eq!(s.stage[3].key, key(4, 1));
    }

    #[test]
    fn multi_leave_frees_the_seat_and_later_seats_move_up() {
        let mut s = seated(4);
        go(&mut s, 2, Intent::LeaveStage(key(2, 0))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), key(3, 0), key(4, 0)]);
        assert!(s.is_published(key(2, 0)), "the share goes on");
        assert_eq!(
            go(&mut s, 2, Intent::LeaveStage(key(2, 0))),
            Err(Reject::NotSeated)
        );
        assert_eq!(seats(&s).len(), 3, "nothing fills the freed seat");
        publish(&mut s, 2, 1);
        assert_eq!(
            seats(&s),
            [key(1, 0), key(3, 0), key(4, 0), key(2, 1)],
            "a new share takes it, at the end"
        );
        go(&mut s, 2, Intent::LeaveStage(key(2, 1))).unwrap();
        go(&mut s, 2, Intent::TakeStage(key(2, 0))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), key(3, 0), key(4, 0), key(2, 0)]);
    }

    #[test]
    fn multi_only_the_seats_member_or_the_host_takes_it_off_stage() {
        let mut s = seated(3);
        assert_eq!(
            go(&mut s, 2, Intent::LeaveStage(key(3, 0))),
            Err(Reject::NotYours)
        );
        go(&mut s, 0, Intent::LeaveStage(key(3, 0))).unwrap();
        go(&mut s, 0, Intent::LeaveStage(key(1, 0))).unwrap();
        assert_eq!(seats(&s), [key(2, 0)]);
        let mut open = room(2);
        publish(&mut open, 1, 0);
        assert_eq!(
            go(&mut open, 1, Intent::LeaveStage(key(1, 0))),
            Err(Reject::WrongMode)
        );
        assert_eq!(open.first_seat(), Some(key(1, 0)));
    }

    #[test]
    fn multi_a_new_share_takes_a_free_seat_and_one_already_live_does_not() {
        let mut s = room(4);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), [key(1, 0)], "member 2's live share has no seat");
        go(&mut s, 1, Intent::LeaveStage(key(1, 0))).unwrap();
        assert_eq!(seats(&s), [], "nothing fills the freed seat");
        publish(&mut s, 3, 0);
        assert_eq!(seats(&s), [key(3, 0)], "a new share joins");
        publish(&mut s, 3, 1);
        assert_eq!(seats(&s), [key(3, 0)], "a member holds one seat");
        publish(&mut s, 2, 1);
        assert_eq!(
            seats(&s),
            [key(3, 0), key(2, 1)],
            "member 2's new share joins, its old one still does not"
        );
        publish(&mut s, 0, SourceId::QUEUE.0);
        assert_eq!(
            seats(&s).len(),
            2,
            "the queue source never joins on its own"
        );
    }

    #[test]
    fn multi_a_new_share_finds_a_full_stage_and_stays_off() {
        let mut s = seated(4);
        publish(&mut s, 0, 0);
        assert_eq!(seats(&s).len(), MAX_STAGE);
        assert!(!s.on_stage(key(0, 0)));
    }

    #[test]
    fn multi_a_seat_frees_when_its_stream_goes() {
        let mut s = seated(4);
        go(&mut s, 2, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), key(3, 0), key(4, 0)]);
        leave(&mut s, MemberIdx(3));
        assert_eq!(seats(&s), [key(1, 0), key(4, 0)]);
        assert!(s.stage.len() < MAX_STAGE, "the freed seats are free");
    }

    #[test]
    fn multi_an_away_member_keeps_its_seat_until_its_time_runs_out() {
        let mut s = seated(3);
        away(&mut s, MemberIdx(2), 20_000);
        assert_eq!(seats(&s), [key(1, 0), key(2, 0), key(3, 0)]);
        tick(&mut s, 19_999);
        assert_eq!(seats(&s).len(), 3);
        tick(&mut s, 20_000);
        assert_eq!(seats(&s), [key(1, 0), key(3, 0)]);
        let mut s = seated(3);
        away(&mut s, MemberIdx(2), 20_000);
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        tick(&mut s, 30_000);
        assert_eq!(seats(&s), [key(1, 0), key(2, 0), key(3, 0)]);
    }

    #[test]
    fn multi_a_seated_queue_frees_its_seat_when_the_owner_has_no_track_left() {
        let mut s = multi_room(3);
        sit(&mut s, 1, 0);
        let a = enqueue(&mut s, 2, "a");
        let b = enqueue(&mut s, 2, "b");
        go(&mut s, 2, Intent::TakeStage(queue_of(2))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), queue_of(2)]);
        assert_eq!(s.playing_track(MemberIdx(2)).map(|e| e.id), Some(a));
        end_owner_track(&mut s, 2);
        assert_eq!(s.playing_track(MemberIdx(2)).map(|e| e.id), Some(b));
        assert_eq!(seats(&s), [key(1, 0), queue_of(2)]);
        end_owner_track(&mut s, 2);
        assert_eq!(seats(&s), [key(1, 0)], "the queue ran out");
        assert_eq!(s.playing_track(MemberIdx(2)), None);
        let _ = enqueue(&mut s, 2, "c");
        assert_eq!(
            seats(&s),
            [key(1, 0)],
            "a new track does not take the seat back"
        );
    }

    fn end_owner_track(s: &mut RoomState, who: u8) {
        let e = s.playing_track(MemberIdx(who)).unwrap().clone();
        go(s, who, ended(e.id, e.played)).unwrap();
    }

    #[test]
    fn multi_up_to_four_queues_play_at_once_and_skip_ends_any() {
        let mut s = room(5);
        mode(&mut s, ModeKind::Multi);
        let mut first = Vec::new();
        for who in 1..=4 {
            first.push(enqueue(&mut s, who, "one"));
            let _ = enqueue(&mut s, who, "two");
            go(&mut s, who, Intent::TakeStage(queue_of(who))).unwrap();
        }
        let mut playing: Vec<u32> = s.playing_tracks().map(|e| e.id).collect();
        playing.sort();
        assert_eq!(playing, first);
        for who in 1..=4 {
            assert_eq!(
                s.playing_track(MemberIdx(who)).map(|e| e.owner),
                Some(MemberIdx(who))
            );
        }
        assert_eq!(s.playing_track(MemberIdx(0)), None);

        go(&mut s, 3, Intent::Skip(first[1])).unwrap();
        assert!(s.queue.iter().all(|e| e.id != first[1]));
        assert_eq!(s.playing_tracks().count(), 4);
        assert_eq!(s.playing_track(MemberIdx(2)).unwrap().title, "two");
        let waiting = s
            .queue
            .iter()
            .find(|e| e.owner == MemberIdx(1) && e.title == "two")
            .unwrap()
            .id;
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(waiting)).unwrap();
        assert_eq!(s, before);
    }

    #[test]
    fn multi_a_track_ends_only_at_the_word_of_its_own_member() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Multi);
        for who in 1..=2 {
            let _ = enqueue(&mut s, who, "one");
            let _ = enqueue(&mut s, who, "two");
            go(&mut s, who, Intent::TakeStage(queue_of(who))).unwrap();
        }
        let theirs = s.playing_track(MemberIdx(2)).unwrap().clone();
        let before = s.clone();
        go(&mut s, 1, ended(theirs.id, theirs.played)).unwrap();
        go(&mut s, 0, ended(theirs.id, theirs.played)).unwrap();
        assert_eq!(s, before, "a word from another member ends nothing");
        go(&mut s, 2, ended(theirs.id, theirs.played + 1)).unwrap();
        assert_eq!(s, before, "a stale play ends nothing");
        end_owner_track(&mut s, 2);
        assert_eq!(s.playing_track(MemberIdx(2)).unwrap().title, "two");
        assert_eq!(s.playing_track(MemberIdx(1)).unwrap().title, "one");
    }

    #[test]
    fn multi_a_queue_and_a_live_share_hold_seats_side_by_side_and_the_queue_leaves_with_multi() {
        let mut s = seated(1);
        let _ = enqueue(&mut s, 0, "mine");
        go(&mut s, 0, Intent::TakeStage(queue_of(0))).unwrap();
        assert_eq!(seats(&s), [key(1, 0), queue_of(0)]);
        assert_eq!(s.playing_tracks().count(), 1);
        let plays = s.playing_tracks().next().unwrap();
        assert_eq!(plays.owner, MemberIdx(0));
        mode(&mut s, ModeKind::Open);
        assert_eq!(seats(&s), [key(1, 0)]);
        assert_eq!(s.playing_tracks().count(), 0, "the queue left the stage");
    }

    #[test]
    fn multi_a_seat_starts_at_full_level_and_a_level_is_clamped() {
        let mut s = seated(2);
        assert!(
            s.stage
                .iter()
                .all(|t| (t.level, t.set_by) == (MAX_SEAT_LEVEL, None))
        );
        set_level(&mut s, 1, key(1, 0), 35).unwrap();
        assert_eq!(s.seat(key(1, 0)).unwrap().level, 35);
        set_level(&mut s, 1, key(1, 0), 250).unwrap();
        assert_eq!(s.seat(key(1, 0)).unwrap().level, MAX_SEAT_LEVEL);
        set_level(&mut s, 1, key(1, 0), 0).unwrap();
        assert_eq!(s.seat(key(1, 0)).unwrap().level, 0, "a seat can be silent");
        assert_eq!(
            s.seat(key(2, 0)).unwrap().level,
            MAX_SEAT_LEVEL,
            "others keep theirs"
        );
    }

    #[test]
    fn multi_the_member_sets_its_own_level_and_the_host_any_level_with_its_name() {
        let mut s = seated(2);
        set_level(&mut s, 1, key(1, 0), 60).unwrap();
        assert_eq!(s.seat(key(1, 0)).unwrap().set_by, None);
        set_level(&mut s, 0, key(1, 0), 20).unwrap();
        let seat = s.seat(key(1, 0)).unwrap();
        assert_eq!((seat.level, seat.set_by), (20, Some(MemberIdx(0))));
        set_level(&mut s, 1, key(1, 0), 20).unwrap();
        assert_eq!(
            s.seat(key(1, 0)).unwrap().set_by,
            None,
            "its member set it again"
        );
    }

    #[test]
    fn multi_any_member_sets_any_seat_level_and_the_seat_names_them() {
        let mut s = room(4);
        mode(&mut s, ModeKind::Multi);
        for who in 1..=2 {
            sit(&mut s, who, 0);
        }
        set_level(&mut s, 2, key(1, 0), 30).unwrap();
        let seat = s.seat(key(1, 0)).unwrap();
        assert_eq!(
            (seat.level, seat.set_by),
            (30, Some(MemberIdx(2))),
            "another seat's member"
        );
        set_level(&mut s, 3, key(1, 0), 45).unwrap();
        let seat = s.seat(key(1, 0)).unwrap();
        assert_eq!(
            (seat.level, seat.set_by),
            (45, Some(MemberIdx(3))),
            "a member with no seat, who is not the host"
        );
        set_level(&mut s, 1, key(1, 0), 45).unwrap();
        assert_eq!(
            s.seat(key(1, 0)).unwrap().set_by,
            None,
            "its member set it again"
        );
        assert_eq!(
            go(&mut s, 3, Intent::LeaveStage(key(1, 0))),
            Err(Reject::NotYours),
            "taking a seat off stage stays with its member and the host"
        );
        set_level(&mut s, 3, key(2, 0), 15).unwrap();
        leave(&mut s, MemberIdx(3));
        let seat = s.seat(key(2, 0)).unwrap();
        assert_eq!(
            (seat.level, seat.set_by),
            (15, None),
            "the level stays when the member who set it leaves the room"
        );
        assert_eq!(crate::wire::validate_state(&s), Ok(()));
    }

    #[test]
    fn multi_only_a_seat_in_multi_has_a_level() {
        let mut s = seated(2);
        let before = s.clone();
        assert_eq!(set_level(&mut s, 0, key(0, 0), 10), Err(Reject::NotSeated));
        assert_eq!(set_level(&mut s, 1, key(1, 9), 10), Err(Reject::NotSeated));
        assert_eq!(s, before);
        let mut open = room(2);
        publish(&mut open, 1, 0);
        assert_eq!(
            set_level(&mut open, 1, key(1, 0), 10),
            Err(Reject::WrongMode)
        );
        for k in [ModeKind::Elected, rr(), ModeKind::Queue] {
            mode(&mut open, k);
            assert_eq!(
                set_level(&mut open, 0, key(1, 0), 10),
                Err(Reject::WrongMode),
                "{k:?}"
            );
        }
    }

    #[test]
    fn multi_a_leave_drops_the_level_and_a_new_seat_starts_at_full() {
        let mut s = seated(2);
        set_level(&mut s, 1, key(1, 0), 10).unwrap();
        go(&mut s, 1, Intent::LeaveStage(key(1, 0))).unwrap();
        go(&mut s, 1, Intent::TakeStage(key(1, 0))).unwrap();
        assert_eq!(s.seat(key(1, 0)).unwrap().level, MAX_SEAT_LEVEL);
    }

    #[test]
    fn multi_leaving_multi_keeps_the_first_seat_at_full_level() {
        for k in [ModeKind::Open, ModeKind::Elected, rr(), ModeKind::Queue] {
            let mut s = seated(3);
            set_level(&mut s, 1, key(1, 0), 10).unwrap();
            set_level(&mut s, 0, key(1, 0), 20).unwrap();
            mode(&mut s, k);
            assert_eq!(seats(&s), [key(1, 0)], "{k:?}");
            let seat = s.stage[0];
            assert_eq!((seat.level, seat.set_by), (MAX_SEAT_LEVEL, None), "{k:?}");
        }
    }

    #[test]
    fn multi_a_level_the_host_set_forgets_the_host_when_it_leaves() {
        let mut s = seated(2);
        set_level(&mut s, 0, key(2, 0), 20).unwrap();
        move_host(&mut s, MemberIdx(1)).unwrap();
        let seat = s.seat(key(2, 0)).unwrap();
        assert_eq!((seat.level, seat.set_by), (20, None));
        assert_eq!(crate::wire::validate_state(&s), Ok(()));
    }

    #[test]
    fn multi_into_multi_the_stage_stays_as_the_first_seat() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), [key(1, 0)]);

        let mut s = room(3);
        publish(&mut s, 1, 0);
        mode(&mut s, ModeKind::Elected);
        go(&mut s, 2, Intent::Vote(Some(key(1, 0)))).unwrap();
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), [key(1, 0)], "from Elected");

        let mut s = room(3);
        publish(&mut s, 2, 0);
        mode(&mut s, rr());
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), [key(2, 0)], "from Round robin");
        assert_eq!(s.mode, Mode::Multi);

        let mut s = room(3);
        mode(&mut s, ModeKind::Multi);
        assert_eq!(seats(&s), []);
        let mut s = room(3);
        let _ = enqueue(&mut s, 1, "song");
        publish(&mut s, 1, SourceId::QUEUE.0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        mode(&mut s, ModeKind::Multi);
        assert_eq!(
            seats(&s),
            [queue_of(1)],
            "from Queue the playing queue plays on"
        );
        assert_eq!(
            s.playing_track(MemberIdx(1)).map(|e| e.title.as_str()),
            Some("song")
        );
    }

    #[test]
    fn multi_a_claimable_open_stage_is_not_claimable_in_multi() {
        let mut s = room(2);
        let _ = enqueue(&mut s, 1, "song");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        end_owner_track(&mut s, 1);
        assert!(s.claimable);
        mode(&mut s, ModeKind::Multi);
        assert!(!s.claimable);
        assert_eq!(seats(&s), []);
        mode(&mut s, ModeKind::Open);
        assert!(!s.claimable && s.stage.is_empty());
    }

    #[test]
    fn multi_leaving_multi_runs_the_new_modes_rules_from_the_first_seat() {
        let mut s = seated(3);
        mode(&mut s, ModeKind::Open);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        let mut s = seated(3);
        mode(&mut s, ModeKind::Elected);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        go(&mut s, 2, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        let mut s = seated(3);
        mode(&mut s, rr());
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        let mut s = seated(3);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(
            (s.first_seat(), s.fallback),
            (Some(key(1, 0)), Some(key(1, 0)))
        );
        let mut s = seated(3);
        let _ = enqueue(&mut s, 3, "song");
        publish(&mut s, 3, SourceId::QUEUE.0);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.first_seat(), Some(queue_of(3)));
        assert_eq!(s.fallback, Some(key(1, 0)));
    }

    #[test]
    fn multi_a_first_seat_that_is_a_queue_stays_in_open_and_plays_its_turn_in_round_robin() {
        let mut s = room(3);
        publish(&mut s, 2, 0);
        mode(&mut s, ModeKind::Multi);
        let _ = enqueue(&mut s, 1, "song");
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        go(&mut s, 2, Intent::TakeStage(key(2, 0))).unwrap();
        assert_eq!(seats(&s), [key(2, 0), queue_of(1)]);
        let mut open = s.clone();
        mode(&mut open, ModeKind::Open);
        assert_eq!(seats(&open), [key(2, 0)]);
        let mut first_queue = s.clone();
        go(&mut first_queue, 2, Intent::LeaveStage(key(2, 0))).unwrap();
        assert_eq!(seats(&first_queue), [queue_of(1)]);
        mode(&mut first_queue, rr());
        assert_eq!(
            first_queue.first_seat(),
            Some(queue_of(1)),
            "ada has nothing to play, so bo's queue plays the first turn"
        );
    }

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
            s.first_seat(),
            Some(queue_of(2)),
            "it holds the stage before it starts"
        );
        let track = s.playing_tracks().next().map(|e| e.owner);
        assert_eq!(
            track,
            Some(MemberIdx(2)),
            "its owner's app plays its first song"
        );
        publish(&mut s, 2, SourceId::QUEUE.0);
        assert_eq!(s.first_seat(), Some(queue_of(2)));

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
        assert_eq!(s.first_seat(), Some(queue_of(2)));

        publish(&mut s, 2, SourceId::QUEUE.0);
        let e = s.playing_tracks().next().unwrap().clone();
        go(&mut s, 2, ended(e.id, e.played)).unwrap();
        assert_eq!(
            s.first_seat(),
            Some(queue_of(3)),
            "the second most voted plays next"
        );

        let e = s.playing_tracks().next().unwrap().clone();
        go(&mut s, 3, Intent::RemoveQueued(e.id)).unwrap();
        assert_eq!(s.first_seat(), Some(third), "and then the third");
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
        let a = s.playing_tracks().next().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(a)).unwrap();
        assert_eq!(
            s.first_seat(),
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
        let a = s.playing_tracks().next().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(a)).unwrap();
        assert_eq!(s.first_seat(), Some(key(0, 0)));

        enqueue(&mut s, 2, "c");
        assert_eq!(s.first_seat(), Some(queue_of(2)), "its two votes win again");
        assert_eq!(
            s.playing_tracks().next().map(|e| e.title.as_str()),
            Some("c")
        );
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
        assert_ne!(
            s.first_seat(),
            Some(queue_of(2)),
            "an away owner cannot start it"
        );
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
        let before = s.first_seat();
        votes(&mut s, &[(0, queue_of(2)), (1, queue_of(2))]);
        let wait = StartWait::after_move(&s, Some(MemberIdx(1)), before, 0).unwrap();
        assert_eq!(wait.key, queue_of(2));
        assert_eq!(check_start(&mut s, wait, wait.due_ms - 1), Start::Waits);

        assert_eq!(check_start(&mut s, wait, wait.due_ms), Start::Late);
        assert_eq!(s.first_seat(), Some(key(0, 0)), "the next most voted plays");
        assert_eq!((vote_of(&s, 0), vote_of(&s, 1)), (None, None));
    }

    #[derive(Debug, Clone)]
    enum Op {
        Join(u8, String),
        Leave(u8),
        Apply(u8, Intent),
        Tick,
        MoveHost(u8),
        Transfer(u8),
        Promote(u8),
        Away(u8),
        TakeQueue(u8, u8),
        VoteQueue(u8, u8),
        CheckStart,
        /// The owner of the current track ends its play.
        EndCurrent,
        SongOver(Over),
        Stalled,
        TakeShare(u8),
        OnSeat {
            member: u8,
            pick: u8,
            level: Option<u8>,
        },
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
                Just(ModeKind::Multi),
                Just(ModeKind::Multi),
                (9_000u64..20_000).prop_map(|turn_ms| ModeKind::RoundRobin { turn_ms }),
            ]
            .prop_map(Intent::SetMode),
            arb_key().prop_map(Intent::TakeStage),
            arb_key().prop_map(Intent::LeaveStage),
            (arb_key(), 0u8..=MAX_SEAT_LEVEL + 20)
                .prop_map(|(key, level)| Intent::SetSeatLevel { key, level }),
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
            (0u32..6, 0u32..6).prop_map(|(id, to)| Intent::MoveQueued { id, to }),
            any::<bool>().prop_map(Intent::SetModeLock),
        ]
    }

    fn arb_op() -> impl Strategy<Value = (u64, Op)> {
        let op = prop_oneof![
            (0u8..20, "[a-z]{0,3}").prop_map(|(p, n)| Op::Join(p, n)),
            (0u8..5).prop_map(Op::Leave),
            (0u8..5, arb_intent()).prop_map(|(m, i)| Op::Apply(m, i)),
            Just(Op::Tick),
            (0u8..5).prop_map(Op::MoveHost),
            (0u8..5).prop_map(Op::Transfer),
            (0u8..5).prop_map(Op::Promote),
            (0u8..5).prop_map(Op::Away),
            (0u8..5, 0u8..5).prop_map(|(by, m)| Op::TakeQueue(by, m)),
            (0u8..5, 0u8..5).prop_map(|(by, m)| Op::VoteQueue(by, m)),
            Just(Op::CheckStart),
            Just(Op::EndCurrent),
            prop_oneof![Just(Over::Ended), Just(Over::Skipped), Just(Over::Limit)]
                .prop_map(Op::SongOver),
            Just(Op::Stalled),
            (0u8..5).prop_map(Op::TakeShare),
            (
                0u8..5,
                0u8..4,
                proptest::option::of(0u8..=MAX_SEAT_LEVEL + 20)
            )
                .prop_map(|(m, p, l)| Op::OnSeat {
                    member: m,
                    pick: p,
                    level: l,
                }),
        ];
        (0u64..12_000, op)
    }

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
            2 => (0u8..4, 0u32..8, 0u32..8).prop_map(|(m, id, to)| Op::Apply(m, Intent::MoveQueued { id, to })),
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
            1 => (0u8..4).prop_map(Op::Transfer),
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

    fn arb_ops() -> impl Strategy<Value = Vec<(u64, Op)>> {
        prop_oneof![
            proptest::collection::vec(arb_op(), 1..120),
            arb_round_robin_ops(),
        ]
    }

    fn seat_rules(
        before: &RoomState,
        s: &RoomState,
        claimer: bool,
        sets_level: bool,
    ) -> Result<(), TestCaseError> {
        let turn = |k: StreamKey| {
            matches!(
                s.mode,
                Mode::Open | Mode::Elected | Mode::Multi | Mode::RoundRobin { .. }
            ) && k.source == SourceId::QUEUE
                && s.has_queued(k.member)
        };
        prop_assert!(s.stage.iter().all(|t| s.is_published(t.key) || turn(t.key)));
        let cap = if s.mode == Mode::Multi { MAX_STAGE } else { 1 };
        prop_assert!(s.stage.len() <= cap);
        let seated: std::collections::BTreeSet<MemberIdx> =
            s.stage.iter().map(|t| t.key.member).collect();
        prop_assert_eq!(seated.len(), s.stage.len(), "one seat per member");
        prop_assert!(s.stage.iter().all(|t| t.level <= MAX_SEAT_LEVEL));
        if s.mode != Mode::Multi {
            prop_assert!(
                s.stage
                    .iter()
                    .all(|t| t.level == MAX_SEAT_LEVEL && t.set_by.is_none())
            );
        }
        if s.mode == Mode::Multi {
            prop_assert!(!s.claimable);
            if before.mode == Mode::Multi {
                let kept: Vec<StreamKey> = s
                    .stage
                    .iter()
                    .map(|t| t.key)
                    .filter(|k| before.on_stage(*k))
                    .collect();
                let was: Vec<StreamKey> = before
                    .stage
                    .iter()
                    .map(|t| t.key)
                    .filter(|k| s.on_stage(*k))
                    .collect();
                prop_assert_eq!(kept, was, "seats keep their order");
                prop_assert!(
                    claimer || s.stage.iter().all(|t| before.on_stage(t.key)),
                    "a seat filled by itself"
                );
                for t in &s.stage {
                    if let Some(b) = before
                        .seat(t.key)
                        .filter(|b| b.level != t.level || b.set_by != t.set_by)
                    {
                        prop_assert!(
                            sets_level || b.set_by.is_some_and(|h| !s.members.contains_key(&h)),
                            "a level changed by itself"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn fills_seat(op: &Op) -> bool {
        matches!(
            op,
            Op::Apply(_, Intent::TakeStage(_) | Intent::Publish(..))
                | Op::TakeQueue(..)
                | Op::TakeShare(_)
        )
    }

    fn sets_level(op: &Op) -> bool {
        matches!(
            op,
            Op::Apply(_, Intent::SetSeatLevel { .. }) | Op::OnSeat { level: Some(_), .. }
        )
    }

    fn step(s: &mut RoomState, now: u64, op: Op) -> bool {
        let playing = s.playing_tracks().next().cloned();
        match op {
            Op::Join(p, n) => join(s, peer(p), n.into(), PeerAddr::default()).is_ok(),
            Op::Leave(m) => {
                leave(s, MemberIdx(m));
                true
            }
            Op::Apply(m, i) => apply(s, MemberIdx(m), i, now).is_ok(),
            Op::Tick => {
                tick(s, now);
                true
            }
            Op::TakeQueue(by, m) => apply(
                s,
                MemberIdx(by),
                Intent::TakeStage(key(m, SourceId::QUEUE.0)),
                now,
            )
            .is_ok(),
            Op::VoteQueue(by, m) => apply(
                s,
                MemberIdx(by),
                Intent::Vote(Some(key(m, SourceId::QUEUE.0))),
                now,
            )
            .is_ok(),
            Op::CheckStart => true,
            Op::EndCurrent => match playing {
                Some(e) => apply(
                    s,
                    e.owner,
                    Intent::TrackEnded {
                        id: e.id,
                        play: e.played,
                    },
                    now,
                )
                .is_ok(),
                None => true,
            },
            Op::TakeShare(m) => apply(s, MemberIdx(m), Intent::TakeStage(key(m, 0)), now).is_ok(),
            Op::OnSeat {
                member: m,
                pick,
                level,
            } => match s
                .stage
                .get(usize::from(pick) % s.stage.len().max(1))
                .map(|t| t.key)
            {
                Some(key) => {
                    let intent = level.map_or(Intent::LeaveStage(key), |level| {
                        Intent::SetSeatLevel { key, level }
                    });
                    apply(s, MemberIdx(m), intent, now).is_ok()
                }
                None => true,
            },
            Op::MoveHost(m) => move_host(s, MemberIdx(m)).is_ok(),
            Op::Transfer(m) => transfer(s, MemberIdx(m)).is_ok(),
            Op::Promote(m) => promote(s, MemberIdx(m), false, now, now + 5_000).is_ok(),
            Op::Away(m) => {
                away(s, MemberIdx(m), now + 5_000);
                true
            }
            Op::SongOver(how) => {
                if let Some(k) = s.first_seat() {
                    song_over(s, k, how, now);
                }
                true
            }
            Op::Stalled => {
                if let Some(k) = s.first_seat() {
                    stalled(s, k, now);
                }
                true
            }
        }
    }

    /// Checks what each link before `/27` decodes, by the rules of the build at its far end. Below
    /// `/26` the link sends each receiver 0.4.0's layout (`wire/v20.rs`), where Multi shows as Open,
    /// and 0.4.0 and the `/21` to `/23` builds check it by `old_rules`, as `/24` and `/25` do
    /// outside Elected, which they widened. `/26` reads this layout, and outside Multi and Elected
    /// its rules are `old_rules` too.
    pub(super) fn links_decode(s: &RoomState) -> Result<(), String> {
        use crate::wire::{Version, old_rules, spoken, state_for, v20::RoomState20};
        let elected_part = s.mode == Mode::Elected
            || s.members
                .values()
                .any(|m| m.vote.is_some_and(|k| !s.is_published(k)));
        for v in spoken(..Version::V26) {
            if v >= Version::V24 && elected_part {
                continue;
            }
            let old = state_for(s, v);
            for receiver in old.members.keys().copied().map(Some).chain([None]) {
                let shown = RoomState20::of(&old, receiver).into_state();
                old_rules::validate_state(&shown)
                    .map_err(|e| format!("{v:?} to {receiver:?}: {e:?}"))?;
            }
        }
        if s.mode != Mode::Multi && !elected_part {
            old_rules::validate_state(&state_for(s, Version::V26))
                .map_err(|e| format!("V26: {e:?}"))?;
        }
        Ok(())
    }

    fn shown_to_0_4_0(s: &RoomState) -> Result<(), TestCaseError> {
        use crate::wire::v20::{RoomState20, validate_state_0_4_0};
        let s = crate::wire::state_for(s, crate::wire::Version::V20);
        for receiver in s.members.keys().copied().map(Some).chain([None]) {
            let shown = RoomState20::of(&s, receiver);
            prop_assert_eq!(validate_state_0_4_0(&shown), Ok(()), "{:?}", receiver);
            prop_assert_eq!(crate::wire::validate_state(&shown.into_state()), Ok(()));
        }
        Ok(())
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
                    Op::Apply(m, Intent::TrackEnded { id, play }) => before
                        .playing_track(MemberIdx(*m))
                        .filter(|e| e.id == *id && e.played == *play)
                        .cloned(),
                    Op::EndCurrent => before.playing_tracks().next().cloned(),
                    _ => None,
                };
                let claimer = fills_seat(&op);
                let sets_level = sets_level(&op);
                let mover = match &op {
                    Op::Apply(m, _)
                    | Op::TakeQueue(m, _)
                    | Op::VoteQueue(m, _)
                    | Op::TakeShare(m)
                    | Op::OnSeat { member: m, .. } => Some(MemberIdx(*m)),
                    _ => None,
                };
                let moved = match &op {
                    Op::Apply(m, i @ Intent::MoveQueued { .. }) => Some((MemberIdx(*m), i.clone())),
                    _ => None,
                };
                let marked_away = matches!(&op, Op::Away(_));
                let mode_ask = match &op {
                    Op::Apply(m, Intent::SetMode(_) | Intent::SetTurns { .. }) => {
                        Some(MemberIdx(*m))
                    }
                    _ => None,
                };
                let locker = match &op {
                    Op::Apply(m, Intent::SetModeLock(_)) => Some(MemberIdx(*m)),
                    _ => None,
                };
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
                    Op::CheckStart => {
                        start = wait.map(|w| check_start(&mut s, w, now));
                        true
                    }
                    op => step(&mut s, now, op),
                };
                let mut same = s.clone();
                same.epoch = before.epoch;
                let changed = same != before;
                prop_assert_eq!(s.epoch, before.epoch + u64::from(changed));
                if !ok {
                    prop_assert!(!changed, "a rejection must not change state");
                }
                if let (true, Some((who, Intent::MoveQueued { id, to }))) = (ok, &moved) {
                    let multiset = |s: &RoomState| {
                        let mut v = ids(s);
                        v.sort_unstable();
                        v
                    };
                    let playing = |s: &RoomState| s.playing_tracks().map(|e| e.id).collect::<Vec<_>>();
                    prop_assert_eq!(multiset(&s), multiset(&before), "a move adds and drops nothing");
                    let mut clock_only = before.clone();
                    let own = before.members[who].avatar;
                    apply(&mut clock_only, *who, Intent::SetAvatar(own), now).unwrap();
                    prop_assert_eq!(playing(&s), playing(&clock_only), "a move changes what plays");
                    let owner = |s: &RoomState, id: &u32| s.queue.iter().find(|e| e.id == *id).map(|e| e.owner);
                    if owner(&before, id) == owner(&before, to) {
                        let owners = |s: &RoomState| s.queue.iter().map(|e| e.owner).collect::<Vec<_>>();
                        prop_assert_eq!(owners(&s), owners(&before), "a move between one owner's entries keeps every place's owner");
                    }
                }
                if let (true, Some(who)) = (ok && before.mode_locked, mode_ask) {
                    prop_assert_eq!(who, before.host, "a locked mode takes only the host");
                }
                if s.mode_locked != before.mode_locked {
                    prop_assert_eq!(locker, Some(before.host), "only the host turns the lock");
                }
                // `mode_by` names a member, the same one as long as the name stays.
                prop_assert!(s.mode_by.is_none_or(|m| s.members.contains_key(&m)));
                if s.mode_by != before.mode_by {
                    match s.mode_by {
                        Some(m) => prop_assert!(ok && mode_ask == Some(m), "only its changer is named"),
                        None => prop_assert!(before.mode_by.is_some_and(|m| !s.members.contains_key(&m))),
                    }
                } else if let Some(m) = s.mode_by {
                    let peer = |s: &RoomState| s.members.get(&m).map(|m| m.peer);
                    prop_assert_eq!(peer(&s), peer(&before));
                }
                seat_rules(&before, &s, claimer, sets_level)?;
                prop_assert!(!(ok && owner_away), "a queue whose owner is away took the stage");
                match (start, wait) {
                    (Some(Start::Waits), Some(w)) => {
                        prop_assert!(now < w.due_ms && s.first_seat() == Some(w.key));
                    }
                    (Some(Start::Late), Some(w)) => {
                        prop_assert!(now >= w.due_ms);
                        prop_assert!(s.turns.is_some() || s.first_seat() != Some(w.key), "the stage left the queue");
                        let back = w.before.filter(|b| s.is_published(*b) && s.can_seat(*b));
                        if s.mode == Mode::Open {
                            if let Some(b) = back {
                                prop_assert_eq!(s.first_seat(), Some(b), "and went back to what held it, which still plays");
                            } else {
                                prop_assert!(s.first_seat().is_none() && s.claimable, "else the stage is free");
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
                if s.first_seat() != before.first_seat() {
                    wait = StartWait::after_move(&s, mover.filter(|_| ok), before.first_seat(), now);
                }
                // A free stage to claim is Open's and empty. Only a member fills it, by taking the
                // stage or starting a share, and a queue that ran out leaves it free.
                prop_assert!(!s.claimable || (s.mode == Mode::Open && s.first_seat().is_none()));
                if s.mode == Mode::Open {
                    if s.first_seat().is_none() && !s.claimable {
                        prop_assert_eq!(first_live_share(&s), None, "an empty stage that is not free fills");
                    }
                    if before.claimable && s.first_seat().is_some() {
                        prop_assert!(claimer, "a free stage filled by itself");
                    }
                    let late = start == Some(Start::Late);
                    if before.mode == Mode::Open && before.first_seat().is_some_and(|k| k.source == SourceId::QUEUE) && s.first_seat().is_none() && !late {
                        prop_assert!(s.claimable, "a queue that ran out left a stage that fills");
                    }
                }
                if matches!(s.mode, Mode::Open | Mode::Elected | Mode::RoundRobin { .. }) {
                    prop_assert_eq!(s.playing_tracks().next().is_some(), s.first_seat().is_some_and(|k| k.source == SourceId::QUEUE));
                }
                prop_assert_eq!(s.turns.is_some(), matches!(s.mode, Mode::RoundRobin { .. }));
                if let (Mode::RoundRobin { turn_ms, next_at_ms }, Some(t)) = (s.mode, &s.turns) {
                    let (limit, deadline) = match (t.turn_ms(), t.deadline_ms()) {
                        (Some(limit), Some(at)) => (limit, at),
                        _ => (round_robin::idle_turn_ms(&t.rule), u64::MAX),
                    };
                    prop_assert_eq!((turn_ms, next_at_ms), (limit.clamp(MIN_TURN_MS, MAX_TURN_MS), deadline));
                    prop_assert_eq!(t.check(&member_ids(&s)), Ok(()));
                    prop_assert_eq!(s.first_seat().map(|k| k.member), t.on_stage(), "the stage follows the turn");
                    prop_assert!(t.on_stage().is_none_or(|m| turn_share(&s, m).is_some()));
                }
                // The fallback is a published live share, held only in Queue mode, and it is the
                // stage whenever a live share holds the stage there.
                prop_assert!(s.fallback.is_none_or(|k| s.is_published(k) && k.source != SourceId::QUEUE));
                if s.mode != Mode::Queue {
                    prop_assert_eq!(s.fallback, None);
                } else {
                    if let Some(k) = s.first_seat().filter(|k| k.source != SourceId::QUEUE) {
                        prop_assert_eq!(s.fallback, Some(k));
                    }
                    // With an empty queue, a live share holds the stage whenever a connected
                    // member shares one: the room hears it while nobody queues.
                    let shared = s.members.values().any(|m| {
                        !m.is_away() && m.sources.keys().any(|id| *id != SourceId::QUEUE)
                    });
                    if s.queue.is_empty() && shared {
                        prop_assert!(s.first_seat().is_some_and(|k| k.source != SourceId::QUEUE), "empty queue, empty stage");
                    }
                }
                for m in s.members.values() {
                    prop_assert!(m.vote.is_none_or(|k| s.is_published(k) || (k.source == SourceId::QUEUE && s.members.contains_key(&k.member))));
                }
                if s.mode == Mode::Elected && !marked_away {
                    let votes = |k| s.members.values().filter(|m| m.vote == Some(k)).count();
                    let counted = s.members.values().filter_map(|m| m.vote).filter(|k| s.can_win(*k));
                    if let Some(top) = counted.map(votes).max() {
                        prop_assert_eq!(s.first_seat().map(votes), Some(top), "stage is a plurality leader");
                        prop_assert!(s.first_seat().is_some_and(|k| s.can_win(k)), "and it can win");
                    }
                }
                prop_assert!(s.members.len() <= MAX_MEMBERS);
                // A guest takes every state the reducer makes. A guest before `/24` takes the view
                // its link gets: 0.4.0 and the `/21` to `/23` builds refuse a vote for an unpublished
                // stream, and a stage on one unless it is an Open queue with a track.
                if !s.members.is_empty() {
                    prop_assert_eq!(crate::wire::validate_state(&s), Ok(()));
                    shown_to_0_4_0(&s)?;
                    for v in [crate::wire::Version::V20, crate::wire::Version::V21, crate::wire::Version::V22, crate::wire::Version::V23] {
                        let old = crate::wire::state_for(&s, v);
                        prop_assert!(old.members.values().all(|m| m.vote.is_none_or(|k| old.is_published(k))));
                        let queue_turn = |k: StreamKey| matches!(old.mode, Mode::Open | Mode::Multi) && k.source == SourceId::QUEUE && old.has_queued(k.member);
                        prop_assert!(old.stage.iter().all(|t| old.is_published(t.key) || queue_turn(t.key)));
                        prop_assert_eq!(crate::wire::validate_state(&old), Ok(()));
                    }
                    prop_assert_eq!(links_decode(&s), Ok(()));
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

    fn arb_seat_op() -> impl Strategy<Value = (u64, Op)> {
        let m = 0u8..5;
        let src = prop_oneof![0u8..2, Just(255u8)].prop_map(SourceId);
        let op = prop_oneof![
            4 => m.clone().prop_map(Op::TakeShare),
            4 => (m.clone(), 0u8..4, proptest::option::of(0u8..=MAX_SEAT_LEVEL + 20)).prop_map(|(m, p, l)| Op::OnSeat {
                    member: m,
                    pick: p,
                    level: l,
                }),
            2 => (m.clone(), prop_oneof![Just(ModeKind::Multi), Just(ModeKind::Open), Just(ModeKind::Queue), Just(ModeKind::Elected)])
                .prop_map(|(m, k)| Op::Apply(m, Intent::SetMode(k))),
            2 => (m.clone(), src.clone()).prop_map(|(m, s)| Op::Apply(m, Intent::Publish(s, info("x")))),
            2 => (m.clone(), src).prop_map(|(m, s)| Op::Apply(m, Intent::Unpublish(s))),
            2 => m.clone().prop_map(|m| Op::Apply(m, Intent::Enqueue { title: "t".into(), duration_ms: None })),
            2 => m.clone().prop_map(|m| Op::TakeQueue(m, m)),
            2 => Just(Op::EndCurrent),
            1 => (m.clone(), 0u32..6).prop_map(|(m, id)| Op::Apply(m, Intent::Skip(id))),
            1 => (1u8..5).prop_map(Op::Leave),
            1 => (1u8..5).prop_map(Op::Away),
            1 => Just(Op::Tick),
            1 => (1u8..5).prop_map(Op::MoveHost),
            1 => m.prop_map(Op::Promote),
        ];
        (0u64..12_000, op)
    }

    proptest! {
        #[test]
        fn seats_keep_their_rules_through_every_step(ops in proptest::collection::vec(arb_seat_op(), 1..100)) {
            let mut s = room(5);
            for who in 0..5 {
                publish(&mut s, who, 0);
            }
            mode(&mut s, ModeKind::Multi);
            let mut now = 0;
            for (dt, op) in ops {
                now += dt;
                let before = s.clone();
                let (claimer, sets) = (fills_seat(&op), sets_level(&op));
                let ok = step(&mut s, now, op);
                let mut same = s.clone();
                same.epoch = before.epoch;
                if !ok {
                    prop_assert!(same == before, "a rejection must not change state");
                }
                seat_rules(&before, &s, claimer, sets)?;
                if !s.members.is_empty() {
                    prop_assert_eq!(crate::wire::validate_state(&s), Ok(()));
                    shown_to_0_4_0(&s)?;
                }
            }
        }
    }

    proptest! {
        #[test]
        fn a_transfer_is_a_graceful_leave_plus_the_old_host(
            ops in proptest::collection::vec(arb_op(), 1..80),
            pick in any::<prop::sample::Index>(),
        ) {
            let mut s = RoomState::default();
            let mut now = 0;
            for (dt, op) in ops {
                now += dt;
                step(&mut s, now, op);
            }
            let old = s.host;
            let targets: Vec<MemberIdx> = s
                .members
                .iter()
                .filter(|(i, m)| **i != old && !m.is_away())
                .map(|(i, _)| *i)
                .collect();
            prop_assume!(!targets.is_empty());
            let to = targets[pick.index(targets.len())];

            let mut moved = s.clone();
            move_host(&mut moved, to).unwrap();
            let mut transferred = s.clone();
            transfer(&mut transferred, to).unwrap();

            prop_assert_eq!(&transferred.members[&old], &s.members[&old], "the old host keeps everything");
            // Round robin's turns travel in `HostMsg::Turns`, and a guest keeps them beside the
            // state.
            let mut got = over_the_wire(&transferred);
            got.keep_turns_of(&transferred, now);
            prop_assert_eq!(got, transferred.clone());

            let mut without_old = transferred.clone();
            leave(&mut without_old, old);
            without_old.epoch = moved.epoch;
            without_old.former = moved.former.clone();
            prop_assert_eq!(without_old, moved);
        }
    }
}

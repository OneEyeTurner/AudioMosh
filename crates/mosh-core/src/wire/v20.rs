//! The room as AudioMosh 0.4.0 lays it out on `audiomosh/20`, and the builds since it on
//! `audiomosh/21` and `audiomosh/22`, which added only `Progress` at the end of `HostMsg` and new
//! chatter lines.
//!
//! Both read one stream on stage and four modes. [`RoomState20`] and [`Mode20`] are 0.4.0's
//! `RoomState` and `Mode` field for field, in its order, and [`HostMsg20`] is the start of its
//! `HostMsg` that carries them. `Member` is [`Member30`], and nothing else in the protocol changed
//! under them: `QueueEntry`, `Reject` and every later `HostMsg` variant keep their bytes, and a
//! `Reject` this build added is mapped to one 0.4.0 knows. Everything else about the old
//! shapes lives here, so the engine hands [`Message`](super::Message) a [`Peer`](super::Peer) and
//! never branches on a version.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::v30::{Member30, into_members, members_of};
use super::{HostMsg, WireError, from_body, to_body};
#[cfg(test)]
use crate::ids::SourceId;
use crate::ids::{MemberIdx, PeerId, RoomId, StreamKey};
use crate::room::{Mode, QueueEntry, Reject, RoomState, Seat};

/// 0.4.0's `Mode`: no Multi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode20 {
    Open,
    Elected,
    RoundRobin { turn_ms: u64, next_at_ms: u64 },
    Queue,
}

/// 0.4.0's `RoomState`: `stage` is one stream, and no seat has a level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomState20 {
    pub id: RoomId,
    pub epoch: u64,
    pub term: u64,
    pub host: MemberIdx,
    pub heir: Option<MemberIdx>,
    pub members: BTreeMap<MemberIdx, Member30>,
    pub mode: Mode20,
    pub stage: Option<StreamKey>,
    pub fallback: Option<StreamKey>,
    pub claimable: bool,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
    pub next_join: u64,
    pub former: Vec<PeerId>,
}

/// The start of 0.4.0's `HostMsg`: its two room messages, which are its first two variants.
/// Every later variant has the bytes `HostMsg` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMsg20 {
    Welcome { you: MemberIdx, state: RoomState20 },
    State(RoomState20),
}

impl Mode20 {
    fn of(mode: Mode) -> Mode20 {
        match mode {
            Mode::Open | Mode::Multi => Mode20::Open,
            Mode::Elected => Mode20::Elected,
            Mode::RoundRobin {
                turn_ms,
                next_at_ms,
            } => Mode20::RoundRobin {
                turn_ms,
                next_at_ms,
            },
            Mode::Queue => Mode20::Queue,
        }
    }

    fn into_mode(self) -> Mode {
        match self {
            Mode20::Open => Mode::Open,
            Mode20::Elected => Mode::Elected,
            Mode20::RoundRobin {
                turn_ms,
                next_at_ms,
            } => Mode::RoundRobin {
                turn_ms,
                next_at_ms,
            },
            Mode20::Queue => Mode::Queue,
        }
    }
}

impl RoomState20 {
    /// How 0.4.0 sees `state` when `receiver` reads it. The one stage is the receiver's own seat,
    /// else the first, so a 0.4.0 member's own share is the one its keys and hand-off follow.
    /// Seat levels are left out. `claimable` and `fallback` are what Open shows: an Open room
    /// claims only with no seat, and a Multi room never does. A member's `loves_current` stays on
    /// only for that one stage's play ([`Member::loves_seat`]), so 0.4.0 shows no fan of another
    /// seat's song as a fan of its own.
    pub fn of(state: &RoomState, receiver: Option<MemberIdx>) -> RoomState20 {
        let stage = receiver
            .and_then(|m| state.seat_of(m))
            .map(|s| s.key)
            .or_else(|| state.first_seat());
        let mut members = state.members.clone();
        for m in members.values_mut() {
            m.loves_current &= m.loves_seat.is_none_or(|k| Some(k) == stage);
        }
        RoomState20 {
            id: state.id,
            epoch: state.epoch,
            term: state.term,
            host: state.host,
            heir: state.heir,
            members: members_of(&members),
            mode: Mode20::of(state.mode),
            stage,
            fallback: state.fallback,
            claimable: state.claimable,
            queue: state.queue.clone(),
            next_queue_id: state.next_queue_id,
            next_join: state.next_join,
            former: state.former.clone(),
        }
    }

    /// The state 0.4.0's `self` is: its one stage is a seat at full level.
    pub fn into_state(self) -> RoomState {
        RoomState {
            id: self.id,
            epoch: self.epoch,
            term: self.term,
            host: self.host,
            heir: self.heir,
            members: into_members(self.members),
            mode: self.mode.into_mode(),
            mode_locked: true,
            mode_by: None,
            stage: self.stage.map(Seat::new).into_iter().collect(),
            fallback: self.fallback,
            claimable: self.claimable,
            queue: self.queue,
            next_queue_id: self.next_queue_id,
            next_join: self.next_join,
            former: self.former,
            turns: None,
            clock: Default::default(),
        }
    }
}

/// The body of `msg` for a peer before `/26`, when `receiver` is the member it goes to: the room in
/// 0.4.0's layout, a `Reject` 0.4.0 lacks as `WrongMode`, and any other message as it is. A
/// `Welcome` names its receiver itself.
pub fn body_of(msg: &HostMsg, receiver: Option<MemberIdx>) -> Vec<u8> {
    match msg {
        HostMsg::Welcome { you, state } => to_body(&HostMsg20::Welcome {
            you: *you,
            state: RoomState20::of(state, Some(*you)),
        }),
        HostMsg::State(state) => to_body(&HostMsg20::State(RoomState20::of(state, receiver))),
        HostMsg::Rejected(Reject::StageFull | Reject::NotSeated) => {
            to_body(&HostMsg::Rejected(Reject::WrongMode))
        }
        other => to_body(other),
    }
}

/// The message in `body` from a host before `/26`. postcard writes an enum's variant index first,
/// so a body that starts with 0 or 1 is a `Welcome` or a `State` in 0.4.0's layout.
pub fn read(body: &[u8]) -> Result<HostMsg, WireError> {
    match body.first() {
        Some(0 | 1) => from_body::<HostMsg20>(body).map(|m| match m {
            HostMsg20::Welcome { you, state } => HostMsg::Welcome {
                you,
                state: state.into_state(),
            },
            HostMsg20::State(state) => HostMsg::State(state.into_state()),
        }),
        _ => from_body(body),
    }
}

/// 0.4.0's `validate_state`, copied from the `v0.4.0` tag and run on its own layout. A state this
/// build shows a 0.4.0 member must pass it, or 0.4.0 drops the connection.
#[cfg(test)]
pub(crate) fn validate_state_0_4_0(state: &RoomState20) -> Result<(), super::WireError> {
    if state.members.len() > super::MAX_MEMBERS {
        return Err(super::WireError::Limit("too many members"));
    }
    if [state.epoch, state.term, state.next_join]
        .into_iter()
        .any(|n| n > super::MAX_COUNT)
    {
        return Err(super::WireError::Limit("counter too large"));
    }
    if state
        .members
        .get(&state.host)
        .is_none_or(|m| m.away_until.is_some())
    {
        return Err(super::WireError::Limit("host is not a connected member"));
    }
    if state
        .heir
        .is_some_and(|h| h == state.host || !state.members.contains_key(&h))
    {
        return Err(super::WireError::Limit("heir is not another member"));
    }
    if state.queue.len() > super::MAX_QUEUE {
        return Err(super::WireError::Limit("queue too long"));
    }
    if state.former.len() > super::MAX_FORMER {
        return Err(super::WireError::Limit("too many former hosts"));
    }
    if let Mode20::RoundRobin { turn_ms, .. } = state.mode {
        super::check_turn(turn_ms)?;
    }
    let mut names = std::collections::BTreeSet::new();
    for m in state.members.values() {
        super::check_name(&m.name)?;
        if !names.insert(super::name_key(&m.name)) {
            return Err(super::WireError::Limit("two members share a name"));
        }
        super::check_addr(&m.addr)?;
        if m.sources.len() > super::MAX_SOURCES_PER_MEMBER {
            return Err(super::WireError::Limit("too many sources"));
        }
        for info in m.sources.values() {
            super::check_info(info)?;
        }
        if m.vote.is_some_and(|v| !published(state, v)) {
            return Err(super::WireError::Limit("vote for unpublished stream"));
        }
    }
    for e in &state.queue {
        super::check_title(&e.title)?;
        super::check_repeat(e.repeat)?;
        super::check_effects(e.effects)?;
        if !state.members.contains_key(&e.owner) {
            return Err(super::WireError::Limit("queue entry without owner"));
        }
    }
    let queue_turn = |k: StreamKey| {
        state.mode == Mode20::Open
            && k.source == SourceId::QUEUE
            && state.queue.iter().any(|e| e.owner == k.member)
    };
    if state
        .stage
        .is_some_and(|k| !published(state, k) && !queue_turn(k))
    {
        return Err(super::WireError::Limit("stage on unpublished stream"));
    }
    if state.claimable && (state.mode != Mode20::Open || state.stage.is_some()) {
        return Err(super::WireError::Limit(
            "only an empty Open stage is free to claim",
        ));
    }
    if state.fallback.is_some_and(|k| {
        state.mode != Mode20::Queue || k.source == SourceId::QUEUE || !published(state, k)
    }) {
        return Err(super::WireError::Limit(
            "fallback is not a live share in Queue mode",
        ));
    }
    Ok(())
}

#[cfg(test)]
fn published(state: &RoomState20, key: StreamKey) -> bool {
    state
        .members
        .get(&key.member)
        .is_some_and(|m| m.sources.contains_key(&key.source))
}

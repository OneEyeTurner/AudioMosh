//! The room as AudioMosh 0.4.0 lays it out on `audiomosh/20`.
//!
//! 0.4.0 reads one stream on stage and four modes. [`RoomState20`], [`Mode20`] and [`HostMsg20`]
//! are 0.4.0's `RoomState`, `Mode` and `HostMsg` field for field, in its order, and nothing else
//! in the protocol changed under them: `Member`, `QueueEntry`, `Reject` and the rest are shared,
//! and a `Reject` this build added is mapped to one 0.4.0 knows. Everything else about the old
//! shapes lives here, so the engine hands [`Message`](super::Message) a [`Peer`](super::Peer) and
//! never branches on a version.
//!
//! `to_v20` shows a Multi room as an Open one, whose one stage is the receiver's own seat or the
//! first. `from_v20` is the way back, for a guest that dialed a 0.4.0 host.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::chatter::Said;
use crate::ids::{MemberIdx, PeerId, RoomId, SourceId, StreamKey};
use crate::love::Play;
use crate::playing::Playing;
use crate::remote::{MediaAction, MediaResult};
use crate::room::{Member, Mode, QueueEntry, Reject, RoomState, Seat};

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
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode20,
    pub stage: Option<StreamKey>,
    pub fallback: Option<StreamKey>,
    pub claimable: bool,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
    pub next_join: u64,
    pub former: Vec<PeerId>,
}

/// 0.4.0's `HostMsg`: twelve variants, no `Progress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMsg20 {
    Welcome {
        you: MemberIdx,
        state: RoomState20,
    },
    State(RoomState20),
    Rejected(Reject),
    Kicked,
    Knocking,
    Claim {
        term: u64,
    },
    Ended,
    Playing(StreamKey, Option<Playing>),
    Loved {
        by: MemberIdx,
        play: Play,
    },
    Press {
        id: u32,
        from: MemberIdx,
        source: SourceId,
        action: MediaAction,
    },
    Answer {
        key: StreamKey,
        action: MediaAction,
        result: MediaResult,
    },
    Said(Said),
}

impl Mode20 {
    fn of(mode: Mode) -> Mode20 {
        match mode {
            // 0.4.0 has no Multi: it sees the room Open.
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
    /// else the first, so a 0.4.0 member's own share is the one it hears and controls. Seat levels
    /// are left out. `claimable` and `fallback` are what Open shows: an Open room claims only
    /// with no seat, and a Multi room never does.
    pub fn of(state: &RoomState, receiver: Option<MemberIdx>) -> RoomState20 {
        let stage = receiver
            .and_then(|m| state.seat_of(m))
            .map(|s| s.key)
            .or_else(|| state.first_seat());
        RoomState20 {
            id: state.id,
            epoch: state.epoch,
            term: state.term,
            host: state.host,
            heir: state.heir,
            members: state.members.clone(),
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
            members: self.members,
            mode: self.mode.into_mode(),
            stage: self.stage.map(Seat::new).into_iter().collect(),
            fallback: self.fallback,
            claimable: self.claimable,
            queue: self.queue,
            next_queue_id: self.next_queue_id,
            next_join: self.next_join,
            former: self.former,
        }
    }
}

/// A rejection 0.4.0 can read: the two this build added mean "not allowed here" to it.
fn reject_for_v20(reject: &Reject) -> Reject {
    match reject {
        Reject::StageFull | Reject::NotSeated => Reject::WrongMode,
        other => other.clone(),
    }
}

impl HostMsg20 {
    /// `msg` as 0.4.0 reads it when `receiver` is the member it goes to, or `None` for a message
    /// 0.4.0 lacks. A `Welcome` names its receiver itself.
    pub fn of(msg: &super::HostMsg, receiver: Option<MemberIdx>) -> Option<HostMsg20> {
        use super::HostMsg as H;
        Some(match msg {
            H::Welcome { you, state } => HostMsg20::Welcome {
                you: *you,
                state: RoomState20::of(state, Some(*you)),
            },
            H::State(state) => HostMsg20::State(RoomState20::of(state, receiver)),
            H::Rejected(r) => HostMsg20::Rejected(reject_for_v20(r)),
            H::Kicked => HostMsg20::Kicked,
            H::Knocking => HostMsg20::Knocking,
            H::Claim { term } => HostMsg20::Claim { term: *term },
            H::Ended => HostMsg20::Ended,
            H::Playing(k, p) => HostMsg20::Playing(*k, p.clone()),
            H::Loved { by, play } => HostMsg20::Loved {
                by: *by,
                play: *play,
            },
            H::Press {
                id,
                from,
                source,
                action,
            } => HostMsg20::Press {
                id: *id,
                from: *from,
                source: *source,
                action: *action,
            },
            H::Answer {
                key,
                action,
                result,
            } => HostMsg20::Answer {
                key: *key,
                action: *action,
                result: *result,
            },
            H::Said(s) => HostMsg20::Said(s.clone()),
            H::Progress(..) => return None,
        })
    }

    pub fn into_msg(self) -> super::HostMsg {
        use super::HostMsg as H;
        match self {
            HostMsg20::Welcome { you, state } => H::Welcome {
                you,
                state: state.into_state(),
            },
            HostMsg20::State(state) => H::State(state.into_state()),
            HostMsg20::Rejected(r) => H::Rejected(r),
            HostMsg20::Kicked => H::Kicked,
            HostMsg20::Knocking => H::Knocking,
            HostMsg20::Claim { term } => H::Claim { term },
            HostMsg20::Ended => H::Ended,
            HostMsg20::Playing(k, p) => H::Playing(k, p),
            HostMsg20::Loved { by, play } => H::Loved { by, play },
            HostMsg20::Press {
                id,
                from,
                source,
                action,
            } => H::Press {
                id,
                from,
                source,
                action,
            },
            HostMsg20::Answer {
                key,
                action,
                result,
            } => H::Answer {
                key,
                action,
                result,
            },
            HostMsg20::Said(s) => H::Said(s),
        }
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
    if state.members.get(&state.host).is_none_or(|m| m.is_away()) {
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
    // In Open mode a member's own queue holds the stage while it has a track, before its owner
    // publishes the queue source.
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

//! The room as a peer from `audiomosh/32` to `/36` lays it out: it has no mode lock and does not
//! say who set the mode. A state read from such a host is locked, because only that host can
//! change its mode, and set by nobody.
//!
//! [`RoomState35`] is those builds' `RoomState` field for field, in its order, and [`HostMsg35`]
//! the start of their `HostMsg` that carries it. Their `Member` and `GuestMsg` are today's, and
//! every later variant has the bytes `HostMsg` gives it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{HostMsg, WireError, from_body, to_body};
use crate::ids::{MemberIdx, PeerId, RoomId, StreamKey};
use crate::room::{Member, Mode, QueueEntry, RoomState, Seat};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomState35 {
    pub id: RoomId,
    pub epoch: u64,
    pub term: u64,
    pub host: MemberIdx,
    pub heir: Option<MemberIdx>,
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode,
    pub stage: Vec<Seat>,
    pub fallback: Option<StreamKey>,
    pub claimable: bool,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
    pub next_join: u64,
    pub former: Vec<PeerId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMsg35 {
    Welcome { you: MemberIdx, state: RoomState35 },
    State(RoomState35),
}

impl RoomState35 {
    pub fn of(state: &RoomState) -> RoomState35 {
        RoomState35 {
            id: state.id,
            epoch: state.epoch,
            term: state.term,
            host: state.host,
            heir: state.heir,
            members: state.members.clone(),
            mode: state.mode,
            stage: state.stage.clone(),
            fallback: state.fallback,
            claimable: state.claimable,
            queue: state.queue.clone(),
            next_queue_id: state.next_queue_id,
            next_join: state.next_join,
            former: state.former.clone(),
        }
    }

    pub fn into_state(self) -> RoomState {
        RoomState {
            id: self.id,
            epoch: self.epoch,
            term: self.term,
            host: self.host,
            heir: self.heir,
            members: self.members,
            mode: self.mode,
            mode_locked: true,
            mode_by: None,
            stage: self.stage,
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

/// The body of `msg` for a peer from `/32` to `/36`.
pub fn body_of(msg: &HostMsg) -> Vec<u8> {
    match msg {
        HostMsg::Welcome { you, state } => to_body(&HostMsg35::Welcome {
            you: *you,
            state: RoomState35::of(state),
        }),
        HostMsg::State(state) => to_body(&HostMsg35::State(RoomState35::of(state))),
        other => to_body(other),
    }
}

/// The message in `body` from a host from `/32` to `/36`. postcard writes an enum's variant index
/// first, so a body that starts with 0 or 1 is a `Welcome` or a `State`.
pub fn read(body: &[u8]) -> Result<HostMsg, WireError> {
    match body.first() {
        Some(0 | 1) => from_body::<HostMsg35>(body).map(|m| match m {
            HostMsg35::Welcome { you, state } => HostMsg::Welcome {
                you,
                state: state.into_state(),
            },
            HostMsg35::State(state) => HostMsg::State(state.into_state()),
        }),
        _ => from_body(body),
    }
}

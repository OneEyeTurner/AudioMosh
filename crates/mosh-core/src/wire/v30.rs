//! `Hello` and the room as a peer before `audiomosh/31` lays them out: neither says who only
//! listens, so a member read from them does not only listen, and [`members_of`] shows each one
//! that does as the last to join.
//!
//! [`Member30`] is those builds' `Member` field for field, in its order, and [`super::v20`]
//! carries it too. [`RoomState30`] is the `RoomState` of `/26` to `/30`, and [`HostMsg30`] the
//! start of their `HostMsg` that carries it. [`GuestMsg30`] is the start of the `GuestMsg` of
//! every build before `/31`. Every later variant has the bytes `HostMsg` and `GuestMsg` give it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{GuestMsg, HostMsg, MAX_COUNT, WireError, from_body, to_body};
use crate::avatar::Avatar;
use crate::ids::{MemberIdx, PeerAddr, PeerId, RoomId, SourceId, StreamKey};
use crate::invite::InviteToken;
use crate::room::{Member, Mode, QueueEntry, RoomState, Seat, SourceInfo};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member30 {
    pub peer: PeerId,
    pub name: String,
    pub sources: BTreeMap<SourceId, SourceInfo>,
    pub vote: Option<StreamKey>,
    pub joined: u64,
    pub addr: PeerAddr,
    pub away_until: Option<u64>,
    pub avatar: Avatar,
    pub loves_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomState30 {
    pub id: RoomId,
    pub epoch: u64,
    pub term: u64,
    pub host: MemberIdx,
    pub heir: Option<MemberIdx>,
    pub members: BTreeMap<MemberIdx, Member30>,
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
pub enum HostMsg30 {
    Welcome { you: MemberIdx, state: RoomState30 },
    State(RoomState30),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GuestMsg30 {
    Hello {
        invite: InviteToken,
        name: String,
        addr: PeerAddr,
        avatar: Avatar,
    },
}

impl From<&Member> for Member30 {
    fn from(m: &Member) -> Member30 {
        Member30 {
            peer: m.peer,
            name: m.name.clone(),
            sources: m.sources.clone(),
            vote: m.vote,
            joined: m.joined,
            addr: m.addr.clone(),
            away_until: m.away_until,
            avatar: m.avatar,
            loves_current: m.loves_current,
        }
    }
}

impl Member30 {
    pub fn into_member(self) -> Member {
        Member {
            peer: self.peer,
            name: self.name,
            sources: self.sources,
            vote: self.vote,
            joined: self.joined,
            addr: self.addr,
            away_until: self.away_until,
            avatar: self.avatar,
            loves_current: self.loves_current,
            listen_only: false,
            verified: false,
            loves_seat: None,
            legacy_queue: false,
        }
    }
}

/// The members as a peer before `/31` reads them. It cannot tell who only listens, so it would
/// put a listener in its line where it joined, and it promotes only for a dial from behind it: a
/// listener ahead of the last app member would lose the room with its host. So each listener is
/// shown as joined after every app member, whose `joined` is below `next_join <= MAX_COUNT`.
pub(super) fn members_of(members: &BTreeMap<MemberIdx, Member>) -> BTreeMap<MemberIdx, Member30> {
    let shown = |m: &Member| {
        let mut old = Member30::from(m);
        if m.listen_only {
            old.joined = old.joined.saturating_add(MAX_COUNT + 1);
        }
        old
    };
    members.iter().map(|(&i, m)| (i, shown(m))).collect()
}

pub(super) fn into_members(members: BTreeMap<MemberIdx, Member30>) -> BTreeMap<MemberIdx, Member> {
    members
        .into_iter()
        .map(|(i, m)| (i, m.into_member()))
        .collect()
}

impl RoomState30 {
    pub fn of(state: &RoomState) -> RoomState30 {
        RoomState30 {
            id: state.id,
            epoch: state.epoch,
            term: state.term,
            host: state.host,
            heir: state.heir,
            members: members_of(&state.members),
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
            members: into_members(self.members),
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

/// The body of `msg` for a peer from `/26` to `/30`.
pub fn body_of(msg: &HostMsg) -> Vec<u8> {
    match msg {
        HostMsg::Welcome { you, state } => to_body(&HostMsg30::Welcome {
            you: *you,
            state: RoomState30::of(state),
        }),
        HostMsg::State(state) => to_body(&HostMsg30::State(RoomState30::of(state))),
        other => to_body(other),
    }
}

/// The message in `body` from a host from `/26` to `/30`. postcard writes an enum's variant index
/// first, so a body that starts with 0 or 1 is a `Welcome` or a `State`.
pub fn read(body: &[u8]) -> Result<HostMsg, WireError> {
    match body.first() {
        Some(0 | 1) => from_body::<HostMsg30>(body).map(|m| match m {
            HostMsg30::Welcome { you, state } => HostMsg::Welcome {
                you,
                state: state.into_state(),
            },
            HostMsg30::State(state) => HostMsg::State(state.into_state()),
        }),
        _ => from_body(body),
    }
}

/// The body of `msg` for a host before `/31`.
pub fn guest_body_of(msg: &GuestMsg) -> Vec<u8> {
    match msg {
        GuestMsg::Hello {
            invite,
            name,
            addr,
            avatar,
            listen_only: _,
            pass: _,
        } => to_body(&GuestMsg30::Hello {
            invite: *invite,
            name: name.clone(),
            addr: addr.clone(),
            avatar: *avatar,
        }),
        other => to_body(other),
    }
}

/// The message in `body` from a guest before `/31`: a body that starts with 0 is a `Hello`.
pub fn read_guest(body: &[u8]) -> Result<GuestMsg, WireError> {
    match body.first() {
        Some(0) => from_body::<GuestMsg30>(body).map(
            |GuestMsg30::Hello {
                 invite,
                 name,
                 addr,
                 avatar,
             }| GuestMsg::Hello {
                invite,
                name,
                addr,
                avatar,
                listen_only: false,
                pass: None,
            },
        ),
        _ => from_body(body),
    }
}

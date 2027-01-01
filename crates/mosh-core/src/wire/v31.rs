//! `Hello` and the room as a peer on `audiomosh/31` lays them out: its `Hello` carries no pass and
//! its members carry no verified mark, so a member read from them is not verified.
//!
//! [`Member31`] is that build's `Member` field for field, in its order, [`RoomState31`] its
//! `RoomState`, and [`HostMsg31`] the start of its `HostMsg` that carries it. [`GuestMsg31`] is
//! the start of its `GuestMsg`. Every later variant has the bytes `HostMsg` and `GuestMsg` give
//! it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{GuestMsg, HostMsg, WireError, from_body, to_body};
use crate::avatar::Avatar;
use crate::ids::{MemberIdx, PeerAddr, PeerId, RoomId, SourceId, StreamKey};
use crate::invite::InviteToken;
use crate::room::{Member, Mode, QueueEntry, RoomState, Seat, SourceInfo};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member31 {
    pub peer: PeerId,
    pub name: String,
    pub sources: BTreeMap<SourceId, SourceInfo>,
    pub vote: Option<StreamKey>,
    pub joined: u64,
    pub addr: PeerAddr,
    pub away_until: Option<u64>,
    pub avatar: Avatar,
    pub loves_current: bool,
    pub listen_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomState31 {
    pub id: RoomId,
    pub epoch: u64,
    pub term: u64,
    pub host: MemberIdx,
    pub heir: Option<MemberIdx>,
    pub members: BTreeMap<MemberIdx, Member31>,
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
pub enum HostMsg31 {
    Welcome { you: MemberIdx, state: RoomState31 },
    State(RoomState31),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GuestMsg31 {
    Hello {
        invite: InviteToken,
        name: String,
        addr: PeerAddr,
        avatar: Avatar,
        listen_only: bool,
    },
}

impl From<&Member> for Member31 {
    fn from(m: &Member) -> Member31 {
        Member31 {
            peer: m.peer,
            name: m.name.clone(),
            sources: m.sources.clone(),
            vote: m.vote,
            joined: m.joined,
            addr: m.addr.clone(),
            away_until: m.away_until,
            avatar: m.avatar,
            loves_current: m.loves_current,
            listen_only: m.listen_only,
        }
    }
}

impl Member31 {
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
            listen_only: self.listen_only,
            verified: false,
            loves_seat: None,
            legacy_queue: false,
        }
    }
}

fn members_of(members: &BTreeMap<MemberIdx, Member>) -> BTreeMap<MemberIdx, Member31> {
    members.iter().map(|(&i, m)| (i, m.into())).collect()
}

fn into_members(members: BTreeMap<MemberIdx, Member31>) -> BTreeMap<MemberIdx, Member> {
    members
        .into_iter()
        .map(|(i, m)| (i, m.into_member()))
        .collect()
}

impl RoomState31 {
    pub fn of(state: &RoomState) -> RoomState31 {
        RoomState31 {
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

/// The body of `msg` for a peer from `/31`.
pub fn body_of(msg: &HostMsg) -> Vec<u8> {
    match msg {
        HostMsg::Welcome { you, state } => to_body(&HostMsg31::Welcome {
            you: *you,
            state: RoomState31::of(state),
        }),
        HostMsg::State(state) => to_body(&HostMsg31::State(RoomState31::of(state))),
        other => to_body(other),
    }
}

/// The message in `body` from a host from `/31`. postcard writes an enum's variant index
/// first, so a body that starts with 0 or 1 is a `Welcome` or a `State`.
pub fn read(body: &[u8]) -> Result<HostMsg, WireError> {
    match body.first() {
        Some(0 | 1) => from_body::<HostMsg31>(body).map(|m| match m {
            HostMsg31::Welcome { you, state } => HostMsg::Welcome {
                you,
                state: state.into_state(),
            },
            HostMsg31::State(state) => HostMsg::State(state.into_state()),
        }),
        _ => from_body(body),
    }
}

/// The body of `msg` for a host on `/31`.
pub fn guest_body_of(msg: &GuestMsg) -> Vec<u8> {
    match msg {
        GuestMsg::Hello {
            invite,
            name,
            addr,
            avatar,
            listen_only,
            pass: _,
        } => to_body(&GuestMsg31::Hello {
            invite: *invite,
            name: name.clone(),
            addr: addr.clone(),
            avatar: *avatar,
            listen_only: *listen_only,
        }),
        other => to_body(other),
    }
}

/// The message in `body` from a guest on `/31`: a body that starts with 0 is a `Hello`.
pub fn read_guest(body: &[u8]) -> Result<GuestMsg, WireError> {
    match body.first() {
        Some(0) => from_body::<GuestMsg31>(body).map(
            |GuestMsg31::Hello {
                 invite,
                 name,
                 addr,
                 avatar,
                 listen_only,
             }| GuestMsg::Hello {
                invite,
                name,
                addr,
                avatar,
                listen_only,
                pass: None,
            },
        ),
        _ => from_body(body),
    }
}

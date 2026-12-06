//! The host's door: invites, knocks, and the devices it let in or kicked.
//!
//! An invite is a random 128-bit token that only the host can check. The host keeps one record
//! per invite (policy, creation time, uses, revoked) and compares a guest's token against every
//! record in constant time. A guest who arrives through an invite that needs approval knocks and
//! waits until the host admits or denies it. See `docs/design/invites.md`.
//!
//! Pure like the rest of the core: the caller passes the time as `now_ms` (Unix milliseconds in
//! the engine) and draws each token itself.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::PeerId;

/// Invites that still admit new people. Making one more fails with [`InviteError::TooMany`].
pub const MAX_LIVE_INVITES: usize = 32;
/// Records kept in all, live or not. The oldest record that no longer admits anyone goes first.
pub const MAX_INVITE_RECORDS: usize = 64;
/// Guests waiting for the host at once.
pub const MAX_KNOCKS: usize = 8;
/// How long a knock waits for the host's answer.
pub const KNOCK_TIMEOUT_MS: u64 = 120_000;
pub const MIN_INVITE_TTL_MS: u64 = 60_000;
pub const MAX_INVITE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// A room holds at most 16 members, so more uses than that mean nothing.
pub const MAX_INVITE_USES: u16 = 16;
/// Devices remembered as admitted, and as kicked. The oldest is forgotten first.
pub const MAX_REMEMBERED_DEVICES: usize = 1024;

/// A random 128-bit invite token. It is the secret in a ticket, so it never prints.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct InviteToken(pub [u8; 16]);

impl InviteToken {
    /// Constant-time comparison: always inspects every byte.
    pub fn ct_eq(&self, other: &InviteToken) -> bool {
        let diff = self
            .0
            .iter()
            .zip(&other.0)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        std::hint::black_box(diff) == 0
    }
}

impl std::fmt::Debug for InviteToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InviteToken(..)")
    }
}

impl PartialEq for InviteToken {
    fn eq(&self, other: &Self) -> bool {
        self.ct_eq(other)
    }
}
impl Eq for InviteToken {}

/// The host's handle for one invite. Never on the wire: the token identifies the invite there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InviteId(pub u32);

/// The host's handle for one waiting guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KnockId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvitePolicy {
    /// How long the invite admits new people after it is made. `None`: until the room closes.
    pub ttl_ms: Option<u64>,
    /// How many people may join through it. `None`: no limit.
    pub max_uses: Option<u16>,
    /// A guest waits until the host admits it.
    pub approval: bool,
}

impl InvitePolicy {
    /// No expiry, no limit, no approval: what today's tickets give. The CLI hosts with it.
    pub const OPEN: InvitePolicy = InvitePolicy {
        ttl_ms: None,
        max_uses: None,
        approval: false,
    };
}

/// Whether an invite still admits new people, and if not, why. The first that applies wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteStatus {
    Live,
    Revoked,
    UsedUp,
    Expired,
}

/// What the host's UI shows about one invite. No token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteInfo {
    pub id: InviteId,
    pub created_ms: u64,
    pub expires_ms: Option<u64>,
    pub max_uses: Option<u16>,
    pub uses: u16,
    pub approval: bool,
    pub status: InviteStatus,
}

/// A guest waiting for the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    pub id: KnockId,
    pub peer: PeerId,
    pub name: String,
    pub invite: InviteId,
    pub since_ms: u64,
    pub deadline_ms: u64,
    /// The host kicked this device earlier in the room.
    pub kicked_before: bool,
}

/// How a guest with a known token gets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// A device the room admitted before. Any token the room issued works, and no use is counted.
    Rejoin,
    /// Join now through this invite. Call [`Gate::joined`] once `room::join` succeeds.
    Join(InviteId),
    /// Knock through this invite and wait for the host.
    Knock(InviteId),
}

/// Why a guest does not get in. `Unknown` gets no message on the wire; the rest do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error("no invite matches this token")]
    Unknown,
    #[error("the host revoked this invite")]
    Revoked,
    #[error("this invite was used as many times as it allows")]
    UsedUp,
    #[error("this invite expired")]
    Expired,
    #[error("too many guests are waiting for the host")]
    TooManyKnocks,
}

impl Refusal {
    fn of(status: InviteStatus) -> Option<Refusal> {
        match status {
            InviteStatus::Live => None,
            InviteStatus::Revoked => Some(Refusal::Revoked),
            InviteStatus::UsedUp => Some(Refusal::UsedUp),
            InviteStatus::Expired => Some(Refusal::Expired),
        }
    }
}

/// Why the host could not make an invite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InviteError {
    #[error("at most 32 invites can be live at once; turn one off first")]
    TooMany,
    #[error("an invite lasts 1 minute to 7 days, or until the room closes")]
    BadTtl,
    #[error("an invite allows 1 to 16 people, or any number")]
    BadUses,
    #[error("that token is already in use")]
    Duplicate,
}

#[derive(Debug, Clone)]
struct Record {
    id: InviteId,
    token: InviteToken,
    policy: InvitePolicy,
    created_ms: u64,
    uses: u16,
    revoked: bool,
}

impl Record {
    fn expires_ms(&self) -> Option<u64> {
        self.policy.ttl_ms.map(|t| self.created_ms.saturating_add(t))
    }

    fn status(&self, now_ms: u64) -> InviteStatus {
        if self.revoked {
            InviteStatus::Revoked
        } else if self.policy.max_uses.is_some_and(|m| self.uses >= m) {
            InviteStatus::UsedUp
        } else if self.expires_ms().is_some_and(|e| now_ms >= e) {
            InviteStatus::Expired
        } else {
            InviteStatus::Live
        }
    }

    fn info(&self, now_ms: u64) -> InviteInfo {
        InviteInfo {
            id: self.id,
            created_ms: self.created_ms,
            expires_ms: self.expires_ms(),
            max_uses: self.policy.max_uses,
            uses: self.uses,
            approval: self.policy.approval,
            status: self.status(now_ms),
        }
    }
}

/// A bounded set of devices that forgets the oldest first.
#[derive(Debug, Clone, Default)]
struct Devices(VecDeque<PeerId>);

impl Devices {
    fn contains(&self, peer: &PeerId) -> bool {
        self.0.contains(peer)
    }
    fn insert(&mut self, peer: PeerId) {
        if !self.contains(&peer) {
            if self.0.len() >= MAX_REMEMBERED_DEVICES {
                self.0.pop_front();
            }
            self.0.push_back(peer);
        }
    }
    fn remove(&mut self, peer: &PeerId) {
        self.0.retain(|p| p != peer);
    }
}

/// The host's invites, waiting guests, and the devices it admitted or kicked in this room.
#[derive(Debug, Clone, Default)]
pub struct Gate {
    records: Vec<Record>,
    knocks: Vec<Knock>,
    admitted: Devices,
    kicked: Devices,
    next_invite: u32,
    next_knock: u32,
}

impl Gate {
    /// Makes an invite. The caller draws `token` from a secure random source.
    pub fn create(
        &mut self,
        token: InviteToken,
        policy: InvitePolicy,
        now_ms: u64,
    ) -> Result<InviteId, InviteError> {
        todo!()
    }

    /// Stops `id` from admitting anyone new and drops its knocks, which it returns so the caller
    /// can answer them. Members already in the room stay.
    pub fn revoke(&mut self, id: InviteId) -> Vec<Knock> {
        todo!()
    }

    /// [`Gate::revoke`] for every invite.
    pub fn revoke_all(&mut self) -> Vec<Knock> {
        todo!()
    }

    /// Decides how `peer`, presenting `token`, gets in. Changes nothing: a knock is added by
    /// [`Gate::knock`] and a use counted by [`Gate::joined`]. `token` is compared against every
    /// record in constant time, with no early exit.
    pub fn enter(&self, token: &InviteToken, peer: PeerId, now_ms: u64) -> Result<Door, Refusal> {
        todo!()
    }

    /// Adds a knock for `peer` through `invite`. A knock the same device had already waiting is
    /// replaced and returned, so the caller can close it.
    pub fn knock(
        &mut self,
        peer: PeerId,
        name: String,
        invite: InviteId,
        now_ms: u64,
    ) -> Result<(KnockId, Option<Knock>), Refusal> {
        todo!()
    }

    /// Takes a knock out so the caller can join it. Call [`Gate::joined`] once `room::join`
    /// succeeds.
    pub fn admit(&mut self, id: KnockId) -> Option<Knock> {
        todo!()
    }

    /// Takes a knock out because the host said no.
    pub fn deny(&mut self, id: KnockId) -> Option<Knock> {
        todo!()
    }

    /// Takes a knock out because its guest gave up or its connection closed.
    pub fn cancel(&mut self, id: KnockId) -> Option<Knock> {
        todo!()
    }

    /// Takes out the knocks whose deadline has passed.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Knock> {
        todo!()
    }

    /// Records that `peer` joined the room, through `via` when it was not admitted before. The
    /// device is admitted from now on and loses any kicked mark. A use of `via` is counted only
    /// for a device that was not admitted yet. When that takes the invite's last use, its other
    /// knocks are dropped and returned.
    pub fn joined(&mut self, peer: PeerId, via: Option<InviteId>) -> Vec<Knock> {
        todo!()
    }

    /// Records that the host kicked `peer`: it is no longer admitted, and it must knock to come
    /// back, even through an invite without approval.
    pub fn kicked(&mut self, peer: PeerId) {
        todo!()
    }

    pub fn is_admitted(&self, peer: &PeerId) -> bool {
        self.admitted.contains(peer)
    }

    /// Every record, oldest first, as the host's UI shows it.
    pub fn invites(&self, now_ms: u64) -> Vec<InviteInfo> {
        self.records.iter().map(|r| r.info(now_ms)).collect()
    }

    /// The waiting guests, oldest first.
    pub fn knocks(&self) -> &[Knock] {
        &self.knocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const T0: u64 = 1_800_000_000_000;
    const HOUR: u64 = 3_600_000;

    fn tok(n: u8) -> InviteToken {
        InviteToken([n; 16])
    }
    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }
    fn policy(ttl_ms: Option<u64>, max_uses: Option<u16>, approval: bool) -> InvitePolicy {
        InvitePolicy {
            ttl_ms,
            max_uses,
            approval,
        }
    }
    fn open_for(ttl: u64) -> InvitePolicy {
        policy(Some(ttl), None, false)
    }
    fn status(g: &Gate, id: InviteId, now: u64) -> InviteStatus {
        g.invites(now).iter().find(|i| i.id == id).unwrap().status
    }

    #[test]
    fn a_token_compares_in_full_and_never_prints() {
        assert!(tok(7).ct_eq(&InviteToken([7; 16])));
        for i in 0..16 {
            let mut other = [7; 16];
            other[i] ^= 1;
            assert!(!tok(7).ct_eq(&InviteToken(other)));
        }
        assert_eq!(format!("{:?}", tok(7)), "InviteToken(..)");
    }

    #[test]
    fn an_invite_admits_until_its_expiry_and_not_at_it() {
        let mut g = Gate::default();
        let id = g.create(tok(1), open_for(HOUR), T0).unwrap();
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Join(id)));
        assert_eq!(g.enter(&tok(1), peer(1), T0 + HOUR - 1), Ok(Door::Join(id)));
        assert_eq!(g.enter(&tok(1), peer(1), T0 + HOUR), Err(Refusal::Expired));
        assert_eq!(g.enter(&tok(1), peer(1), T0 + 30 * HOUR), Err(Refusal::Expired));
        assert_eq!(status(&g, id, T0 + HOUR), InviteStatus::Expired);
        assert_eq!(g.invites(T0)[0].expires_ms, Some(T0 + HOUR));
    }

    #[test]
    fn an_invite_without_expiry_lasts_as_long_as_the_room() {
        let mut g = Gate::default();
        let id = g.create(tok(1), InvitePolicy::OPEN, T0).unwrap();
        assert_eq!(g.enter(&tok(1), peer(1), u64::MAX), Ok(Door::Join(id)));
        assert_eq!(g.invites(T0)[0].expires_ms, None);
    }

    #[test]
    fn an_unknown_or_tampered_token_gets_nothing() {
        let mut g = Gate::default();
        g.create(tok(1), InvitePolicy::OPEN, T0).unwrap();
        assert_eq!(g.enter(&tok(2), peer(1), T0), Err(Refusal::Unknown));
        for byte in 0..16 {
            for bit in 0..8 {
                let mut t = tok(1);
                t.0[byte] ^= 1 << bit;
                assert_eq!(g.enter(&t, peer(1), T0), Err(Refusal::Unknown));
            }
        }
        assert_eq!(Gate::default().enter(&tok(1), peer(1), T0), Err(Refusal::Unknown));
    }

    #[test]
    fn revoking_one_invite_leaves_the_others() {
        let mut g = Gate::default();
        let a = g.create(tok(1), InvitePolicy::OPEN, T0).unwrap();
        let b = g.create(tok(2), InvitePolicy::OPEN, T0).unwrap();
        assert!(g.revoke(a).is_empty());
        assert_eq!(g.enter(&tok(1), peer(1), T0), Err(Refusal::Revoked));
        assert_eq!(g.enter(&tok(2), peer(1), T0), Ok(Door::Join(b)));
        assert_eq!(status(&g, a, T0), InviteStatus::Revoked);
        // Revoking again, or an id that never existed, changes nothing.
        assert!(g.revoke(a).is_empty());
        assert!(g.revoke(InviteId(99)).is_empty());
        assert_eq!(g.enter(&tok(2), peer(1), T0), Ok(Door::Join(b)));
    }

    #[test]
    fn revoking_all_stops_every_invite_and_drops_every_knock() {
        let mut g = Gate::default();
        let a = g.create(tok(1), policy(None, None, true), T0).unwrap();
        let b = g.create(tok(2), policy(None, None, true), T0).unwrap();
        g.knock(peer(1), "ann".into(), a, T0).unwrap();
        g.knock(peer(2), "bo".into(), b, T0).unwrap();
        let dropped = g.revoke_all();
        assert_eq!(dropped.len(), 2);
        assert!(g.knocks().is_empty());
        for t in [tok(1), tok(2)] {
            assert_eq!(g.enter(&t, peer(3), T0), Err(Refusal::Revoked));
        }
    }

    #[test]
    fn revoking_drops_only_that_invites_knocks() {
        let mut g = Gate::default();
        let a = g.create(tok(1), policy(None, None, true), T0).unwrap();
        let b = g.create(tok(2), policy(None, None, true), T0).unwrap();
        let (ka, _) = g.knock(peer(1), "ann".into(), a, T0).unwrap();
        let (kb, _) = g.knock(peer(2), "bo".into(), b, T0).unwrap();
        let dropped = g.revoke(a);
        assert_eq!(dropped.iter().map(|k| k.id).collect::<Vec<_>>(), [ka]);
        assert_eq!(g.knocks().iter().map(|k| k.id).collect::<Vec<_>>(), [kb]);
    }

    #[test]
    fn an_invite_with_approval_makes_guests_knock() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(Some(HOUR), None, true), T0).unwrap();
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Knock(id)));
        let (k, replaced) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
        assert_eq!(replaced, None);
        let knock = &g.knocks()[0];
        assert_eq!(
            (knock.id, knock.peer, knock.name.as_str()),
            (k, peer(1), "ann")
        );
        assert_eq!(
            (knock.invite, knock.since_ms, knock.deadline_ms),
            (id, T0, T0 + KNOCK_TIMEOUT_MS)
        );
        assert!(!knock.kicked_before);
        let admitted = g.admit(k).unwrap();
        assert_eq!(admitted.peer, peer(1));
        assert!(g.knocks().is_empty());
        assert!(g.joined(peer(1), Some(id)).is_empty());
        assert!(g.is_admitted(&peer(1)));
        assert_eq!(g.invites(T0)[0].uses, 1);
        assert_eq!(g.admit(k), None, "a knock is admitted once");
    }

    #[test]
    fn a_denied_or_cancelled_knock_uses_nothing() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, Some(1), true), T0).unwrap();
        let (k1, _) = g.knock(peer(1), "eve".into(), id, T0).unwrap();
        assert_eq!(g.deny(k1).map(|k| k.peer), Some(peer(1)));
        let (k2, _) = g.knock(peer(2), "ann".into(), id, T0).unwrap();
        assert_eq!(g.cancel(k2).map(|k| k.peer), Some(peer(2)));
        assert_eq!(g.deny(k1), None);
        assert_eq!(g.invites(T0)[0].uses, 0);
        assert!(!g.is_admitted(&peer(1)));
        assert_eq!(g.enter(&tok(1), peer(3), T0), Ok(Door::Knock(id)));
    }

    #[test]
    fn a_single_use_invite_admits_one_new_device() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, Some(1), false), T0).unwrap();
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Join(id)));
        assert!(g.joined(peer(1), Some(id)).is_empty());
        assert_eq!(g.enter(&tok(1), peer(2), T0), Err(Refusal::UsedUp));
        assert_eq!(status(&g, id, T0), InviteStatus::UsedUp);
        // The device it admitted comes back without using it again.
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Rejoin));
        assert!(g.joined(peer(1), None).is_empty());
        assert_eq!(g.invites(T0)[0].uses, 1);
    }

    #[test]
    fn the_last_use_drops_the_other_knocks_of_that_invite() {
        let mut g = Gate::default();
        let a = g.create(tok(1), policy(None, Some(1), true), T0).unwrap();
        let b = g.create(tok(2), policy(None, None, true), T0).unwrap();
        let (k1, _) = g.knock(peer(1), "ann".into(), a, T0).unwrap();
        let (k2, _) = g.knock(peer(2), "eve".into(), a, T0).unwrap();
        let (k3, _) = g.knock(peer(3), "bo".into(), b, T0).unwrap();
        g.admit(k1).unwrap();
        let dropped = g.joined(peer(1), Some(a));
        assert_eq!(dropped.iter().map(|k| k.id).collect::<Vec<_>>(), [k2]);
        assert_eq!(g.knocks().iter().map(|k| k.id).collect::<Vec<_>>(), [k3]);
        assert_eq!(g.invites(T0)[0].uses, 1);
    }

    #[test]
    fn a_device_that_joins_twice_uses_an_invite_once() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, Some(2), false), T0).unwrap();
        g.joined(peer(1), Some(id));
        g.joined(peer(1), Some(id));
        assert_eq!(g.invites(T0)[0].uses, 1);
    }

    #[test]
    fn an_admitted_device_rejoins_with_any_token_the_room_issued() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(Some(HOUR), Some(1), false), T0).unwrap();
        g.joined(peer(1), Some(id));
        g.revoke(id);
        assert_eq!(g.enter(&tok(1), peer(1), T0 + 2 * HOUR), Ok(Door::Rejoin));
        // A token the room never issued gets nothing, admitted or not.
        assert_eq!(g.enter(&tok(9), peer(1), T0), Err(Refusal::Unknown));
        // Another device with the same revoked token gets the reason.
        assert_eq!(g.enter(&tok(1), peer(2), T0), Err(Refusal::Revoked));
    }

    #[test]
    fn a_kicked_device_must_knock_even_through_an_open_invite() {
        let mut g = Gate::default();
        let id = g.create(tok(1), InvitePolicy::OPEN, T0).unwrap();
        g.joined(peer(1), Some(id));
        g.kicked(peer(1));
        assert!(!g.is_admitted(&peer(1)));
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Knock(id)));
        let (k, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
        assert!(g.knocks()[0].kicked_before);
        g.admit(k).unwrap();
        g.joined(peer(1), Some(id));
        assert!(g.is_admitted(&peer(1)));
        assert_eq!(g.enter(&tok(1), peer(1), T0), Ok(Door::Rejoin));
        // Kicked again, it knocks with the mark again.
        g.kicked(peer(1));
        let (_, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
        assert!(g.knocks()[0].kicked_before);
    }

    #[test]
    fn a_kicked_device_with_a_dead_invite_gets_the_invites_reason() {
        let mut g = Gate::default();
        let id = g.create(tok(1), open_for(HOUR), T0).unwrap();
        g.joined(peer(1), Some(id));
        g.kicked(peer(1));
        assert_eq!(g.enter(&tok(1), peer(1), T0 + HOUR), Err(Refusal::Expired));
    }

    #[test]
    fn knocks_are_capped_and_one_per_device() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, None, true), T0).unwrap();
        for i in 0..MAX_KNOCKS as u8 {
            g.knock(peer(i), format!("g{i}"), id, T0).unwrap();
        }
        assert_eq!(
            g.knock(peer(100), "late".into(), id, T0),
            Err(Refusal::TooManyKnocks)
        );
        assert_eq!(g.knocks().len(), MAX_KNOCKS);
        // The same device knocking again replaces its knock, even with every slot taken.
        let old = g.knocks()[3].id;
        let (new, replaced) = g.knock(peer(3), "g3 again".into(), id, T0 + 5).unwrap();
        assert_eq!(replaced.map(|k| k.id), Some(old));
        assert_ne!(new, old);
        assert_eq!(g.knocks().len(), MAX_KNOCKS);
        assert_eq!(g.knocks().iter().filter(|k| k.peer == peer(3)).count(), 1);
    }

    #[test]
    fn a_knock_times_out_at_its_deadline() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, None, true), T0).unwrap();
        let (k1, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
        let (k2, _) = g.knock(peer(2), "bo".into(), id, T0 + 1000).unwrap();
        assert!(g.expire(T0 + KNOCK_TIMEOUT_MS - 1).is_empty());
        let gone = g.expire(T0 + KNOCK_TIMEOUT_MS);
        assert_eq!(gone.iter().map(|k| k.id).collect::<Vec<_>>(), [k1]);
        assert_eq!(g.knocks().iter().map(|k| k.id).collect::<Vec<_>>(), [k2]);
        assert_eq!(g.expire(T0 + KNOCK_TIMEOUT_MS + 1000).len(), 1);
        assert!(g.knocks().is_empty());
    }

    #[test]
    fn an_expired_invite_takes_no_new_knocks_but_keeps_those_in_time() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(Some(HOUR), None, true), T0).unwrap();
        let (k, _) = g.knock(peer(1), "ann".into(), id, T0 + HOUR - 1).unwrap();
        assert_eq!(g.enter(&tok(1), peer(2), T0 + HOUR), Err(Refusal::Expired));
        assert_eq!(
            g.knock(peer(2), "bo".into(), id, T0 + HOUR),
            Err(Refusal::Expired)
        );
        assert!(g.expire(T0 + HOUR).is_empty());
        assert_eq!(g.admit(k).map(|k| k.peer), Some(peer(1)));
        assert!(g.joined(peer(1), Some(id)).is_empty());
    }

    #[test]
    fn knocking_through_a_dead_or_unknown_invite_is_refused() {
        let mut g = Gate::default();
        let id = g.create(tok(1), policy(None, None, true), T0).unwrap();
        assert_eq!(
            g.knock(peer(1), "ann".into(), InviteId(42), T0),
            Err(Refusal::Unknown)
        );
        g.revoke(id);
        assert_eq!(
            g.knock(peer(1), "ann".into(), id, T0),
            Err(Refusal::Revoked)
        );
    }

    #[test]
    fn making_an_invite_checks_its_policy() {
        let mut g = Gate::default();
        for ttl in [0, MIN_INVITE_TTL_MS - 1, MAX_INVITE_TTL_MS + 1, u64::MAX] {
            assert_eq!(
                g.create(tok(1), open_for(ttl), T0),
                Err(InviteError::BadTtl)
            );
        }
        for uses in [0, MAX_INVITE_USES + 1] {
            assert_eq!(
                g.create(tok(1), policy(None, Some(uses), false), T0),
                Err(InviteError::BadUses)
            );
        }
        assert!(g.create(tok(1), open_for(MIN_INVITE_TTL_MS), T0).is_ok());
        assert!(g.create(tok(2), open_for(MAX_INVITE_TTL_MS), T0).is_ok());
        assert!(g.create(tok(3), policy(None, Some(MAX_INVITE_USES), true), T0).is_ok());
        assert_eq!(
            g.create(tok(1), InvitePolicy::OPEN, T0),
            Err(InviteError::Duplicate)
        );
        assert_eq!(g.invites(T0).len(), 3, "a refused invite leaves no record");
    }

    #[test]
    fn at_most_32_invites_are_live_and_dead_ones_free_their_slot() {
        let mut g = Gate::default();
        let ids: Vec<_> = (0..MAX_LIVE_INVITES as u8)
            .map(|i| g.create(tok(i), open_for(HOUR), T0).unwrap())
            .collect();
        assert_eq!(
            g.create(tok(200), InvitePolicy::OPEN, T0),
            Err(InviteError::TooMany)
        );
        g.revoke(ids[0]);
        assert!(g.create(tok(200), InvitePolicy::OPEN, T0).is_ok());
        // Once the rest expire, their slots are free too.
        assert!(g.create(tok(201), InvitePolicy::OPEN, T0 + HOUR).is_ok());
    }

    #[test]
    fn the_oldest_dead_record_goes_when_the_table_is_full() {
        let mut g = Gate::default();
        let first = g.create(tok(0), InvitePolicy::OPEN, T0).unwrap();
        g.revoke(first);
        for i in 1..MAX_INVITE_RECORDS as u8 {
            let id = g.create(tok(i), InvitePolicy::OPEN, T0).unwrap();
            g.revoke(id);
        }
        assert_eq!(g.invites(T0).len(), MAX_INVITE_RECORDS);
        let newest = g.create(tok(250), InvitePolicy::OPEN, T0).unwrap();
        let ids: Vec<_> = g.invites(T0).iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), MAX_INVITE_RECORDS);
        assert!(!ids.contains(&first));
        assert_eq!(ids.last(), Some(&newest));
        assert_eq!(g.enter(&tok(0), peer(1), T0), Err(Refusal::Unknown));
        assert_eq!(g.enter(&tok(1), peer(1), T0), Err(Refusal::Revoked));
    }

    #[test]
    fn remembered_devices_are_bounded() {
        let mut g = Gate::default();
        let id = g.create(tok(1), InvitePolicy::OPEN, T0).unwrap();
        let p = |i: usize| {
            let mut b = [0u8; 32];
            b[..8].copy_from_slice(&(i as u64).to_le_bytes());
            PeerId(b)
        };
        for i in 0..=MAX_REMEMBERED_DEVICES {
            g.joined(p(i), Some(id));
        }
        assert!(!g.is_admitted(&p(0)), "the oldest is forgotten");
        assert!(g.is_admitted(&p(1)));
        assert!(g.is_admitted(&p(MAX_REMEMBERED_DEVICES)));
    }

    /// What `enter` should answer, from a plain model of the invites and devices.
    #[derive(Default)]
    struct Model {
        invites: Vec<(InviteId, u8, InvitePolicy, u64, u16, bool)>, // id, token, policy, created, uses, revoked
        admitted: Vec<PeerId>,
        kicked: Vec<PeerId>,
    }

    impl Model {
        fn status(&self, i: usize, now: u64) -> InviteStatus {
            let (_, _, p, created, uses, revoked) = self.invites[i];
            if revoked {
                InviteStatus::Revoked
            } else if p.max_uses.is_some_and(|m| uses >= m) {
                InviteStatus::UsedUp
            } else if p.ttl_ms.is_some_and(|t| now >= created + t) {
                InviteStatus::Expired
            } else {
                InviteStatus::Live
            }
        }
        fn door(&self, token: u8, peer: PeerId, now: u64) -> Result<Door, Refusal> {
            let Some(i) = self.invites.iter().position(|r| r.1 == token) else {
                return Err(Refusal::Unknown);
            };
            if self.admitted.contains(&peer) {
                return Ok(Door::Rejoin);
            }
            if let Some(r) = Refusal::of(self.status(i, now)) {
                return Err(r);
            }
            let (id, _, p, ..) = self.invites[i];
            if p.approval || self.kicked.contains(&peer) {
                Ok(Door::Knock(id))
            } else {
                Ok(Door::Join(id))
            }
        }
    }

    #[derive(Debug, Clone)]
    enum Op {
        Create(u8, Option<u64>, Option<u16>, bool),
        Revoke(u8),
        RevokeAll,
        Enter(u8, u8),
        Knock(u8, u8),
        Admit(u8),
        Deny(u8),
        Expire,
        Kick(u8),
    }

    fn arb_op() -> impl Strategy<Value = (u64, Op)> {
        let ttl = prop_oneof![
            Just(None),
            Just(Some(MIN_INVITE_TTL_MS)),
            Just(Some(HOUR)),
        ];
        let uses = prop_oneof![Just(None), Just(Some(1u16)), Just(Some(2u16))];
        let op = prop_oneof![
            (0u8..12, ttl, uses, any::<bool>()).prop_map(|(t, ttl, u, a)| Op::Create(t, ttl, u, a)),
            (0u8..12).prop_map(Op::Revoke),
            Just(Op::RevokeAll),
            (0u8..14, 0u8..6).prop_map(|(t, p)| Op::Enter(t, p)),
            (0u8..14, 0u8..6).prop_map(|(t, p)| Op::Knock(t, p)),
            (0u8..10).prop_map(Op::Admit),
            (0u8..10).prop_map(Op::Deny),
            Just(Op::Expire),
            (0u8..6).prop_map(Op::Kick),
        ];
        (prop_oneof![Just(0u64), 0u64..90_000, Just(HOUR)], op)
    }

    proptest! {
        /// Drives random operations at random times. `enter` must match the model, and no
        /// invite that is revoked, expired or used up ever lets a new device in.
        #[test]
        fn the_gate_matches_its_model(ops in proptest::collection::vec(arb_op(), 1..150)) {
            let mut g = Gate::default();
            let mut m = Model::default();
            let mut now = T0;
            for (dt, op) in ops {
                now += dt;
                match op {
                    Op::Create(t, ttl, uses, approval) => {
                        let p = policy(ttl, uses, approval);
                        let fresh = !m.invites.iter().any(|r| r.1 == t);
                        match g.create(tok(t), p, now) {
                            Ok(id) => {
                                prop_assert!(fresh);
                                m.invites.push((id, t, p, now, 0, false));
                            }
                            Err(InviteError::Duplicate) => prop_assert!(!fresh),
                            Err(e) => prop_assert!(false, "unexpected {e:?}"),
                        }
                    }
                    Op::Revoke(i) => {
                        if let Some(r) = m.invites.get_mut(i as usize) {
                            r.5 = true;
                            let id = r.0;
                            g.revoke(id);
                            prop_assert!(g.knocks().iter().all(|k| k.invite != id));
                        }
                    }
                    Op::RevokeAll => {
                        g.revoke_all();
                        m.invites.iter_mut().for_each(|r| r.5 = true);
                        prop_assert!(g.knocks().is_empty());
                    }
                    Op::Enter(t, p) => {
                        let door = g.enter(&tok(t), peer(p), now);
                        prop_assert_eq!(door, m.door(t, peer(p), now));
                        if let Ok(Door::Join(id)) = door {
                            let i = m.invites.iter().position(|r| r.0 == id).unwrap();
                            prop_assert_eq!(m.status(i, now), InviteStatus::Live);
                            g.joined(peer(p), Some(id));
                            m.invites[i].4 += 1;
                            m.admitted.push(peer(p));
                            m.kicked.retain(|k| *k != peer(p));
                        }
                    }
                    Op::Knock(t, p) => {
                        if let Ok(Door::Knock(id)) = m.door(t, peer(p), now) {
                            let r = g.knock(peer(p), "x".into(), id, now);
                            let waiting = g.knocks().len();
                            match r {
                                Ok(_) => prop_assert!(waiting <= MAX_KNOCKS),
                                Err(e) => {
                                    prop_assert_eq!(e, Refusal::TooManyKnocks);
                                    prop_assert_eq!(waiting, MAX_KNOCKS);
                                }
                            }
                        }
                    }
                    Op::Admit(i) => {
                        if let Some(k) = g.knocks().get(i as usize).cloned() {
                            let admitted = g.admit(k.id).unwrap();
                            let was_admitted = m.admitted.contains(&admitted.peer);
                            g.joined(admitted.peer, Some(admitted.invite));
                            if !was_admitted {
                                let r = m.invites.iter_mut().find(|r| r.0 == admitted.invite).unwrap();
                                r.4 += 1;
                                m.admitted.push(admitted.peer);
                            }
                            m.kicked.retain(|p| *p != admitted.peer);
                        }
                    }
                    Op::Deny(i) => {
                        if let Some(k) = g.knocks().get(i as usize).cloned() {
                            prop_assert_eq!(g.deny(k.id).map(|k| k.peer), Some(k.peer));
                        }
                    }
                    Op::Expire => {
                        for k in g.expire(now) {
                            prop_assert!(now >= k.deadline_ms);
                        }
                        prop_assert!(g.knocks().iter().all(|k| now < k.deadline_ms));
                    }
                    Op::Kick(p) => {
                        g.kicked(peer(p));
                        m.admitted.retain(|a| *a != peer(p));
                        if !m.kicked.contains(&peer(p)) {
                            m.kicked.push(peer(p));
                        }
                    }
                }
                // Every invite's use count stays within its limit.
                for info in g.invites(now) {
                    prop_assert!(info.max_uses.is_none_or(|max| info.uses <= max));
                    let r = m.invites.iter().find(|r| r.0 == info.id).unwrap();
                    prop_assert_eq!(info.uses, r.4);
                }
                // One knock per device, at most MAX_KNOCKS, each through an invite that exists
                // and is not revoked.
                let ks = g.knocks();
                prop_assert!(ks.len() <= MAX_KNOCKS);
                for (i, k) in ks.iter().enumerate() {
                    prop_assert!(ks[i + 1..].iter().all(|o| o.peer != k.peer));
                    let r = m.invites.iter().find(|r| r.0 == k.invite).unwrap();
                    prop_assert!(!r.5);
                }
            }
        }
    }
}

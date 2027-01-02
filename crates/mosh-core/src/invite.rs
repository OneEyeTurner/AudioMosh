//! The host's door: invites, knocks, and the devices it let in, kicked or turned away.
//!
//! An invite is a random 128-bit token that only the host can check. The host keeps one record
//! per invite (policy, label, creation time, uses, revoked) and compares a guest's token against
//! every record in constant time. A guest who arrives through an invite that needs approval
//! knocks and waits until the host admits or denies it. See `docs/design/invites.md`.
//!
//! Pure like the rest of the core: the caller passes the time as `now_ms` (Unix milliseconds in
//! the engine) and draws each token itself. The gate never lets its clock run backwards, so one
//! time far in the future would expire every invite for good: the caller's clock must not jump
//! forward.

use std::collections::VecDeque;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::friend_invite::Invited;
use crate::ids::PeerId;
use crate::pass::{CLOCK_SKEW_MS, DiscordId, VerifiedPass};
use crate::room::Reject;
use crate::wire::{MAX_MEMBERS, valid_name};

/// Invites that still admit new people, besides those that set `shared_knocks`. Making one more
/// fails with [`InviteError::TooMany`].
pub const MAX_LIVE_INVITES: usize = 32;
/// Live invites that set `shared_knocks`, counted apart: the app makes them for Discord and its
/// invite panel hides them, so they never take a slot from the links the host makes. One is shown,
/// and a fresh one replaces it, so two are live for a moment.
pub const MAX_LIVE_SHARED: usize = 4;
/// Records kept in all, live or not. The oldest record that no longer admits anyone goes first.
pub const MAX_INVITE_RECORDS: usize = 64;
/// Guests waiting through any one invite, so a leaked link cannot take every slot. The invites
/// that share knocks count as one, and so do the friends who ask with no invite.
pub const MAX_KNOCKS_PER_INVITE: usize = 4;
/// Guests waiting for the host at once: a share for the friends who ask with no invite, one for
/// the invites that share knocks, and one that those two can never take, so it is always left for
/// the links the host makes, all of them together. Two full links take two shares, which leaves
/// one for everyone else.
pub const MAX_KNOCKS: usize = 3 * MAX_KNOCKS_PER_INVITE;
// A full table always holds a dead record with no guest waiting, which `Gate::create` prunes.
const _: () = assert!(MAX_INVITE_RECORDS - MAX_LIVE_INVITES - MAX_LIVE_SHARED > MAX_KNOCKS);
/// How long a knock waits for the host's answer.
pub const KNOCK_TIMEOUT_MS: u64 = 120_000;
/// How long a device the host denied is turned away before it may knock again.
pub const DENY_COOLDOWN_MS: u64 = 600_000;
pub const MIN_INVITE_TTL_MS: u64 = 60_000;
pub const MAX_INVITE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// A room holds at most 16 members, so more uses than that mean nothing.
pub const MAX_INVITE_USES: u16 = 16;
/// The longest label the host can give an invite, in characters.
pub const MAX_LABEL_CHARS: usize = 40;
/// Devices remembered in each set (admitted, kicked, denied, known). The oldest goes first.
pub const MAX_DEVICES: usize = 256;
/// Friends the gate holds. Discord allows an account 1000, so the whole list fits.
pub const MAX_FRIENDS: usize = 1024;
/// The most guests [`Gate::crowded_out`] counts, which stands for that many or more.
pub const MAX_CROWDED_OUT: usize = 10;
/// The least time between a change of [`Gate::crowded_out`] and the next, unless the host itself
/// takes a waiting guest off.
pub const CROWDED_OUT_EVERY_MS: u64 = 10_000;
/// How long after the last guest found every place taken the count goes back to zero. As long as
/// a knock waits, so by then every knock that held a place then has ended.
pub const CROWDED_OUT_MS: u64 = KNOCK_TIMEOUT_MS;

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
        // `black_box` asks the compiler not to turn the fold into an early exit. It is a hint,
        // not a guarantee, which is enough without a constant-time crate.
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

/// The 64-bit fingerprint the host's UI shows for a device, as four groups of hex:
/// `3fa2 c1d0 9b7e 44a1`. Only for people to read: every rule compares the full key.
pub fn fingerprint(peer: &PeerId) -> String {
    let hex: Vec<String> = peer.0[..8]
        .chunks(2)
        .map(|c| format!("{:02x}{:02x}", c[0], c[1]))
        .collect();
    hex.join(" ")
}

/// The host's handle for one invite. Never on the wire: the token identifies the invite there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InviteId(pub u32);

/// The token a friend of the host brings when a person asked to join a room the lobby shows and
/// there is no invite: the host lets the friend walk in or has them wait for its Admit, by its
/// own [`FriendsDoor`]. No invite ever has it: [`Gate::create`] refuses it. A member that comes back on its key brings
/// [`ON_KEY`](crate::wire::ON_KEY) instead, and never waits at a door it did not ask at.
pub const ASKING: InviteToken = InviteToken([0xff; 16]);

/// The host's handle for one waiting guest. A knock that replaces another gets a new id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KnockId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvitePolicy {
    /// How long the invite admits new people after it is made. `None`: until the room closes.
    pub ttl_ms: Option<u64>,
    /// How many people may join through it. `None`: no limit.
    pub max_uses: Option<u16>,
    /// A guest waits until the host admits it, unless its device is known.
    pub approval: bool,
    /// With `approval`, known devices wait too. Host-local, never on the wire: the invite
    /// Discord shows sets it, so every guest through it meets the host's Admit.
    pub always_ask: bool,
    /// Knocks through every invite that sets it count together against one
    /// [`MAX_KNOCKS_PER_INVITE`], as if through one invite. Host-local, never on the wire: the
    /// invites Discord shows set it, because a fresh one replaces the shown one and two can be
    /// live for a moment, so strangers who ask through Discord never hold more than one invite's
    /// share of the slots.
    pub shared_knocks: bool,
}

impl InvitePolicy {
    /// No expiry, no limit, no approval: what today's tickets give. The CLI hosts with it.
    pub const OPEN: InvitePolicy = InvitePolicy {
        ttl_ms: None,
        max_uses: None,
        approval: false,
        always_ask: false,
        shared_knocks: false,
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
    pub label: Option<String>,
    pub created_ms: u64,
    pub expires_ms: Option<u64>,
    pub max_uses: Option<u16>,
    pub uses: u16,
    pub approval: bool,
    pub status: InviteStatus,
}

/// What a waiting guest knocks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Invite(InviteId),
    /// No invite: a friend of the host who asked ([`Door::FriendKnock`]), with the Discord
    /// account the pass proved. The name on the knock is still the guest's own choice.
    Friend(DiscordId),
}

impl Via {
    pub fn invite(self) -> Option<InviteId> {
        match self {
            Via::Invite(id) => Some(id),
            Via::Friend(_) => None,
        }
    }
}

impl From<InviteId> for Via {
    fn from(id: InviteId) -> Self {
        Via::Invite(id)
    }
}

/// A guest waiting for the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    pub id: KnockId,
    pub peer: PeerId,
    pub name: String,
    pub via: Via,
    pub since_ms: u64,
    pub deadline_ms: u64,
    /// The host kicked this device earlier in the room, or a device of a Discord account
    /// this one had proved when it knocked.
    pub kicked_before: bool,
}

/// How a guest gets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// A device this room admitted before. It gets in on its key alone, whatever token it
    /// brings, and uses nothing. Call [`Gate::joined`] with `None` once `room::join` succeeds.
    Rejoin,
    /// Join now through this invite. Call [`Gate::joined`] once `room::join` succeeds.
    Join(InviteId),
    /// A friend of the host with a checked pass, who brought no invite that lets it join: join
    /// now, through no invite. It uses nothing and this door admits no device, so the friend
    /// comes back the same way, through its pass. Call [`Gate::joined`] with `None` once
    /// `room::join` succeeds.
    Friend,
    /// Knock through this invite and wait for the host.
    Knock(InviteId),
    /// A friend of the host with a checked pass who asked, while friends do not walk in: knock
    /// through no invite, as this account, and wait for the host.
    FriendKnock(DiscordId),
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
    #[error("the host denied this device a moment ago")]
    NotAdmitted,
    #[error("that name is not allowed")]
    BadName,
    /// Only a friend who would otherwise walk in is told. Anyone else learns nothing about who
    /// is in the room before the host admits them.
    #[error("the room is full")]
    Full,
}

impl Refusal {
    /// What the host sends for it. `None` for [`Refusal::Unknown`], which gets no message: the
    /// host closes the connection, so a stranger learns nothing about the room.
    pub fn reject(self) -> Option<Reject> {
        match self {
            Refusal::Unknown => None,
            Refusal::Revoked => Some(Reject::InviteRevoked),
            Refusal::UsedUp => Some(Reject::InviteUsedUp),
            Refusal::Expired => Some(Reject::InviteExpired),
            Refusal::TooManyKnocks => Some(Reject::TooManyKnocks),
            Refusal::NotAdmitted => Some(Reject::NotAdmitted),
            Refusal::BadName => Some(Reject::BadName),
            Refusal::Full => Some(Reject::RoomFull),
        }
    }

    fn of(status: InviteStatus) -> Option<Refusal> {
        match status {
            InviteStatus::Live => None,
            InviteStatus::Revoked => Some(Refusal::Revoked),
            InviteStatus::UsedUp => Some(Refusal::UsedUp),
            InviteStatus::Expired => Some(Refusal::Expired),
        }
    }
}

/// What [`Gate::invite_friend`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendInvite {
    /// The friend had no invite standing, and has one now.
    New,
    /// The friend's invite was standing already. Its time starts again.
    Renewed,
    /// Nothing: a member proved the friend's account, so the friend is in the room.
    InRoom,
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
    #[error("a label is 1 to 40 characters, with no control characters")]
    BadLabel,
    #[error("that token is already in use")]
    Duplicate,
}

/// What the handshake task checks before it hands a connection to the host actor: every token
/// the table holds with its invite's state, the devices denied a moment ago, and the members and
/// admitted devices. The actor publishes a fresh one whenever the gate or the members change.
/// It only turns away people the gate would turn away, for the same reason: the actor asks
/// [`Gate::enter`] again for everyone it lets through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoorList {
    invites: Vec<DoorEntry>,
    /// Devices that may rejoin on their key, each until its invite expires, or for good.
    devices: Vec<(PeerId, Option<u64>)>,
    denied: Vec<(PeerId, u64)>,
    friends: Friends,
    invited: Invited,
    clock: u64,
}

/// What the host's Discord friends get at the door when they bring no invite that lets them
/// in. The ids are the host's own friends list, so they prove nothing about a peer. Only a
/// [`VerifiedPass`] does.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum FriendsDoor {
    /// The host has not signed in: a pass changes nothing at the door.
    #[default]
    Shut,
    /// "Friends can walk in" is off: a friend knocks with no invite and waits for the host.
    Knock(Vec<u64>),
    /// "Friends can walk in" is on: a friend joins with no invite and no knock.
    WalkIn(Vec<u64>),
}

/// Leaves out the ids, which are not for logs.
impl std::fmt::Debug for FriendsDoor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FriendsDoor::Shut => f.write_str("Shut"),
            FriendsDoor::Knock(ids) => write!(f, "Knock({} ids)", ids.len()),
            FriendsDoor::WalkIn(ids) => write!(f, "WalkIn({} ids)", ids.len()),
        }
    }
}

/// [`FriendsDoor`] as the gate holds it. `ids` is `None` while the door is shut.
#[derive(Clone, Default, PartialEq, Eq)]
struct Friends {
    ids: Option<Arc<[u64]>>,
    walk_in: bool,
}

/// Leaves out the ids, which are not for logs.
impl std::fmt::Debug for Friends {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.ids, self.walk_in) {
            (Some(ids), true) => write!(f, "Friends({} ids walk in)", ids.len()),
            (Some(ids), false) => write!(f, "Friends({} ids knock)", ids.len()),
            (None, _) => f.write_str("Friends(off)"),
        }
    }
}

impl Friends {
    fn lists(&self, account: u64) -> bool {
        self.ids.as_ref().is_some_and(|ids| ids.contains(&account))
    }

    /// Whether `pass` is a friend's, for the device `peer`, in date at `now`.
    fn holds(&self, pass: Option<&VerifiedPass>, peer: &PeerId, now: u64) -> bool {
        account(pass, peer, now).is_some_and(|friend| self.lists(friend.get()))
    }
}

/// The Discord account that `pass` proves for the device `peer` at `now`. [`Pass::verify`]
/// already bound the pass to the connection's key and checked its dates. Both are checked again
/// here, because a pass is the one thing that lets a device in with no invite.
///
/// [`Pass::verify`]: crate::pass::Pass::verify
fn account(pass: Option<&VerifiedPass>, peer: &PeerId, now: u64) -> Option<DiscordId> {
    let pass = pass?;
    (pass.device() == *peer && now < pass.expires_at_ms().saturating_add(CLOCK_SKEW_MS))
        .then(|| pass.discord())
}

/// When the host sent the invite that stands at `now` for the account `pass` proves.
fn invited_since(
    invited: &Invited,
    pass: Option<&VerifiedPass>,
    peer: &PeerId,
    now: u64,
) -> Option<u64> {
    invited.since(account(pass, peer, now)?, now)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DoorEntry {
    token: InviteToken,
    revoked: bool,
    used_up: bool,
    expires_ms: Option<u64>,
}

impl DoorList {
    /// Whether `peer` may come back on its key alone now, whatever token it brings: a member, a
    /// device the host vouched for, or one whose link still admits it. A host answers a fail-over
    /// probe only from such a key.
    pub fn may_rejoin(&self, peer: &PeerId, now_ms: u64) -> bool {
        let now = now_ms.max(self.clock);
        self.devices
            .iter()
            .any(|(d, until)| d == peer && until.is_none_or(|u| now < u))
    }

    /// `Err(Unknown)`: close the connection without a word. Another `Err`: send that refusal.
    /// `Ok`: hand the connection to the actor. Compares against every token in constant time,
    /// with no early exit. The pass of a friend, or of an invited one, goes to the actor whatever
    /// the token: the list does not hold the kicks, so [`Gate::enter`] settles whether that
    /// friend walks in.
    pub fn check(
        &self,
        token: &InviteToken,
        peer: &PeerId,
        pass: Option<&VerifiedPass>,
        now_ms: u64,
    ) -> Result<(), Refusal> {
        let now = now_ms.max(self.clock);
        let mut found = None;
        for e in &self.invites {
            if e.token.ct_eq(token) {
                found = Some(e);
            }
        }
        if self.may_rejoin(peer, now)
            || self.friends.holds(pass, peer, now)
            || invited_since(&self.invited, pass, peer, now).is_some()
        {
            return Ok(());
        }
        let e = found.ok_or(Refusal::Unknown)?;
        if e.revoked {
            Err(Refusal::Revoked)
        } else if e.used_up {
            Err(Refusal::UsedUp)
        } else if e.expires_ms.is_some_and(|x| now >= x) {
            Err(Refusal::Expired)
        } else if self
            .denied
            .iter()
            .any(|(d, until)| d == peer && now < *until)
        {
            Err(Refusal::NotAdmitted)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone)]
struct Record {
    id: InviteId,
    token: InviteToken,
    policy: InvitePolicy,
    label: Option<String>,
    created_ms: u64,
    uses: u16,
    revoked: bool,
}

impl Record {
    fn expires_ms(&self) -> Option<u64> {
        self.policy
            .ttl_ms
            .map(|t| self.created_ms.saturating_add(t))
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
            label: self.label.clone(),
            created_ms: self.created_ms,
            expires_ms: self.expires_ms(),
            max_uses: self.policy.max_uses,
            uses: self.uses,
            approval: self.policy.approval,
            status: self.status(now_ms),
        }
    }
}

/// At most [`MAX_DEVICES`] devices, each with a value, newest last. A full set forgets the
/// oldest.
#[derive(Debug, Clone)]
struct Devices<T>(VecDeque<(PeerId, T)>);

impl<T> Default for Devices<T> {
    fn default() -> Self {
        Devices(VecDeque::new())
    }
}

impl<T> Devices<T> {
    fn get(&self, peer: &PeerId) -> Option<&T> {
        self.0.iter().find(|(p, _)| p == peer).map(|(_, v)| v)
    }
    fn contains(&self, peer: &PeerId) -> bool {
        self.get(peer).is_some()
    }
    /// Adds `peer` as the newest, replacing any entry it had.
    fn insert(&mut self, peer: PeerId, value: T) {
        self.remove(&peer);
        if self.0.len() >= MAX_DEVICES {
            self.0.pop_front();
        }
        self.0.push_back((peer, value));
    }
    fn remove(&mut self, peer: &PeerId) -> Option<T> {
        let i = self.0.iter().position(|(p, _)| p == peer)?;
        self.0.remove(i).map(|(_, v)| v)
    }
    fn retain(&mut self, mut keep: impl FnMut(&PeerId, &T) -> bool) {
        self.0.retain(|(p, v)| keep(p, v));
    }
    fn peers(&self) -> impl Iterator<Item = PeerId> + '_ {
        self.0.iter().map(|(p, _)| *p)
    }
}

#[derive(Debug, Clone, Copy)]
struct Admitted {
    /// The invite that let it in. `None` for a device vouched for with [`Gate::vouch`].
    via: Option<InviteId>,
    /// The host admitted it by hand, now or in an earlier room: it was known when it joined.
    vouched: bool,
}

/// The guests who could not knock because every place was taken, for a count the host sees. It
/// keeps keys only to count a guest that tries again once, and never shows them.
#[derive(Debug, Clone, Default)]
struct Crowd {
    /// At most [`MAX_CROWDED_OUT`] devices.
    devices: Vec<PeerId>,
    /// When a guest was last crowded out.
    last_ms: u64,
    /// The count the host sees, which follows `devices` at most once per
    /// [`CROWDED_OUT_EVERY_MS`].
    shown: u8,
    /// When `shown` last changed.
    shown_ms: Option<u64>,
}

impl Crowd {
    fn add(&mut self, peer: PeerId, now: u64) {
        self.last_ms = now;
        if self.devices.len() < MAX_CROWDED_OUT && !self.devices.contains(&peer) {
            self.devices.push(peer);
        }
    }

    /// The host made room, and sees that at once.
    fn clear(&mut self, now: u64) {
        self.devices.clear();
        self.show(now);
    }

    fn settle(&mut self, anyone_waits: bool, now: u64) {
        if !anyone_waits || now.saturating_sub(self.last_ms) >= CROWDED_OUT_MS {
            self.devices.clear();
        }
        let due = |at: u64| now.saturating_sub(at) >= CROWDED_OUT_EVERY_MS;
        if self.shown_ms.is_none_or(due) {
            self.show(now);
        }
    }

    fn show(&mut self, now: u64) {
        let count = self.devices.len() as u8;
        if self.shown != count {
            self.shown = count;
            self.shown_ms = Some(now);
        }
    }
}

/// The host's invites, the guests waiting, and the devices it admitted, kicked, denied or knows.
#[derive(Debug, Clone, Default)]
pub struct Gate {
    records: Vec<Record>,
    knocks: Vec<Knock>,
    /// Devices this room let in, each with the invite that did and whether the host vouched.
    admitted: Devices<Admitted>,
    /// Devices the host kicked, each with the gate's clock at that moment.
    kicked: Devices<u64>,
    /// Devices the host denied, each with the time it may knock again.
    denied: Devices<u64>,
    /// Devices the host admitted by hand, in this room or an earlier one. They skip the knock
    /// through a live invite. The host's app keeps them between rooms.
    known: Devices<()>,
    friends: Friends,
    /// The friends the host invited who have not come in yet. A kick or a denial of an account
    /// drops an invite no newer than it, so one that stands outranks every mark against its
    /// account.
    invited: Invited,
    /// Every Discord account each device proved with a pass, oldest first, so a kick or a
    /// denial of the device also shuts those accounts out of the friend door. At most
    /// [`MAX_DEVICES`] pairs; those of members and waiting guests are forgotten last.
    accounts: VecDeque<(PeerId, u64)>,
    /// Accounts with a kicked device, oldest first, at most [`MAX_DEVICES`]. Only
    /// [`Gate::admit`] takes one out, and [`Gate::joined`] for a friend the host invited since.
    kicked_accounts: VecDeque<u64>,
    /// Accounts with a denied device, each with the time it may knock again.
    denied_accounts: VecDeque<(u64, u64)>,
    /// Accounts that joined on a friend invite, each with when the host sent it, oldest first, at
    /// most [`MAX_DEVICES`]. A device's older kick or denial no longer reaches the account.
    forgiven: VecDeque<(u64, u64)>,
    /// The kicked accounts each waiting knock's device had proved when it knocked: what the
    /// host's Admit of that knock forgives, and why its card says "was kicked".
    forgivable: Vec<(KnockId, u64)>,
    crowd: Crowd,
    /// The highest `now_ms` seen.
    clock: u64,
    next_invite: u32,
    next_knock: u32,
}

impl Gate {
    /// Makes an invite. The caller draws `token` from a secure random source.
    pub fn create(
        &mut self,
        token: InviteToken,
        policy: InvitePolicy,
        label: Option<String>,
        now_ms: u64,
    ) -> Result<InviteId, InviteError> {
        let now = self.advance(now_ms);
        // A friend who asks brings it with no invite, so an invite that had it would let in
        // everyone who asks.
        if token.ct_eq(&ASKING) {
            return Err(InviteError::Duplicate);
        }
        if policy
            .ttl_ms
            .is_some_and(|t| !(MIN_INVITE_TTL_MS..=MAX_INVITE_TTL_MS).contains(&t))
        {
            return Err(InviteError::BadTtl);
        }
        if policy
            .max_uses
            .is_some_and(|u| !(1..=MAX_INVITE_USES).contains(&u))
        {
            return Err(InviteError::BadUses);
        }
        if label.as_deref().is_some_and(|l| {
            l.is_empty() || l.chars().count() > MAX_LABEL_CHARS || l.chars().any(char::is_control)
        }) {
            return Err(InviteError::BadLabel);
        }
        if self.find(&token).is_some() {
            return Err(InviteError::Duplicate);
        }
        let shared = policy.shared_knocks;
        let live = self
            .records
            .iter()
            .filter(|r| r.policy.shared_knocks == shared && r.status(now) == InviteStatus::Live)
            .count();
        if live
            >= if shared {
                MAX_LIVE_SHARED
            } else {
                MAX_LIVE_INVITES
            }
        {
            return Err(InviteError::TooMany);
        }
        if self.records.len() >= MAX_INVITE_RECORDS {
            // At most MAX_LIVE_INVITES + MAX_LIVE_SHARED are live, so more than MAX_KNOCKS are
            // dead, and at most MAX_KNOCKS of those have a guest waiting.
            // Records stay in creation order, so the first dead one without a knock is the
            // oldest. A record with a knock stays, so the knock's card never names a missing
            // invite.
            let dead = self
                .records
                .iter()
                .position(|r| {
                    r.status(now) != InviteStatus::Live
                        && !self.knocks.iter().any(|k| k.via == Via::Invite(r.id))
                })
                .expect("a full table holds a dead record without a knock");
            self.records.remove(dead);
        }
        let id = InviteId(self.next_invite);
        self.next_invite = self.next_invite.wrapping_add(1);
        self.records.push(Record {
            id,
            token,
            policy,
            label,
            created_ms: now,
            uses: 0,
            revoked: false,
        });
        Ok(id)
    }

    /// Stops `id` from admitting anyone new, and drops its knocks, which it returns so the
    /// caller can answer them. The devices it admitted that are not among `members` are
    /// forgotten, so they cannot come back on their keys. Members stay.
    pub fn revoke(&mut self, id: InviteId, members: &[PeerId]) -> Vec<Knock> {
        let Some(r) = self.records.iter_mut().find(|r| r.id == id) else {
            return Vec::new();
        };
        r.revoked = true;
        self.admitted
            .retain(|p, a| a.via != Some(id) || members.contains(p));
        let gone = self.take_knocks(|k| k.via == Via::Invite(id));
        if !gone.is_empty() {
            self.crowd.clear(self.clock);
        }
        gone
    }

    /// Makes `id` expire at `now_ms`, unless it expires sooner, for an invite that a fresh one
    /// replaces. As with any expiry, it admits no one new, a device the host vouched for that
    /// came through it still gets back in on its key, and a knock already waiting on it waits
    /// for the host's answer. [`Gate::revoke`] would forget the device and refuse the knock.
    /// Returns whether the invite exists.
    pub fn retire(&mut self, id: InviteId, now_ms: u64) -> bool {
        let now = self.advance(now_ms);
        let Some(r) = self.records.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        let left = now.saturating_sub(r.created_ms);
        r.policy.ttl_ms = Some(r.policy.ttl_ms.map_or(left, |t| t.min(left)));
        true
    }

    /// [`Gate::revoke`] for every invite. Every admitted device not among `members` is
    /// forgotten, and so is every friend invite.
    pub fn revoke_all(&mut self, members: &[PeerId]) -> Vec<Knock> {
        self.records.iter_mut().for_each(|r| r.revoked = true);
        self.admitted.retain(|p, _| members.contains(p));
        self.invited = Invited::default();
        self.crowd.clear(self.clock);
        std::mem::take(&mut self.knocks)
    }

    /// Whether `token`'s invite could let someone in without a knock. Not for a token of no
    /// invite, which lets nobody in.
    pub fn skips_the_knock(&self, token: &InviteToken) -> bool {
        self.find(token).is_some_and(|i| {
            let policy = &self.records[i].policy;
            !(policy.approval && policy.always_ask)
        })
    }

    /// Turns approval on or off for an invite already made, and never off for one that always
    /// asks. Turning it on forgets the devices
    /// the invite let in without the host's say that are not among `members`, so they knock
    /// too. Knocks already waiting stay until the host answers them. Returns whether the invite
    /// exists.
    pub fn set_approval(&mut self, id: InviteId, approval: bool, members: &[PeerId]) -> bool {
        let Some(r) = self.records.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        if r.policy.always_ask && !approval {
            return false;
        }
        r.policy.approval = approval;
        if approval {
            self.admitted
                .retain(|p, a| a.via != Some(id) || a.vouched || members.contains(p));
        }
        true
    }

    /// Decides how `peer`, presenting `token`, gets in, checked in this order:
    ///
    /// 1. A member rejoins, and so does an admitted device the host vouched for, or whose
    ///    invite has not expired, been revoked or been pruned, whatever token it brings. A
    ///    used-up invite still counts, so the friend of a one-person link gets back in.
    /// 2. A live invite that lets this device join without a knock is used, pass or no pass.
    /// 3. Otherwise a friend walks in: `pass` is in date and for this device, its Discord
    ///    account is on the list of [`Gate::set_friends`], the device was neither kicked nor
    ///    denied in the last 10 minutes, and no device that ever proved the same account was
    ///    kicked since the host last admitted one, or denied in the last 10 minutes. It needs
    ///    no invite and never knocks. If the room is full it is refused at once with
    ///    [`Refusal::Full`].
    ///    A friend the host invited ([`Gate::invite_friend`]) walks in too, listed or not. The
    ///    invite outranks what came before it: this device's kick or denial, and its account's,
    ///    here and in rule 2. A device kicked or denied since the invite is not let in by it.
    /// 4. A kicked device knocks through a live invite it brought, and so does a device the host
    ///    does not know through an invite with approval.
    /// 5. Otherwise a friend who brings [`ASKING`] knocks through no invite
    ///    ([`Door::FriendKnock`]): the friend of rule 3, by the same tests, while the list is
    ///    [`FriendsDoor::Knock`]. So a friend with no link reaches the host's Admit when a
    ///    person asks, and nobody else does. A device that comes back on its key never knocks.
    /// 6. Otherwise the token must be known, and its invite live.
    /// 7. A device denied in the last 10 minutes is turned away.
    ///
    /// Only rules 3 and 5 read `pass`, so a pass never gets a device in, or keeps it out, but
    /// by them. A kick binds an account at the friend door alone: a device that shows no pass
    /// is one more device, as a kicked person with a new key always was.
    ///
    /// `pass` is the caller's checked pass for this connection, `None` for a guest who brought
    /// none or whose pass failed [`Pass::verify`](crate::pass::Pass::verify).
    /// `members` are the room's members' keys; the caller never lets its own key this far.
    /// Changes nothing but the clock and what the gate knows of the pass's account: a knock is
    /// added by [`Gate::knock`], and [`Gate::joined`] counts a use, uses up a friend invite and
    /// forgives what came before it. `token` is compared against every record in constant time,
    /// with no early exit.
    pub fn enter(
        &mut self,
        token: &InviteToken,
        peer: PeerId,
        pass: Option<&VerifiedPass>,
        members: &[PeerId],
        now_ms: u64,
    ) -> Result<Door, Refusal> {
        let now = self.advance(now_ms);
        let found = self.find(token);
        let account = account(pass, &peer, now);
        let invited = invited_since(&self.invited, pass, &peer, now)
            .is_some_and(|since| !self.turned_away_since(&peer, since));
        if let Some(friend) = account {
            self.note_account(peer, friend, members, now);
        }
        if members.contains(&peer) || self.rejoins(&peer, now) {
            return Ok(Door::Rejoin);
        }
        let through_invite = self.through_invite(found, &peer, invited, now);
        let listed = account.filter(|friend| {
            let id = friend.get();
            self.friends.lists(id)
                && !self.kicked_accounts.contains(&id)
                && !self.is_cooling(id, now)
                && !self.kicked.contains(&peer)
                && !self.is_denied(&peer, now)
        });
        let walks_in = invited || (listed.is_some() && self.friends.walk_in);
        match through_invite {
            // A usable link is used, so its use is counted and the device is admitted.
            Ok(Door::Join(id)) => Ok(Door::Join(id)),
            _ if walks_in && members.len() >= MAX_MEMBERS => Err(Refusal::Full),
            _ if walks_in => Ok(Door::Friend),
            Err(refusal) => match listed {
                Some(friend) if token.ct_eq(&ASKING) => Ok(Door::FriendKnock(friend)),
                _ => Err(refusal),
            },
            other => other,
        }
    }

    /// Rules 4 to 6 of [`Gate::enter`]. For a guest the host has `invited` since it turned them
    /// away, the kick and the denial do not count.
    fn through_invite(
        &self,
        found: Option<usize>,
        peer: &PeerId,
        invited: bool,
        now: u64,
    ) -> Result<Door, Refusal> {
        let r = &self.records[found.ok_or(Refusal::Unknown)?];
        if let Some(refusal) = Refusal::of(r.status(now)) {
            return Err(refusal);
        }
        if !invited && self.is_denied(peer, now) {
            return Err(Refusal::NotAdmitted);
        }
        let ask = r.policy.approval && (r.policy.always_ask || !self.known.contains(peer));
        if (!invited && self.kicked.contains(peer)) || ask {
            Ok(Door::Knock(r.id))
        } else {
            Ok(Door::Join(r.id))
        }
    }

    /// Remembers that `peer` proved `account`. Nothing a device sends later takes it back: a
    /// member that comes back signed out, or as another account, is still kicked as this one.
    /// A full set forgets the oldest pair whose device is neither a member nor waiting, so
    /// no other device can push out the account of one the host is about to kick or deny. An
    /// account first proved by a device that is kicked, or denied right now, is shut out with
    /// it, unless that set is full: only the host's own kick or denial pushes an older one out.
    /// A kick or a denial from before an invite the account joined on stays with the device, and
    /// one from after a standing invite drops that invite.
    fn note_account(&mut self, peer: PeerId, friend: DiscordId, members: &[PeerId], now: u64) {
        let account = friend.get();
        if self.accounts.contains(&(peer, account)) {
            return;
        }
        let forgiven = self.forgiven.iter().find(|(id, _)| *id == account);
        let since = forgiven.map_or(0, |(_, at)| *at);
        if self.kicked_since(&peer, since) && self.kicked_accounts.len() < MAX_DEVICES {
            self.kick_account(account);
        }
        let denied_until = self.denied_since(&peer, since).filter(|until| now < *until);
        if let Some(until) = denied_until
            && self.denied_accounts.len() < MAX_DEVICES
        {
            self.deny_account(account, until);
        }
        let invited = self.invited.since(friend, now);
        if invited.is_some_and(|since| self.turned_away_since(&peer, since)) {
            self.uninvite_friend(friend);
        }
        if self.accounts.len() >= MAX_DEVICES {
            let held = |p: &PeerId| members.contains(p) || self.knocks.iter().any(|k| k.peer == *p);
            let i = self.accounts.iter().position(|(p, _)| !held(p));
            self.accounts.remove(i.unwrap_or(0));
        }
        self.accounts.push_back((peer, account));
    }

    /// Whether the host kicked or denied `peer` at `since` or later.
    fn turned_away_since(&self, peer: &PeerId, since: u64) -> bool {
        self.kicked_since(peer, since) || self.denied_since(peer, since).is_some()
    }

    fn kicked_since(&self, peer: &PeerId, since: u64) -> bool {
        self.kicked.get(peer).is_some_and(|at| *at >= since)
    }

    /// When the denial of `peer` ends, if the host made it at `since` or later.
    fn denied_since(&self, peer: &PeerId, since: u64) -> Option<u64> {
        let until = self.denied.get(peer).copied()?;
        (until >= since.saturating_add(DENY_COOLDOWN_MS)).then_some(until)
    }

    /// Drops every mark against `peer` and `account`, for good: the host invited that friend at
    /// `since`, after it made them, and `peer` has joined.
    fn forgive(&mut self, peer: &PeerId, account: u64, since: u64) {
        self.kicked.remove(peer);
        self.denied.remove(peer);
        self.kicked_accounts.retain(|id| *id != account);
        self.denied_accounts.retain(|(id, _)| *id != account);
        self.forgiven.retain(|(id, _)| *id != account);
        if self.forgiven.len() >= MAX_DEVICES {
            self.forgiven.pop_front();
        }
        self.forgiven.push_back((account, since));
    }

    /// Shuts `account` out of the friend door.
    fn kick_account(&mut self, account: u64) {
        if self.kicked_accounts.contains(&account) {
            return;
        }
        if self.kicked_accounts.len() >= MAX_DEVICES {
            self.kicked_accounts.pop_front();
        }
        self.kicked_accounts.push_back(account);
    }

    /// Shuts `account` out until `until`, or until a later time it is already shut out to.
    fn deny_account(&mut self, account: u64, until: u64) {
        let held = self.denied_accounts.iter().find(|(id, _)| *id == account);
        let until = held.map_or(until, |(_, old)| until.max(*old));
        self.denied_accounts.retain(|(id, _)| *id != account);
        if self.denied_accounts.len() >= MAX_DEVICES {
            self.denied_accounts.pop_front();
        }
        self.denied_accounts.push_back((account, until));
    }

    /// The accounts `peer` proved.
    fn accounts_of(&self, peer: &PeerId) -> Vec<u64> {
        let of = self.accounts.iter().filter(|(p, _)| p == peer);
        of.map(|(_, id)| *id).collect()
    }

    fn is_cooling(&self, account: u64, now: u64) -> bool {
        self.denied_accounts
            .iter()
            .any(|(id, until)| *id == account && now < *until)
    }

    /// Adds a knock for `peer` through `via`, the invite of a [`Door::Knock`] or the friend of a
    /// [`Door::FriendKnock`], checked in this order: the invite is live,
    /// the name is valid, the device was not denied a moment ago, and the caps hold. Friends
    /// who knock through no invite count together as one invite does. Only a
    /// bad name is refused here: a taken name or a full room waits for the host's Admit, so a
    /// stranger with a leaked link learns nothing about who is in the room. A knock the same
    /// device had waiting is replaced and returned, so the caller can close it. The caps count
    /// every other knock. A guest the caps refuse counts in [`Gate::crowded_out`], unless the
    /// host sees a card of its device or its account already.
    pub fn knock(
        &mut self,
        peer: PeerId,
        name: String,
        via: impl Into<Via>,
        now_ms: u64,
    ) -> Result<(KnockId, Option<Knock>), Refusal> {
        let via = via.into();
        let now = self.advance(now_ms);
        let mut shared = false;
        if let Via::Invite(id) = via {
            let r = self.records.iter().find(|r| r.id == id);
            let r = r.ok_or(Refusal::Unknown)?;
            if let Some(refusal) = Refusal::of(r.status(now)) {
                return Err(refusal);
            }
            shared = r.policy.shared_knocks;
        }
        if !valid_name(&name) {
            return Err(Refusal::BadName);
        }
        // `room::join` stores the trimmed name too, so the card shows what Admit will use.
        let name = name.trim().to_owned();
        if self.is_denied(&peer, now) {
            return Err(Refusal::NotAdmitted);
        }
        let shares = |via: Via| {
            self.records
                .iter()
                .any(|r| Some(r.id) == via.invite() && r.policy.shared_knocks)
        };
        let others = || self.knocks.iter().filter(|k| k.peer != peer);
        // Friends who ask are one door, whichever accounts they are: none has an invite.
        let same_door = |k: &&Knock| k.via.invite() == via.invite() || (shared && shares(k.via));
        // One card for a friend's account, so its other devices cannot fill the friends' places.
        let same_friend = |k: &Knock| matches!(via, Via::Friend(_)) && k.via == via;
        if others().count() >= MAX_KNOCKS
            || others().filter(same_door).count() >= MAX_KNOCKS_PER_INVITE
            || others().any(same_friend)
        {
            if !self.knocks.iter().any(|k| k.peer == peer || same_friend(k)) {
                self.crowd.add(peer, now);
                self.crowd.settle(true, now);
            }
            return Err(Refusal::TooManyKnocks);
        }
        // The host sees this guest's card now, so it is no longer one who could not ask.
        self.crowd.devices.retain(|d| *d != peer);
        let replaced = self
            .knocks
            .iter()
            .position(|k| k.peer == peer)
            .map(|i| self.knocks.remove(i));
        let id = KnockId(self.next_knock);
        self.next_knock = self.next_knock.wrapping_add(1);
        let kicked_accounts: Vec<u64> = self
            .accounts_of(&peer)
            .into_iter()
            .filter(|account| self.kicked_accounts.contains(account))
            .collect();
        let kicked_before = self.kicked.contains(&peer) || !kicked_accounts.is_empty();
        self.forgivable
            .retain(|(k, _)| self.knocks.iter().any(|knock| knock.id == *k));
        self.forgivable
            .extend(kicked_accounts.into_iter().map(|account| (id, account)));
        self.knocks.push(Knock {
            id,
            peer,
            name,
            via,
            since_ms: now,
            deadline_ms: now.saturating_add(KNOCK_TIMEOUT_MS),
            kicked_before,
        });
        Ok((id, replaced))
    }

    /// Takes a knock out so the caller can join it, and remembers its device as known. The
    /// kicked accounts its device had proved when it knocked, which made its card say "was
    /// kicked", may walk in as friends again. Call
    /// [`Gate::joined`] once `room::join` succeeds. The device stays known even if `room::join`
    /// then fails, because the host vouched for it. A knock past its deadline that the next
    /// [`Gate::tick`] has not taken out yet can still be admitted: the host clicked in time.
    /// A friend who knocked through no invite is admitted as [`Gate::vouch`] admits, so it gets
    /// back in on its key and does not knock again in this room.
    pub fn admit(&mut self, id: KnockId) -> Option<Knock> {
        let knock = self.take_knock(id)?;
        self.crowd.clear(self.clock);
        if matches!(knock.via, Via::Friend(_)) {
            self.vouch([knock.peer]);
        }
        self.known.insert(knock.peer, ());
        let forgiven = |account: &u64| self.forgivable.contains(&(id, *account));
        self.kicked_accounts.retain(|account| !forgiven(account));
        Some(knock)
    }

    /// Takes a knock out because the host said no. Its device is turned away for
    /// [`DENY_COOLDOWN_MS`].
    pub fn deny(&mut self, id: KnockId, now_ms: u64) -> Option<Knock> {
        let now = self.advance(now_ms);
        let knock = self.take_knock(id)?;
        self.crowd.clear(now);
        let until = now.saturating_add(DENY_COOLDOWN_MS);
        self.denied.insert(knock.peer, until);
        let accounts = self.accounts_of(&knock.peer);
        self.invited.retain(|f| !accounts.contains(&f.get()));
        for account in accounts {
            self.deny_account(account, until);
        }
        Some(knock)
    }

    /// Takes a knock out because its guest gave up or its connection closed.
    pub fn cancel(&mut self, id: KnockId) -> Option<Knock> {
        self.take_knock(id)
    }

    /// Moves the clock on: takes out the knocks whose deadline has passed and forgets denials
    /// that are over. The host calls it on every tick.
    pub fn tick(&mut self, now_ms: u64) -> Vec<Knock> {
        let now = self.advance(now_ms);
        self.denied.retain(|_, until| now < *until);
        self.denied_accounts.retain(|(_, until)| now < *until);
        let late = self.take_knocks(|k| now >= k.deadline_ms);
        self.crowd.settle(!self.knocks.is_empty(), now);
        late
    }

    /// Records that `peer` joined the room: `via` is the invite of a [`Door::Join`], `None` for
    /// a [`Door::Rejoin`]. The device is admitted from now on and loses any kicked mark. A use
    /// of `via` is counted unless the device was already admitted through it.
    ///
    /// `pass` is the checked pass of the connection that took the seat: the one [`Gate::enter`]
    /// read when it arrived, or when it knocked. If the host invited that pass's account, the
    /// kicks and denials of that account and this device from before the invite are forgiven for
    /// good. An account the device proved on another connection is forgiven nothing, because
    /// someone else may sit there now. Its invite is used up all the same, so that no second
    /// device gets in on it.
    ///
    /// Returns the knocks the caller must close: first the device's own, if it was knocking
    /// through another invite, then, when this took the invite's last use, its other knocks.
    pub fn joined(
        &mut self,
        peer: PeerId,
        via: Option<InviteId>,
        pass: Option<&VerifiedPass>,
    ) -> Vec<Knock> {
        let mut gone = self.take_knocks(|k| k.peer == peer);
        self.kicked.remove(&peer);
        let accounts = self.accounts_of(&peer);
        if let Some(friend) = pass.map(VerifiedPass::discord)
            && let Some(since) = self.invited.since(friend, self.clock)
        {
            self.forgive(&peer, friend.get(), since);
        }
        self.invited.retain(|f| !accounts.contains(&f.get()));
        let vouched = self.known.contains(&peer);
        let before = self.admitted.remove(&peer);
        let fresh = match (before, via) {
            (Some(a), Some(id)) if a.via != Some(id) => Some(id),
            (None, Some(id)) => Some(id),
            _ => None,
        };
        let entry = match (before, fresh) {
            (Some(a), None) => Admitted {
                via: a.via,
                vouched: a.vouched || vouched,
            },
            (before, Some(id)) => Admitted {
                via: Some(id),
                vouched: before.is_some_and(|a| a.vouched) || vouched,
            },
            (None, None) => return gone,
        };
        if self.admitted.0.len() >= MAX_DEVICES {
            self.evict_admitted();
        }
        self.admitted.insert(peer, entry);
        let Some(id) = fresh else {
            return gone;
        };
        let Some(r) = self.records.iter_mut().find(|r| r.id == id) else {
            return gone;
        };
        r.uses = r.uses.saturating_add(1);
        if r.policy.max_uses.is_some_and(|m| r.uses >= m) {
            gone.extend(self.take_knocks(|k| k.via == Via::Invite(id)));
        }
        gone
    }

    /// Records that the host kicked `peer`: it is no longer admitted or known, and it must
    /// knock to come back, even through an invite without approval. No device walks in as a
    /// friend on a Discord account `peer` ever proved, until the host admits a knock of a
    /// device that proved it.
    pub fn kicked(&mut self, peer: PeerId) {
        self.admitted.remove(&peer);
        self.known.remove(&peer);
        self.kicked.insert(peer, self.clock);
        let accounts = self.accounts_of(&peer);
        self.invited.retain(|f| !accounts.contains(&f.get()));
        for account in accounts {
            self.kick_account(account);
        }
    }

    /// Admits `devices` as if the host had vouched for each, through no invite: they rejoin on
    /// their keys alone, with any token, until a kick or [`Gate::revoke_all`] forgets them. A
    /// host that took over a room calls it before it accepts anyone, with the members of the
    /// state it took over, the host it took over from and the members it lost
    /// (`docs/design/host-migration.md`). Unlike [`Gate::admit`] it does not make them known,
    /// so the app does not save them. A device this gate has kicked is skipped. The set holds
    /// [`MAX_DEVICES`], so past that the oldest are forgotten, far more than a room seats.
    pub fn vouch(&mut self, devices: impl IntoIterator<Item = PeerId>) {
        for peer in devices {
            if self.kicked.contains(&peer) {
                continue;
            }
            let entry = Admitted {
                via: None,
                vouched: true,
            };
            self.admitted.remove(&peer);
            if self.admitted.0.len() >= MAX_DEVICES {
                self.evict_admitted();
            }
            self.admitted.insert(peer, entry);
        }
    }

    /// Replaces the known devices, as the host's app loaded them. Keeps the last
    /// [`MAX_DEVICES`]. Devices already admitted in this room keep their vouched mark, so
    /// forgetting a device here does not lock out a friend who is in the room or just left.
    pub fn set_known(&mut self, devices: impl IntoIterator<Item = PeerId>) {
        self.known = Devices::default();
        for peer in devices {
            self.known.insert(peer, ());
        }
    }

    /// Sets what the host's Discord friends get at the door. Keeps the first [`MAX_FRIENDS`]
    /// ids. It changes nothing for anyone in the room or waiting: to remove a member, kick it.
    pub fn set_friends(&mut self, door: FriendsDoor) {
        let (ids, walk_in) = match door {
            FriendsDoor::Shut => (None, false),
            FriendsDoor::Knock(ids) => (Some(ids), false),
            FriendsDoor::WalkIn(ids) => (Some(ids), true),
        };
        self.friends = Friends {
            ids: ids.map(|mut ids| {
                ids.truncate(MAX_FRIENDS);
                ids.into()
            }),
            walk_in,
        };
    }

    /// Lets the Discord friend `friend` in with no link and no knock for
    /// [`INVITE_TTL_MS`](crate::friend_invite::INVITE_TTL_MS), or until one device of theirs
    /// joins, whatever [`Gate::set_friends`] says. See [`Gate::enter`] for what it outranks.
    /// `members` are the room's members' keys: a friend one of them proved to be is in already,
    /// and an invite would only let a second device of theirs in.
    pub fn invite_friend(
        &mut self,
        friend: DiscordId,
        members: &[PeerId],
        now_ms: u64,
    ) -> FriendInvite {
        let now = self.advance(now_ms);
        let proved =
            |(peer, account): &(PeerId, u64)| *account == friend.get() && members.contains(peer);
        if self.accounts.iter().any(proved) {
            return FriendInvite::InRoom;
        }
        let standing = self.invited.admits(friend, now);
        self.invited.invite(friend, now);
        if standing {
            FriendInvite::Renewed
        } else {
            FriendInvite::New
        }
    }

    /// Takes back an invite that did not reach `friend`. What it would have forgiven stays.
    pub fn uninvite_friend(&mut self, friend: DiscordId) {
        self.invited.retain(|f| f != friend);
    }

    /// The friends invited and not yet in, the one invited longest ago first.
    pub fn invited(&self, now_ms: u64) -> Vec<DiscordId> {
        self.invited.pending(now_ms.max(self.clock))
    }

    /// The known devices, oldest first, for the host's app to save.
    pub fn known(&self) -> Vec<PeerId> {
        self.known.peers().collect()
    }

    pub fn is_admitted(&self, peer: &PeerId) -> bool {
        self.admitted.contains(peer)
    }

    /// What the handshake task checks before the actor sees a connection. `members` are the
    /// room's members' keys.
    pub fn door_list(&self, members: &[PeerId]) -> DoorList {
        let now = self.clock;
        DoorList {
            invites: self
                .records
                .iter()
                .map(|r| DoorEntry {
                    token: r.token,
                    revoked: r.revoked,
                    used_up: r.policy.max_uses.is_some_and(|m| r.uses >= m),
                    expires_ms: r.expires_ms(),
                })
                .collect(),
            devices: members
                .iter()
                .map(|p| (*p, None))
                .chain(
                    self.admitted
                        .0
                        .iter()
                        .filter_map(|(p, a)| self.rejoins_until(a).map(|until| (*p, until))),
                )
                .collect(),
            denied: self
                .denied
                .0
                .iter()
                .filter(|(_, until)| now < *until)
                .copied()
                .collect(),
            friends: self.friends.clone(),
            invited: self.invited.clone(),
            clock: now,
        }
    }

    /// Every record, oldest first, as the host's UI shows it.
    pub fn invites(&self, now_ms: u64) -> Vec<InviteInfo> {
        let now = now_ms.max(self.clock);
        self.records.iter().map(|r| r.info(now)).collect()
    }

    /// The waiting guests, oldest first.
    pub fn knocks(&self) -> &[Knock] {
        &self.knocks
    }

    /// How many guests could not knock because every place, or every place at their door, was
    /// taken. It stops at [`MAX_CROWDED_OUT`]. It is a count alone, because a refused guest is
    /// anyone with a link and a free key. It changes at most once per [`CROWDED_OUT_EVERY_MS`],
    /// except that it is zero as soon as the host admits or denies a guest, or turns off a link
    /// someone waits on. It also goes back to zero once nobody waits, or after
    /// [`CROWDED_OUT_MS`] with no such guest.
    pub fn crowded_out(&self) -> u8 {
        self.crowd.shown
    }

    /// The token of a live invite, so the host can copy its link again. `None` for an invite
    /// that no longer admits anyone, or that does not exist.
    pub fn token(&self, id: InviteId, now_ms: u64) -> Option<InviteToken> {
        let now = now_ms.max(self.clock);
        self.records
            .iter()
            .find(|r| r.id == id && r.status(now) == InviteStatus::Live)
            .map(|r| r.token)
    }

    /// The invite that **Copy invite link** may hand out again for `policy` and `label`: the
    /// newest live one with exactly those settings that admits more than one person and has at
    /// least a quarter of its lifetime left. `None` means make a new one.
    pub fn reusable(
        &self,
        policy: InvitePolicy,
        label: Option<&str>,
        now_ms: u64,
    ) -> Option<InviteId> {
        let now = now_ms.max(self.clock);
        if policy.max_uses == Some(1) {
            return None;
        }
        self.records
            .iter()
            .rev()
            .find(|r| {
                r.policy == policy
                    && r.label.as_deref() == label
                    && r.status(now) == InviteStatus::Live
                    && r.expires_ms().is_none_or(|e| {
                        let ttl = r.policy.ttl_ms.unwrap_or(0);
                        e.saturating_sub(now) >= ttl / 4
                    })
            })
            .map(|r| r.id)
    }

    /// Forgets one admitted device to make room: the oldest that can no longer rejoin, else
    /// the oldest the host did not vouch for, else the oldest.
    fn evict_admitted(&mut self) {
        let clock = self.clock;
        let devices = &self.admitted.0;
        let lapsed = devices.iter().position(|(_, a)| {
            self.rejoins_until(a)
                .is_none_or(|until| until.is_some_and(|u| clock >= u))
        });
        let unvouched = || devices.iter().position(|(_, a)| !a.vouched);
        let i = lapsed.or_else(unvouched).unwrap_or(0);
        self.admitted.0.remove(i);
    }

    fn advance(&mut self, now_ms: u64) -> u64 {
        self.clock = self.clock.max(now_ms);
        self.clock
    }

    /// Whether an admitted device gets back in on its key at `now`.
    fn rejoins(&self, peer: &PeerId, now: u64) -> bool {
        self.admitted
            .get(peer)
            .and_then(|a| self.rejoins_until(a))
            .is_some_and(|until| until.is_none_or(|u| now < u))
    }

    /// Until when an admitted device gets back in on its key: `Some(None)` for good when the
    /// host vouched for it, else until its invite expires. `None` once its invite was revoked
    /// or pruned.
    fn rejoins_until(&self, a: &Admitted) -> Option<Option<u64>> {
        if a.vouched {
            return Some(None);
        }
        self.records
            .iter()
            .find(|r| Some(r.id) == a.via && !r.revoked)
            .map(Record::expires_ms)
    }

    fn is_denied(&self, peer: &PeerId, now: u64) -> bool {
        self.denied.get(peer).is_some_and(|until| now < *until)
    }

    /// The index of the record whose token matches. Compares against every record, so the
    /// time taken does not depend on which one matches or how many bytes of a wrong token are
    /// right.
    fn find(&self, token: &InviteToken) -> Option<usize> {
        let mut found = None;
        for (i, r) in self.records.iter().enumerate() {
            if r.token.ct_eq(token) {
                found = Some(i);
            }
        }
        found
    }

    fn take_knock(&mut self, id: KnockId) -> Option<Knock> {
        let i = self.knocks.iter().position(|k| k.id == id)?;
        Some(self.knocks.remove(i))
    }

    fn take_knocks(&mut self, pred: impl Fn(&Knock) -> bool) -> Vec<Knock> {
        let (taken, kept) = std::mem::take(&mut self.knocks)
            .into_iter()
            .partition(|k| pred(k));
        self.knocks = kept;
        taken
    }
}

#[cfg(test)]
mod tests;

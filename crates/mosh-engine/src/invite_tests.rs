//! Invites over real loopback connections: each refusal, the knock and its races, rejoins on a
//! key, and a host that vouches for a room it took over. The gate's clock is a test clock, so
//! expiry and knock timeouts need no waiting.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Result;
use iroh::endpoint::Connection;
use iroh::{Endpoint, SecretKey};
use mosh_core::avatar::Avatar;
use mosh_core::ids::PeerAddr;
use mosh_core::ids::PeerId;
use mosh_core::invite::{
    FriendsDoor, InviteId, InvitePolicy, InviteStatus, InviteToken, KNOCK_TIMEOUT_MS, KnockId,
    MAX_KNOCKS_PER_INVITE,
};
use mosh_core::pass::{DiscordId, KeyId, Pass, ServiceKey};
use mosh_core::room::{Profile, Reject, RoomState, succession};
use mosh_core::wire::{ALPN_31, FrameDecoder, GuestMsg, HostMsg, MAX_MEMBERS, Version};
use tokio::sync::oneshot;

use crate::ctl::{read_msg, write_msg};
use crate::host::{Clock, GateView, wall_clock};
use crate::{FriendBook, FriendLink, Lobby, Relays, Room, RoomEvent, RoomTicket, bind};

const WAIT: Duration = Duration::from_secs(5);
const T0: u64 = 1_800_000_000_000;
const MINUTE: u64 = 60_000;

const OPEN: InvitePolicy = InvitePolicy {
    approval: false,
    ..ASK
};

const ASK: InvitePolicy = InvitePolicy {
    ttl_ms: None,
    max_uses: None,
    approval: true,
    always_ask: false,
    shared_knocks: false,
};

struct TestClock(Arc<AtomicU64>);

impl TestClock {
    fn new() -> (TestClock, Clock) {
        let t = Arc::new(AtomicU64::new(T0));
        let read = t.clone();
        (TestClock(t), Arc::new(move || read.load(Ordering::Relaxed)))
    }
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::Relaxed);
    }
}

async fn endpoint(key: &SecretKey) -> Endpoint {
    bind(key.clone(), Relays::Disabled).await.unwrap()
}

async fn host_at(clock: Clock, vouched: Vec<PeerId>) -> Room {
    let ep = endpoint(&SecretKey::generate()).await;
    Room::start_host(ep, "host".into(), vouched, clock, &[])
        .await
        .unwrap()
}

/// A pass service whose key a test host pins.
struct Service(SecretKey);

impl Service {
    const KEY: KeyId = KeyId(1);

    fn new() -> Service {
        Service(SecretKey::generate())
    }

    fn pinned(&self) -> &'static [ServiceKey] {
        Box::leak(Box::new([ServiceKey {
            id: Service::KEY,
            public: *self.0.public().as_bytes(),
        }]))
    }

    /// A pass for `device`, signed at `T0` to last `lasts_ms`, in the layout of
    /// `mosh_core::pass`.
    fn pass(&self, device: PeerId, lasts_ms: u64) -> Pass {
        self.pass_for(80_351_110_224_678_912, device, lasts_ms)
    }

    /// [`Service::pass`] for the Discord account `discord`.
    fn pass_for(&self, discord: u64, device: PeerId, lasts_ms: u64) -> Pass {
        let mut bytes = b"audiomosh-pass-v1\x01".to_vec();
        bytes.extend(Service::KEY.0.to_be_bytes());
        bytes.extend(discord.to_be_bytes());
        bytes.extend(device.0);
        bytes.extend(T0.to_be_bytes());
        bytes.extend((T0 + lasts_ms).to_be_bytes());
        let signature = self.0.sign(&bytes);
        bytes.extend(signature.to_bytes());
        Pass::parse(&bytes).unwrap()
    }
}

fn signed_in(name: &str, pass: Pass) -> Profile {
    Profile {
        pass: Some(pass),
        ..Profile::new(name, Avatar::default())
    }
}

async fn host_pinning(clock: Clock, service: &Service, me: Profile) -> Room {
    let ep = endpoint(&SecretKey::generate()).await;
    Room::start_host(ep, me, [], clock, service.pinned())
        .await
        .unwrap()
}

/// Joins as a build on `audiomosh/31` does, and gives back the room its `Welcome` shows.
async fn join_on_31(key: &SecretKey, ticket: &RoomTicket, name: &str) -> (Connection, RoomState) {
    let ep = endpoint(key).await;
    let conn = ep.connect(ticket.addr.clone(), ALPN_31).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name: name.into(),
        addr: PeerAddr::default(),
        avatar: Avatar::default(),
        listen_only: false,
        pass: None,
    };
    write_msg(&mut send, &hello, Version::V31).await.unwrap();
    let mut dec = FrameDecoder::<HostMsg>::speaking(Version::V31);
    match tokio::time::timeout(WAIT, read_msg(&mut recv, &mut dec)).await {
        Ok(Ok(Some(HostMsg::Welcome { state, .. }))) => (conn, state),
        other => panic!("no Welcome on audiomosh/31: {other:?}"),
    }
}

async fn invite(host: &Room, policy: InvitePolicy) -> (InviteId, RoomTicket) {
    host.invite(policy, None).await.unwrap()
}

async fn join(key: &SecretKey, ticket: &RoomTicket, name: &str) -> Result<Room> {
    Room::join(endpoint(key).await, ticket, name.into()).await
}

/// The host's refusal behind a failed join.
fn refusal(joined: Result<Room>) -> Reject {
    let e = joined.err().expect("the join succeeded");
    e.downcast_ref::<Reject>()
        .cloned()
        .unwrap_or_else(|| panic!("not a refusal: {e:#}"))
}

fn message(joined: Result<Room>) -> String {
    format!("{:#}", joined.err().expect("the join succeeded"))
}

fn peer(key: &SecretKey) -> PeerId {
    PeerId(*key.public().as_bytes())
}

async fn wait_state(room: &Room, pred: impl Fn(&RoomState) -> bool) -> RoomState {
    let mut rx = room.state();
    tokio::time::timeout(WAIT, rx.wait_for(|s| pred(s)))
        .await
        .expect("the state never matched")
        .unwrap()
        .clone()
}

async fn wait_gate(host: &Room, pred: impl Fn(&GateView) -> bool) -> GateView {
    let mut rx = host.gate().unwrap();
    tokio::time::timeout(WAIT, rx.wait_for(|g| pred(g)))
        .await
        .expect("the gate never matched")
        .unwrap()
        .clone()
}

/// A guest knocking in the background, and the id of its knock once the host lists it.
struct Knocker {
    joined: tokio::task::JoinHandle<Result<Room>>,
    knock: KnockId,
}

async fn knock(host: &Room, key: &SecretKey, ticket: &RoomTicket, name: &str) -> Knocker {
    knock_as(host, key, ticket, name.into()).await
}

async fn knock_as(host: &Room, key: &SecretKey, ticket: &RoomTicket, profile: Profile) -> Knocker {
    let me = peer(key);
    // A device that knocks again is listed twice for a moment, so look for a new card.
    let seen: Vec<KnockId> = host
        .gate()
        .unwrap()
        .borrow()
        .knocks
        .iter()
        .map(|k| k.id)
        .collect();
    let fresh = |k: &&mosh_core::invite::Knock| k.peer == me && !seen.contains(&k.id);
    let (tx, rx) = oneshot::channel();
    let ep = endpoint(key).await;
    let ticket = ticket.clone();
    let joined =
        tokio::spawn(async move { Room::join_knocking(ep, &ticket, profile, Some(tx)).await });
    tokio::time::timeout(WAIT, rx)
        .await
        .expect("the guest never heard it is knocking")
        .unwrap();
    let gate = wait_gate(host, |g| g.knocks.iter().any(|k| fresh(&k))).await;
    let knock = gate.knocks.iter().find(fresh).unwrap().id;
    Knocker { joined, knock }
}

async fn finish(k: Knocker) -> Result<Room> {
    tokio::time::timeout(WAIT, k.joined)
        .await
        .expect("the knock never ended")
        .unwrap()
}

#[tokio::test]
async fn an_expired_invite_is_refused_with_its_reason_and_changes_nothing() {
    let (clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let policy = InvitePolicy {
        ttl_ms: Some(MINUTE),
        ..InvitePolicy::OPEN
    };
    let (_, ticket) = invite(&host, policy).await;
    clock.advance(MINUTE);
    let before = host.state().borrow().clone();
    let joined = join(&SecretKey::generate(), &ticket, "ann").await;
    assert_eq!(refusal(joined), Reject::InviteExpired);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*host.state().borrow(), before);
}

#[tokio::test]
async fn a_revoked_invite_is_refused_and_its_members_stay() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (id, ticket) = invite(&host, InvitePolicy::OPEN).await;
    let ann = join(&SecretKey::generate(), &ticket, "ann").await.unwrap();
    host.revoke_invite(id).unwrap();
    wait_gate(&host, |g| g.invites[0].status != InviteStatus::Live).await;
    let joined = join(&SecretKey::generate(), &ticket, "bo").await;
    assert_eq!(refusal(joined), Reject::InviteRevoked);
    let s = wait_state(&host, |s| s.members.len() == 2).await;
    assert!(s.members.contains_key(&ann.me()));
    assert!(
        host.invite_link(id).await.unwrap().is_none(),
        "a dead invite has no link"
    );
}

#[tokio::test]
async fn a_used_up_invite_refuses_the_next_person_but_lets_its_friend_back_in() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let one = InvitePolicy {
        max_uses: Some(1),
        ..InvitePolicy::OPEN
    };
    let (_, ticket) = invite(&host, one).await;
    let friend = SecretKey::generate();
    let ann = join(&friend, &ticket, "ann").await.unwrap();
    let joined = join(&SecretKey::generate(), &ticket, "bo").await;
    assert_eq!(refusal(joined), Reject::InviteUsedUp);
    ann.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
    let back = join(&friend, &ticket, "ann").await;
    assert!(back.is_ok(), "the friend of a used-up link was locked out");
}

#[tokio::test]
async fn a_made_up_invite_gets_the_generic_refusal() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, InvitePolicy::OPEN).await;
    let forged = RoomTicket {
        addr: ticket.addr.clone(),
        invite: InviteToken([7; 16]),
    };
    let why = message(join(&SecretKey::generate(), &forged, "eve").await);
    assert!(why.contains("did not accept this invite"), "{why}");
    assert_eq!(host.state().borrow().members.len(), 1);
}

#[tokio::test]
async fn a_knock_admitted_joins_and_its_device_is_known() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let k = knock(&host, &key, &ticket, "ann").await;
    let gate = host.gate().unwrap().borrow().clone();
    assert_eq!(gate.knocks[0].name, "ann");
    assert_eq!(
        host.state().borrow().members.len(),
        1,
        "a knock is not a member"
    );
    host.admit(k.knock).unwrap();
    let ann = finish(k).await.unwrap();
    wait_state(&host, |s| s.members.contains_key(&ann.me())).await;
    let gate = wait_gate(&host, |g| g.knocks.is_empty()).await;
    assert_eq!(gate.known, [peer(&key)]);
    assert_eq!(gate.invites[0].uses, 1);
}

#[tokio::test]
async fn a_listener_admitted_from_a_knock_still_only_listens() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let me = Profile::listener("lou", Avatar::default());
    let k = knock_as(&host, &key, &ticket, me).await;
    host.admit(k.knock).unwrap();
    let lou = finish(k).await.unwrap();
    let s = wait_state(&host, |s| s.members.contains_key(&lou.me())).await;
    assert!(s.members[&lou.me()].listen_only);
    assert!(succession(&s).is_empty(), "lou is never next to host");
}

#[tokio::test]
async fn a_knock_denied_is_refused_and_cannot_knock_again_at_once() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let k = knock(&host, &key, &ticket, "ann").await;
    host.deny(k.knock).unwrap();
    assert_eq!(refusal(finish(k).await), Reject::NotAdmitted);
    // Turned away at the door, without a knock.
    assert_eq!(
        refusal(join(&key, &ticket, "ann").await),
        Reject::NotAdmitted
    );
    assert!(host.gate().unwrap().borrow().knocks.is_empty());
    assert_eq!(host.state().borrow().members.len(), 1);
}

#[tokio::test]
async fn a_knock_times_out_on_the_hosts_clock() {
    let (clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let k = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
    clock.advance(KNOCK_TIMEOUT_MS);
    assert_eq!(refusal(finish(k).await), Reject::KnockTimeout);
    wait_gate(&host, |g| g.knocks.is_empty()).await;
}

#[tokio::test]
async fn revoking_an_invite_refuses_its_knocks() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (id, ticket) = invite(&host, ASK).await;
    let k = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
    host.revoke_invite(id).unwrap();
    // An Admit the host clicked just after turning the link off finds no knock.
    host.admit(k.knock).unwrap();
    assert_eq!(refusal(finish(k).await), Reject::InviteRevoked);
    // The invite's reply comes after every earlier host command, so the Admit was handled.
    invite(&host, ASK).await;
    assert_eq!(host.state().borrow().members.len(), 1);
    let gate = host.gate().unwrap().borrow().clone();
    assert!(gate.knocks.is_empty() && gate.known.is_empty());
}

#[tokio::test]
async fn a_guest_that_gives_up_takes_its_knock_away() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let k = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
    k.joined.abort();
    wait_gate(&host, |g| g.knocks.is_empty()).await;
    // An Admit that arrives after the guest left adds no one.
    host.admit(k.knock).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host.state().borrow().members.len(), 1);
}

#[tokio::test]
async fn a_second_knock_from_the_same_device_replaces_the_first() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let first = knock(&host, &key, &ticket, "ann").await;
    let second = knock(&host, &key, &ticket, "ann").await;
    assert_ne!(first.knock, second.knock);
    let old = first.knock;
    let why = message(finish(first).await);
    assert!(why.contains("Another join from this device"), "{why}");
    // An Admit aimed at the old card does nothing; the new one gets in.
    host.admit(old).unwrap();
    host.admit(second.knock).unwrap();
    let ann = finish(second).await.unwrap();
    let s = wait_state(&host, |s| s.members.len() == 2).await;
    assert!(s.members.contains_key(&ann.me()));
}

/// Every place at a link is taken: the next guest is refused as before, and the host's view
/// gains a count with nothing of that guest in it.
#[tokio::test]
async fn a_guest_a_full_door_refuses_reaches_the_host_as_a_count_alone() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let mut waiting = Vec::new();
    for i in 0..MAX_KNOCKS_PER_INVITE {
        waiting.push(knock(&host, &SecretKey::generate(), &ticket, &format!("w{i}")).await);
    }
    let before = host.gate().unwrap().borrow().clone();
    assert_eq!(before.crowded_out, 0);

    let late = SecretKey::generate();
    let joined = join(&late, &ticket, "mallory").await;
    assert_eq!(refusal(joined), Reject::TooManyKnocks);
    let after = wait_gate(&host, |g| g.crowded_out != 0).await;
    let count_alone = GateView {
        crowded_out: 1,
        ..before
    };
    assert_eq!(after, count_alone);

    host.deny(waiting[0].knock).unwrap();
    wait_gate(&host, |g| g.crowded_out == 0).await;
}

#[tokio::test]
async fn a_knocking_device_that_joins_another_way_loses_its_knock() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ask) = invite(&host, ASK).await;
    let (_, open) = invite(&host, InvitePolicy::OPEN).await;
    let key = SecretKey::generate();
    let k = knock(&host, &key, &ask, "ann").await;
    let ann = join(&key, &open, "ann").await.unwrap();
    let why = message(finish(k).await);
    assert!(why.contains("Another join from this device"), "{why}");
    let gate = wait_gate(&host, |g| g.knocks.is_empty()).await;
    let uses: Vec<_> = gate.invites.iter().map(|i| i.uses).collect();
    assert_eq!(uses, [0, 1]);
    wait_state(&host, |s| s.members.contains_key(&ann.me())).await;
}

#[tokio::test]
async fn an_admit_the_room_cannot_take_tells_both_sides() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let a = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
    let b = knock(&host, &SecretKey::generate(), &ticket, "Ann").await;
    host.admit(a.knock).unwrap();
    finish(a).await.unwrap();
    host.admit(b.knock).unwrap();
    assert_eq!(refusal(finish(b).await), Reject::NameTaken);
    let event = tokio::time::timeout(WAIT, host.next_event()).await.unwrap();
    assert_eq!(
        event,
        Some(RoomEvent::AdmitFailed {
            name: "Ann".into(),
            reason: Reject::NameTaken
        })
    );
}

/// The guest leaves at the moment the host admits it. Whichever wins, no member stays in the
/// room without a connection.
#[tokio::test]
async fn admit_racing_a_guest_that_leaves_leaves_no_ghost() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    for i in 0..8u64 {
        let k = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
        let joined = k.joined;
        let id = k.knock;
        tokio::time::sleep(Duration::from_micros(i * 300)).await;
        host.admit(id).unwrap();
        joined.abort();
        // The invite's reply comes after the Admit, so the Admit was handled by then.
        invite(&host, ASK).await;
        wait_gate(&host, |g| g.knocks.is_empty()).await;
        wait_state(&host, |s| s.members.len() == 1).await;
    }
}

/// Turning off a leaked link never locks out a friend the host let in who is in the room: its
/// connection drops later, and it gets back in on its key.
#[tokio::test]
async fn an_admitted_member_rejoins_after_its_invite_is_turned_off() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (id, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let k = knock(&host, &key, &ticket, "ann").await;
    host.admit(k.knock).unwrap();
    let ann = finish(k).await.unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;
    host.revoke_invite(id).unwrap();
    wait_gate(&host, |g| g.invites[0].status != InviteStatus::Live).await;
    ann.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
    let back = join(&key, &ticket, "ann").await;
    assert!(back.is_ok(), "the host's friend was locked out");
    // A device that was not in the room when its link went off needs a new one.
    let (id, ticket) = invite(&host, ASK).await;
    let bo = SecretKey::generate();
    let k = knock(&host, &bo, &ticket, "bo").await;
    host.admit(k.knock).unwrap();
    finish(k).await.unwrap().leave().await;
    wait_state(&host, |s| s.members.len() == 2).await;
    host.revoke_invite(id).unwrap();
    wait_gate(&host, |g| g.invites[1].status != InviteStatus::Live).await;
    assert_eq!(
        refusal(join(&bo, &ticket, "bo").await),
        Reject::InviteRevoked
    );
}

#[tokio::test]
async fn a_device_the_host_never_vouched_for_rejoins_only_until_its_link_expires() {
    let (clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let policy = InvitePolicy {
        ttl_ms: Some(10 * MINUTE),
        ..InvitePolicy::OPEN
    };
    let (_, ticket) = invite(&host, policy).await;
    let key = SecretKey::generate();
    join(&key, &ticket, "ann").await.unwrap().leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
    clock.advance(10 * MINUTE);
    assert_eq!(
        refusal(join(&key, &ticket, "ann").await),
        Reject::InviteExpired
    );
}

#[tokio::test]
async fn a_kicked_device_must_knock_even_through_an_open_invite() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, InvitePolicy::OPEN).await;
    let key = SecretKey::generate();
    let ann = join(&key, &ticket, "ann").await.unwrap();
    host.kick(ann.me()).unwrap();
    wait_state(&host, |s| s.members.len() == 1).await;
    let k = knock(&host, &key, &ticket, "ann").await;
    assert!(host.gate().unwrap().borrow().knocks[0].kicked_before);
    host.deny(k.knock).unwrap();
    assert_eq!(refusal(finish(k).await), Reject::NotAdmitted);
}

/// Host migration: a host that took over vouches for the members it took over, so they get in
/// on their keys without a link, and everyone else needs a live invite.
#[tokio::test]
async fn a_host_that_took_over_lets_its_members_in_on_their_keys() {
    let (_clock, c) = TestClock::new();
    let member = SecretKey::generate();
    let host = host_at(c, vec![peer(&member)]).await;
    let ticket = RoomTicket {
        addr: host_addr(&host).await,
        invite: InviteToken([3; 16]),
    };
    let back = join(&member, &ticket, "ann").await;
    assert!(back.is_ok(), "a member of the old room was locked out");
    let why = message(join(&SecretKey::generate(), &ticket, "eve").await);
    assert!(why.contains("did not accept this invite"), "{why}");
    let (_, ask) = invite(&host, ASK).await;
    let k = knock(&host, &SecretKey::generate(), &ask, "bo").await;
    host.deny(k.knock).unwrap();
    assert!(
        host.gate().unwrap().borrow().known.is_empty(),
        "vouching saves no one"
    );
}

// Friends walk in (`docs/design/discord-friends.md`, Part 2).

const BIX: u64 = 4_200;
const WEEK: u64 = 7 * 24 * 60 * MINUTE;

/// A room whose host believes `service` and lets these friends walk in.
async fn friends_host(clock: Clock, service: &Service, friends: Option<Vec<u64>>) -> Room {
    let host = host_pinning(clock, service, "host".into()).await;
    host.set_friends(walk_in(friends)).await.unwrap();
    host
}

/// "Friends can walk in" on with this list, as the tests from before [`FriendsDoor`] set it.
fn walk_in(friends: Option<Vec<u64>>) -> FriendsDoor {
    friends.map_or(FriendsDoor::Shut, FriendsDoor::WalkIn)
}

/// What a friend with no link dials: the host's device key and no token of any invite.
async fn no_link(host: &Room) -> RoomTicket {
    RoomTicket {
        addr: host_addr(host).await,
        invite: InviteToken([0; 16]),
    }
}

async fn join_as(key: &SecretKey, ticket: &RoomTicket, me: Profile) -> Result<Room> {
    Room::join(endpoint(key).await, ticket, me).await
}

#[tokio::test]
async fn a_friend_walks_in_with_no_link_and_nobody_else_does() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, Some(vec![BIX])).await;
    let door = no_link(&host).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let room = join_as(&key, &door, bix.clone()).await.unwrap();
    let state = wait_state(&host, |s| s.members.len() == 2).await;
    assert!(state.members[&room.me()].verified);
    let event = tokio::time::timeout(WAIT, host.next_event()).await.unwrap();
    assert!(
        matches!(event, Some(RoomEvent::FriendJoined { discord, device })
            if discord.get() == BIX && device == peer(&key)),
        "{event:?}"
    );
    assert!(host.gate().unwrap().borrow().knocks.is_empty());
    let more = tokio::time::timeout(Duration::from_millis(200), host.next_event()).await;
    assert!(more.is_err(), "the friend door says one event: {more:?}");

    let refused = |why: String| assert!(why.contains("did not accept this invite"), "{why}");
    // No pass.
    refused(message(join(&SecretKey::generate(), &door, "eve").await));
    // Signed in, and no friend of this host.
    let eve = SecretKey::generate();
    let pass = service.pass_for(BIX + 1, peer(&eve), WEEK);
    refused(message(join_as(&eve, &door, signed_in("eve", pass)).await));
    // The friend's pass, copied to another device.
    refused(message(join_as(&SecretKey::generate(), &door, bix).await));
    // A pass for the friend's account that the service never signed.
    let forged = Service::new().pass_for(BIX, peer(&eve), WEEK);
    refused(message(
        join_as(&eve, &door, signed_in("eve", forged)).await,
    ));
    assert_eq!(host.state().borrow().members.len(), 2);
}

/// Rejoin on a recent room dials the host's key with no link. For a friend who walked in, the
/// pass is what gets it back: the friend door admits no device.
#[tokio::test]
async fn a_friend_who_left_rejoins_a_recent_room_on_its_pass_alone() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, Some(vec![BIX])).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let room = join_as(&key, &no_link(&host).await, bix.clone())
        .await
        .unwrap();
    let state = room.state().borrow().clone();
    let contacts = crate::Contact::of_room(&state);
    room.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;

    let signed_out = Room::rejoin(endpoint(&key).await, state.id, &contacts, "bix".into()).await;
    assert_eq!(signed_out.err(), Some(crate::RejoinError::NotAdmitted));
    let back = Room::rejoin(endpoint(&key).await, state.id, &contacts, bix)
        .await
        .unwrap();
    let seen = wait_state(&host, |s| s.members.len() == 2).await;
    assert_eq!(seen.members[&back.me()].peer, peer(&key));
}

#[tokio::test]
async fn with_friends_walk_in_off_a_friend_needs_a_link_and_knocks() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, None).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let why = message(join_as(&key, &no_link(&host).await, bix.clone()).await);
    assert!(why.contains("did not accept this invite"), "{why}");
    let (_, ticket) = invite(&host, ASK).await;
    let k = knock_as(&host, &key, &ticket, bix.clone()).await;
    // Turning the setting on lets the friend in at the next try, and takes its knock away.
    host.set_friends(FriendsDoor::WalkIn(vec![BIX]))
        .await
        .unwrap();
    let room = join_as(&key, &no_link(&host).await, bix).await.unwrap();
    assert!(finish(k).await.is_err());
    wait_gate(&host, |g| g.knocks.is_empty()).await;
    assert_eq!(
        wait_state(&host, |s| s.members.len() == 2).await.members[&room.me()].name,
        "bix"
    );
}

/// What a friend dials when a person presses Ask to join on the lobby's card.
async fn asking(host: &Room) -> RoomTicket {
    RoomTicket {
        invite: mosh_core::invite::ASKING,
        ..no_link(host).await
    }
}

/// "Friends can walk in" is off and the host is signed in: a friend who asks waits for the host,
/// with no link, and nobody else reaches the host at all.
#[tokio::test]
async fn with_walk_in_off_a_friend_who_asks_waits_for_the_host_and_nobody_else_does() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = host_pinning(c, &service, "host".into()).await;
    host.set_friends(FriendsDoor::Knock(vec![BIX]))
        .await
        .unwrap();
    let door = asking(&host).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));

    let refused = |why: String| assert!(why.contains("did not accept this invite"), "{why}");
    // No pass.
    refused(message(join(&SecretKey::generate(), &door, "eve").await));
    // Signed in, and no friend of this host.
    let eve = SecretKey::generate();
    let pass = service.pass_for(BIX + 1, peer(&eve), WEEK);
    refused(message(join_as(&eve, &door, signed_in("eve", pass)).await));
    // The friend's pass, copied to another device.
    refused(message(
        join_as(&SecretKey::generate(), &door, bix.clone()).await,
    ));
    // A pass for the friend's account that the service never signed.
    let forged = Service::new().pass_for(BIX, peer(&eve), WEEK);
    refused(message(
        join_as(&eve, &door, signed_in("eve", forged)).await,
    ));
    // The friend's own device coming back on its key, which nobody pressed a button for.
    refused(message(
        join_as(&key, &no_link(&host).await, bix.clone()).await,
    ));
    assert!(host.gate().unwrap().borrow().knocks.is_empty());

    let k = knock_as(&host, &key, &door, bix.clone()).await;
    let card = host.gate().unwrap().borrow().knocks[0].clone();
    let friend =
        matches!(card.via, mosh_core::invite::Via::Friend(account) if account.get() == BIX);
    assert!(friend && card.name == "bix", "{card:?}");
    host.admit(k.knock).unwrap();
    let room = finish(k).await.unwrap();
    let state = wait_state(&host, |s| s.members.len() == 2).await;
    assert!(state.members[&room.me()].verified);
    // An admitted knock is silent: the host pressed Admit, so it hears of no walk-in.
    let event = tokio::time::timeout(WAIT, host.next_event()).await.unwrap();
    assert!(
        matches!(event, Some(RoomEvent::FriendHere { discord, device })
            if discord.get() == BIX && device == peer(&key)),
        "{event:?}"
    );

    // Admitted for the room: after leaving, the friend is back on the key with no second knock.
    let contacts = crate::Contact::of_room(&state);
    room.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
    let back = Room::rejoin(endpoint(&key).await, state.id, &contacts, bix).await;
    assert!(back.is_ok(), "{:?}", back.err());
    assert!(host.gate().unwrap().borrow().knocks.is_empty());
}

/// A host the friend's app cannot tell apart from one that lets friends ask: a build from before
/// they could, or a host that is not signed in. It closes without a word.
#[tokio::test]
async fn a_host_whose_door_is_shut_to_friends_closes_on_one_who_asks() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, None).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let why = message(join_as(&key, &asking(&host).await, bix).await);
    assert!(why.contains("did not accept this invite"), "{why}");
    assert!(host.gate().unwrap().borrow().knocks.is_empty());
}

/// With "Friends can walk in" on, a friend who asks walks in, as one on a build from before the
/// asking token does on the key alone.
#[tokio::test]
async fn with_walk_in_on_a_friend_who_asks_walks_in() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, Some(vec![BIX])).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let room = join_as(&key, &asking(&host).await, bix).await.unwrap();
    let state = wait_state(&host, |s| s.members.len() == 2).await;
    assert!(state.members[&room.me()].verified);
    assert!(host.gate().unwrap().borrow().knocks.is_empty());
}

#[tokio::test]
async fn a_kicked_friend_does_not_walk_back_in() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, Some(vec![BIX])).await;
    let door = no_link(&host).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let room = join_as(&key, &door, bix.clone()).await.unwrap();
    host.kick(room.me()).unwrap();
    wait_state(&host, |s| s.members.len() == 1).await;
    let why = message(join_as(&key, &door, bix.clone()).await);
    assert!(why.contains("did not accept this invite"), "{why}");
    // Through a link it knocks, as any kicked device does, even an open one.
    let (_, ticket) = invite(&host, InvitePolicy::OPEN).await;
    let k = knock_as(&host, &key, &ticket, bix).await;
    assert!(host.gate().unwrap().borrow().knocks[0].kicked_before);
    host.deny(k.knock).unwrap();
    assert_eq!(refusal(finish(k).await), Reject::NotAdmitted);
}

#[tokio::test]
async fn a_full_room_refuses_a_friend_at_once() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, Some(vec![BIX])).await;
    let (_, ticket) = invite(&host, InvitePolicy::OPEN).await;
    let mut guests = Vec::new();
    for i in 1..MAX_MEMBERS {
        let name = format!("guest {i}");
        guests.push(join(&SecretKey::generate(), &ticket, &name).await.unwrap());
    }
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let door = no_link(&host).await;
    assert_eq!(
        refusal(join_as(&key, &door, bix.clone()).await),
        Reject::RoomFull
    );
    // A stranger still learns nothing.
    let why = message(join(&SecretKey::generate(), &door, "eve").await);
    assert!(why.contains("did not accept this invite"), "{why}");
    guests.pop().unwrap().leave().await;
    wait_state(&host, |s| s.members.len() == MAX_MEMBERS - 1).await;
    join_as(&key, &door, bix).await.unwrap();
}

/// Someone signed in for real time: a device key, a pass in date now and the friend link.
struct Friend {
    discord: u64,
    key: SecretKey,
    pass: Pass,
    link: FriendLink,
}

impl Friend {
    fn new(service: &Service, discord: u64) -> Friend {
        let key = SecretKey::generate();
        let pass = crate::test_pass(&service.0, Service::KEY, discord, peer(&key)).unwrap();
        let link = FriendLink::new(service.pinned().to_vec(), pass, peer(&key)).unwrap();
        Friend {
            discord,
            key,
            pass,
            link,
        }
    }

    async fn lobby(&self) -> Lobby {
        Lobby::open(self.link.clone(), self.key.clone(), Relays::Disabled)
            .await
            .unwrap()
    }

    /// Counts `friends` as friends, each at its address.
    fn knows(&self, friends: &[(&Friend, PeerAddr)]) {
        let mut book = FriendBook::default();
        for (friend, at) in friends {
            book.note_device(friend.discord, peer(&friend.key), at.clone());
        }
        self.link.set_book(book);
    }

    /// Joins the host whose device key is `host`, as the lobby card does: with no link, on the
    /// pass alone. `at` stands in for the address lookup, which loopback has none of.
    async fn dial(&self, host: PeerId, at: &iroh::EndpointAddr, name: &str) -> Result<Room> {
        let mut ticket = RoomTicket::on_key(host).unwrap();
        assert_eq!(ticket.addr.id, at.id);
        ticket.addr = at.clone();
        join_as(&self.key, &ticket, signed_in(name, self.pass)).await
    }
}

/// Ada's room, with "Friends can walk in" off, so her gate holds no friends list.
async fn adas_room(service: &Service, ada: &Friend) -> (Room, iroh::EndpointAddr) {
    let ep = endpoint(&ada.key).await;
    let at = ep.addr();
    let me = signed_in("ada", ada.pass);
    let room = Room::start_host(ep, me, [], wall_clock(), service.pinned())
        .await
        .unwrap();
    (room, at)
}

/// The friend's Discord id, as their checked pass names it.
fn id(service: &Service, who: &Friend) -> DiscordId {
    let checked = who
        .pass
        .verify(service.pinned(), &peer(&who.key), wall_clock()());
    checked.unwrap().discord()
}

/// Ada invites Bix, whose lobby is open. He takes the card, his lobby closes and he joins.
async fn invite_and_accept(
    service: &Service,
    room: &Room,
    at: &iroh::EndpointAddr,
    ada: &Friend,
    bix: &Friend,
) -> Room {
    let lobby = bix.lobby().await;
    ada.knows(&[(bix, lobby.hint())]);
    bix.knows(&[(ada, PeerAddr::default())]);
    let bix_id = id(service, bix);
    room.invite_friend(bix_id).await.unwrap();
    assert_eq!(
        wait_gate(room, |g| !g.invited.is_empty()).await.invited,
        [bix_id]
    );
    let mut cards = bix.link.invites();
    let card = tokio::time::timeout(WAIT, cards.wait_for(|i| !i.is_empty()))
        .await
        .expect("the lobby never showed the invite")
        .unwrap()[0];
    let taken = bix.link.take_invite(card.from).unwrap();
    lobby.close().await;
    bix.dial(taken.host, at, "bix").await.unwrap()
}

#[tokio::test]
async fn an_invited_friend_joins_from_the_lobby_card_without_a_knock() {
    let service = Service::new();
    let [ada, bix, cy] = [1, 2, 3].map(|n| Friend::new(&service, BIX + n));
    let (room, at) = adas_room(&service, &ada).await;
    let refused = |why: String| assert!(why.contains("did not accept this invite"), "{why}");
    refused(message(bix.dial(peer(&ada.key), &at, "bix").await));

    let bixs = invite_and_accept(&service, &room, &at, &ada, &bix).await;
    let state = wait_state(&room, |s| s.members.len() == 2).await;
    assert_eq!(state.members[&bixs.me()].peer, peer(&bix.key));
    let gate = wait_gate(&room, |g| g.invited.is_empty()).await;
    assert!(gate.knocks.is_empty());

    // Cy is Ada's friend too, signed in, and not invited.
    ada.knows(&[(&bix, PeerAddr::default()), (&cy, PeerAddr::default())]);
    refused(message(cy.dial(peer(&ada.key), &at, "cy").await));
    // Bix's invite is used up: his second computer does not get in on it.
    let laptop = Friend::new(&service, bix.discord);
    refused(message(laptop.dial(peer(&ada.key), &at, "bix 2").await));
    assert_eq!(room.state().borrow().members.len(), 2);
}

#[tokio::test]
async fn inviting_a_kicked_friend_lets_them_back_in() {
    let service = Service::new();
    let [ada, bix] = [1, 2].map(|n| Friend::new(&service, BIX + n));
    let (room, at) = adas_room(&service, &ada).await;
    let bixs = invite_and_accept(&service, &room, &at, &ada, &bix).await;
    room.kick(bixs.me()).unwrap();
    wait_state(&room, |s| s.members.len() == 1).await;
    drop(bixs);
    let why = message(bix.dial(peer(&ada.key), &at, "bix").await);
    assert!(why.contains("did not accept this invite"), "{why}");

    let _bixs = invite_and_accept(&service, &room, &at, &ada, &bix).await;
    wait_state(&room, |s| s.members.len() == 2).await;
    wait_gate(&room, |g| g.invited.is_empty() && g.knocks.is_empty()).await;
}

#[tokio::test]
async fn a_friend_in_the_room_cannot_be_invited() {
    let service = Service::new();
    let [ada, bix] = [1, 2].map(|n| Friend::new(&service, BIX + n));
    let (room, at) = adas_room(&service, &ada).await;
    let _bixs = invite_and_accept(&service, &room, &at, &ada, &bix).await;
    wait_gate(&room, |g| g.invited.is_empty()).await;

    let refused = room.invite_friend(id(&service, &bix)).await.err();
    let why = refused.expect("the invite went out").to_string();
    assert!(why.contains("already in the room"), "{why}");
    let laptop = Friend::new(&service, bix.discord);
    let why = message(laptop.dial(peer(&ada.key), &at, "bix 2").await);
    assert!(why.contains("did not accept this invite"), "{why}");
}

async fn next_event(host: &Room) -> Option<RoomEvent> {
    tokio::time::timeout(WAIT, host.next_event()).await.unwrap()
}

/// The app keeps a friend's device from any way in, not only the friend door, which has its own
/// event. A link join, a rejoin on the device key and an admitted knock each say it once.
#[tokio::test]
async fn a_guest_with_a_checked_pass_is_announced_when_it_comes_in_by_a_link() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = friends_host(c, &service, None).await;
    let here = |event: Option<RoomEvent>, from: PeerId| {
        assert!(
            matches!(event, Some(RoomEvent::FriendHere { discord, device })
                if discord.get() == BIX && device == from),
            "{event:?}"
        );
    };

    let (_, open) = invite(&host, InvitePolicy::OPEN).await;
    let key = SecretKey::generate();
    let bix = signed_in("bix", service.pass_for(BIX, peer(&key), WEEK));
    let room = join_as(&key, &open, bix.clone()).await.unwrap();
    here(next_event(&host).await, peer(&key));

    let state = room.state().borrow().clone();
    let contacts = crate::Contact::of_room(&state);
    room.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
    let _back = Room::rejoin(endpoint(&key).await, state.id, &contacts, bix)
        .await
        .unwrap();
    here(next_event(&host).await, peer(&key));

    let (_, asking) = invite(&host, ASK).await;
    let second = SecretKey::generate();
    let pass = service.pass_for(BIX, peer(&second), WEEK);
    let k = knock_as(&host, &second, &asking, signed_in("bix too", pass)).await;
    host.admit(k.knock).unwrap();
    let _second = finish(k).await.unwrap();
    here(next_event(&host).await, peer(&second));

    // No pass, and the friend's pass copied to another device, say nothing.
    let _eve = join(&SecretKey::generate(), &open, "eve").await.unwrap();
    let stolen = service.pass_for(BIX, peer(&key), WEEK);
    let _cy = join_as(&SecretKey::generate(), &open, signed_in("cy", stolen))
        .await
        .unwrap();
    wait_state(&host, |s| s.members.len() == 5).await;
    // The host says it before it answers a join, so anything those two raised is queued by now.
    let quiet = tokio::time::timeout(Duration::from_millis(200), host.next_event()).await;
    assert!(quiet.is_err(), "{quiet:?}");
}

/// The address of a host, read from a link it makes, then turned off again.
async fn host_addr(host: &Room) -> iroh::EndpointAddr {
    let (id, ticket) = invite(host, InvitePolicy::OPEN).await;
    host.revoke_invite(id).unwrap();
    ticket.addr
}

#[tokio::test]
async fn closing_the_room_ends_a_knock_with_a_clear_message() {
    let (_clock, c) = TestClock::new();
    let host = host_at(c, vec![]).await;
    let (_, ticket) = invite(&host, ASK).await;
    let k = knock(&host, &SecretKey::generate(), &ticket, "ann").await;
    host.leave().await;
    let why = message(finish(k).await);
    assert!(why.contains("The room closed"), "{why}");
}

/// A fake host that reads the `Hello`, sends `msgs`, then closes with `code`. Returns why the
/// guest's join ended.
async fn against_a_fake_host(msgs: Vec<mosh_core::wire::HostMsg>, code: u32) -> String {
    use crate::ctl::{read_msg, write_msg};
    use mosh_core::wire::{FrameDecoder, GuestMsg};
    let fake = endpoint(&SecretKey::generate()).await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let served = tokio::spawn(async move {
        let conn = fake
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let mut dec = FrameDecoder::<GuestMsg>::new();
        let hello = read_msg(&mut recv, &mut dec).await.unwrap();
        assert!(
            matches!(hello, Some(GuestMsg::Hello { invite, .. }) if invite == InviteToken([1; 16]))
        );
        for m in &msgs {
            write_msg(&mut send, m, mosh_core::wire::Version::NEWEST)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        conn.close(code.into(), b"bye");
        (fake, conn)
    });
    let joined = tokio::time::timeout(WAIT, join(&SecretKey::generate(), &ticket, "ann"))
        .await
        .expect("the join never ended");
    let _held = served.await.unwrap();
    message(joined)
}

#[tokio::test]
async fn a_knock_ended_by_a_host_change_says_so() {
    use mosh_core::wire::HostMsg;
    let why = against_a_fake_host(vec![HostMsg::Knocking], mosh_core::wire::CLOSE_MOVED).await;
    assert!(
        why.contains("The host changed. Ask for a new link."),
        "{why}"
    );
}

#[tokio::test]
async fn a_second_knocking_is_a_protocol_error() {
    use mosh_core::wire::HostMsg;
    let why = against_a_fake_host(vec![HostMsg::Knocking, HostMsg::Knocking], 2).await;
    assert!(why.contains("unexpected message"), "{why}");
}

#[tokio::test]
async fn a_guest_keeps_the_turns_the_host_sent_and_counts_their_time_on_its_own_clock() {
    use crate::ctl::{read_msg, write_msg};
    use mosh_core::ids::{PeerAddr, SourceId};
    use mosh_core::room::{Intent, Mode, ModeKind, SourceInfo, SourceKind, apply, join as add};
    use mosh_core::wire::{FrameDecoder, GuestMsg, HostMsg, Version};

    let key = SecretKey::generate();
    let mut state = RoomState::default();
    let host = add(
        &mut state,
        PeerId([9; 32]),
        "host".into(),
        PeerAddr::default(),
    )
    .unwrap();
    let me = add(&mut state, peer(&key), "ann".into(), PeerAddr::default()).unwrap();
    let info = SourceInfo {
        label: "Spotify".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    apply(&mut state, host, Intent::Publish(SourceId(0), info), 1_000).unwrap();
    let turn_ms = 30 * MINUTE;
    let mode = Intent::SetMode(ModeKind::RoundRobin { turn_ms });
    apply(&mut state, host, mode, 1_000).unwrap();
    let turns = state.turns.as_ref().unwrap();
    let since = turns.since_ms().expect("a turn plays");
    let sent = state.turns_at(since + 5 * MINUTE).unwrap();
    assert_eq!(u64::from(sent.ran_ms), 5 * MINUTE);

    let fake = endpoint(&SecretKey::generate()).await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let (to_send, mut next) = tokio::sync::mpsc::unbounded_channel::<HostMsg>();
    let welcome = HostMsg::Welcome {
        you: me,
        state: state.clone(),
    };
    let served = tokio::spawn(async move {
        let conn = fake
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let mut dec = FrameDecoder::<GuestMsg>::new();
        read_msg(&mut recv, &mut dec).await.unwrap();
        write_msg(&mut send, &welcome, Version::NEWEST)
            .await
            .unwrap();
        while let Some(m) = next.recv().await {
            write_msg(&mut send, &m, Version::NEWEST).await.unwrap();
        }
        (fake, conn)
    });
    let room = tokio::time::timeout(WAIT, join(&key, &ticket, "ann"))
        .await
        .expect("the join never ended")
        .unwrap();
    assert!(matches!(
        room.state().borrow().mode,
        Mode::RoundRobin { .. }
    ));
    assert_eq!(
        room.state().borrow().turns,
        None,
        "a state carries no turns"
    );

    to_send.send(HostMsg::Turns(Some(sent.clone()))).unwrap();
    let got = wait_state(&room, |s| s.turns.is_some()).await;
    let held = got.turns.as_ref().unwrap();
    let left = held.deadline_ms().unwrap() - crate::turns_clock_ms();
    let most = turn_ms - 5 * MINUTE;
    assert!(
        (most - WAIT.as_millis() as u64..=most).contains(&left),
        "{left}"
    );

    let song = Intent::Enqueue {
        title: "song".into(),
        duration_ms: None,
    };
    apply(&mut state, host, song.clone(), 2_000).unwrap();
    to_send.send(HostMsg::State(state.clone())).unwrap();
    let kept = wait_state(&room, |s| s.epoch == state.epoch).await;
    assert_eq!(kept.turns, got.turns);

    apply(&mut state, host, Intent::SetMode(ModeKind::Open), 3_000).unwrap();
    to_send.send(HostMsg::State(state.clone())).unwrap();
    wait_state(&room, |s| s.mode == Mode::Open).await;
    to_send.send(HostMsg::Turns(Some(sent))).unwrap();
    apply(&mut state, host, song, 4_000).unwrap();
    to_send.send(HostMsg::State(state.clone())).unwrap();
    let open = wait_state(&room, |s| s.epoch == state.epoch).await;
    assert_eq!(open.turns, None);

    drop(to_send);
    let _held = served.await.unwrap();
}

#[tokio::test]
async fn copy_link_hands_out_a_live_link_again_until_a_quarter_of_its_life_is_left() {
    let (clock, read) = TestClock::new();
    let host = host_at(read, vec![]).await;
    let hour = InvitePolicy {
        ttl_ms: Some(60 * MINUTE),
        ..ASK
    };
    let (a, ta) = host.copy_link(hour, None).await.unwrap();
    let (b, tb) = host.copy_link(hour, None).await.unwrap();
    assert_eq!(a, b, "the same settings reuse the link");
    assert_eq!(ta.invite, tb.invite);
    let (c, _) = host.copy_link(hour, Some("Ada".into())).await.unwrap();
    assert_ne!(c, a, "another label is another link");
    let one = InvitePolicy {
        max_uses: Some(1),
        ..hour
    };
    let (d, _) = host.copy_link(one, None).await.unwrap();
    let (e, _) = host.copy_link(one, None).await.unwrap();
    assert_ne!(d, e, "every copy of a one-person link is a new link");
    clock.advance(45 * MINUTE + 1);
    let (f, _) = host.copy_link(hour, None).await.unwrap();
    assert_ne!(
        f, a,
        "a link with less than a quarter of its hour left is not handed out"
    );
    let (g, _) = host.invite(hour, None).await.unwrap();
    assert_ne!(g, f, "invite always makes a new one");
}

#[tokio::test]
async fn set_known_returns_once_the_gate_view_shows_the_list() {
    let (_clock, read) = TestClock::new();
    let host = host_at(read, vec![]).await;
    let gate = host.gate().unwrap();
    let devices = vec![PeerId([7; 32]), PeerId([8; 32])];
    host.set_known(devices.clone()).await.unwrap();
    assert_eq!(gate.borrow().known, devices, "the view lags the call");
    host.set_known(Vec::new()).await.unwrap();
    assert!(gate.borrow().known.is_empty());
}

#[tokio::test]
async fn the_view_left_when_hosting_ends_is_marked_as_no_host() {
    let (_clock, read) = TestClock::new();
    let host = host_at(read, vec![]).await;
    let gate = host.gate().unwrap();
    host.set_known(vec![PeerId([7; 32])]).await.unwrap();
    assert!(gate.borrow().hosting);
    host.leave().await;
    let view = gate.borrow().clone();
    assert!(!view.hosting, "the app must not save this view");
    assert!(view.known.is_empty());
}

fn verified(s: &RoomState) -> Vec<&str> {
    let marked = s.members.values().filter(|m| m.verified);
    marked.map(|m| m.name.as_str()).collect()
}

#[tokio::test]
async fn the_room_marks_a_guest_whose_pass_checks_out_and_lets_every_other_guest_in_unmarked() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host = host_pinning(c, &service, "host".into()).await;
    let (_, ticket) = invite(&host, OPEN).await;
    let week = mosh_core::pass::PASS_LIFETIME_MS;

    let [ann, bo, cy, di, old] = std::array::from_fn(|_| SecretKey::generate());
    let good = signed_in("ann", service.pass(peer(&ann), week));
    let ann_room = Room::join(endpoint(&ann).await, &ticket, good)
        .await
        .unwrap();
    assert_eq!(ann_room.host_speaks(), Version::NEWEST);
    // A pass for another device, one from a service the host does not pin, and no pass.
    let stolen = signed_in("bo", service.pass(peer(&ann), week));
    let bo_room = Room::join(endpoint(&bo).await, &ticket, stolen)
        .await
        .unwrap();
    let forged = signed_in("cy", Service::new().pass(peer(&cy), week));
    let _cy_room = Room::join(endpoint(&cy).await, &ticket, forged)
        .await
        .unwrap();
    let _di_room = join(&di, &ticket, "di").await.unwrap();
    let (old_conn, _) = join_on_31(&old, &ticket, "old").await;
    assert_eq!(old_conn.alpn(), ALPN_31);

    let all = |s: &RoomState| s.members.len() == 6;
    for room in [&host, &ann_room, &bo_room] {
        let s = wait_state(room, all).await;
        assert_eq!(verified(&s), ["ann"]);
    }
    // The member on `/31` is sent a room it can read, with no marks.
    let (_again, seen) = join_on_31(&old, &ticket, "old").await;
    assert_eq!(seen.members.len(), 6);
    assert_eq!(verified(&seen), [""; 0]);
}

#[tokio::test]
async fn an_expired_pass_joins_unmarked_and_a_fresh_one_marks_the_same_device() {
    let (clock, c) = TestClock::new();
    let service = Service::new();
    let host = host_pinning(c, &service, "host".into()).await;
    let (_, ticket) = invite(&host, OPEN).await;
    let key = SecretKey::generate();
    let hour = 60 * MINUTE;
    let short = service.pass(peer(&key), hour);
    clock.advance(hour + mosh_core::pass::CLOCK_SKEW_MS);

    let ann = Room::join(endpoint(&key).await, &ticket, signed_in("ann", short))
        .await
        .unwrap();
    let s = wait_state(&host, |s| s.members.contains_key(&ann.me())).await;
    assert_eq!(verified(&s), [""; 0]);
    ann.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;

    let long = service.pass(peer(&key), mosh_core::pass::PASS_LIFETIME_MS);
    let ann = Room::join(endpoint(&key).await, &ticket, signed_in("ann", long))
        .await
        .unwrap();
    let s = wait_state(&host, |s| s.members.contains_key(&ann.me())).await;
    assert_eq!(verified(&s), ["ann"]);
}

#[tokio::test]
async fn a_signed_in_host_is_marked_and_a_knock_keeps_its_mark_once_admitted() {
    let (_clock, c) = TestClock::new();
    let service = Service::new();
    let host_key = SecretKey::generate();
    let me = signed_in(
        "host",
        service.pass(peer(&host_key), mosh_core::pass::PASS_LIFETIME_MS),
    );
    let ep = endpoint(&host_key).await;
    let host = Room::start_host(ep, me, [], c, service.pinned())
        .await
        .unwrap();
    assert_eq!(verified(&host.state().borrow()), ["host"]);

    let (_, ticket) = invite(&host, ASK).await;
    let key = SecretKey::generate();
    let pass = service.pass(peer(&key), mosh_core::pass::PASS_LIFETIME_MS);
    let k = knock_as(&host, &key, &ticket, signed_in("ann", pass)).await;
    host.admit(k.knock).unwrap();
    let ann = finish(k).await.unwrap();
    let s = wait_state(&host, |s| s.members.contains_key(&ann.me())).await;
    assert_eq!(verified(&s), ["host", "ann"]);
}

/// A member's invite gets its friend to the door. The host's own friend goes through it.
#[tokio::test]
async fn a_members_friend_who_is_also_the_hosts_walks_in_with_no_knock() {
    let service = Service::new();
    let ada = Friend::new(&service, 1);
    let bix = Friend::new(&service, 2);
    let nova = Friend::new(&service, 3);
    let (room, at) = adas_room(&service, &ada).await;
    room.set_friends(FriendsDoor::WalkIn(vec![3]))
        .await
        .unwrap();
    let (_, open) = invite(&room, InvitePolicy::OPEN).await;
    let member_policy = InvitePolicy {
        always_ask: true,
        shared_knocks: true,
        ..ASK
    };
    let (_, offered) = invite(&room, member_policy).await;
    room.set_member_invite(Some(offered.join_code())).unwrap();

    let endpoint = endpoint(&bix.key).await;
    let member_at = PeerAddr {
        relay: None,
        direct: endpoint.addr().ip_addrs().copied().collect(),
    };
    let me = signed_in("bix", bix.pass);
    let member = Room::join(endpoint, &open, me).await.unwrap();
    let mut held = member.member_invite();
    tokio::time::timeout(WAIT, held.wait_for(Option::is_some))
        .await
        .expect("the member holds the code")
        .unwrap();

    let lobby = nova.lobby().await;
    bix.knows(&[(&nova, lobby.hint())]);
    nova.knows(&[(&bix, member_at)]);
    member.invite_friend(id(&service, &nova)).await.unwrap();
    let mut cards = nova.link.invites();
    let card = tokio::time::timeout(WAIT, cards.wait_for(|i| !i.is_empty()))
        .await
        .expect("the invite in time")
        .unwrap()[0];
    let code = lobby.fetch_code(&card).await.expect("a code");
    let mut ticket = RoomTicket::of_member_code(code).unwrap();
    ticket.addr = at;
    lobby.close().await;

    let (knocking, mut knocked) = oneshot::channel();
    let me = signed_in("nova", nova.pass);
    let ep = self::endpoint(&nova.key).await;
    let joined = Room::join_knocking(ep, &ticket, me, Some(knocking)).await;
    let _joined = joined.expect("she walks in");
    assert!(knocked.try_recv().is_err(), "no knock");
    wait_state(&room, |s| s.members.len() == 3).await;
}

/// FINDING: a member answers a fetch with `ASKING`, and the fetcher, a friend of the host,
/// knocks as a friend who asked. The host shares no member code at all.
#[tokio::test]
async fn a_member_cannot_make_its_friend_ask_the_host_with_a_code_it_made_up() {
    use mosh_core::friend::{MemberCode, Msg};
    use mosh_core::invite::{ASKING, Via};
    let service = Service::new();
    let (ada, bix, nova) = (
        Friend::new(&service, 1),
        Friend::new(&service, 2),
        Friend::new(&service, 3),
    );
    let (room, at) = adas_room(&service, &ada).await;
    room.set_friends(FriendsDoor::Knock(vec![3])).await.unwrap();
    let code = MemberCode {
        host: peer(&ada.key),
        token: ASKING,
    };
    let frame = Msg::Code {
        pass: bix.pass,
        code,
    }
    .to_bytes();
    let Ok(code) = mosh_core::friend::hear_code(
        &frame,
        &peer(&bix.key),
        service.pinned(),
        id(&service, &bix),
        wall_clock()(),
    ) else {
        return;
    };
    let mut ticket = RoomTicket::of_member_code(code).unwrap();
    ticket.addr = at;
    let _k = knock_as(&room, &nova.key, &ticket, signed_in("nova", nova.pass)).await;
    let knock = room.gate().unwrap().borrow().knocks[0].via;
    assert_ne!(
        knock,
        Via::Friend(id(&service, &nova)),
        "knocks as a friend"
    );
}

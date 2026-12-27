//! The friend link between real endpoints on loopback: who gets an answer, and what it says.

mod common;

use std::time::Duration;

use common::*;
use iroh::{EndpointAddr, EndpointId, SecretKey, TransportAddr};
use mosh_core::friend::{ALPN, ASK_BURST, HostTag, MAX_ASKERS, Msg, RoomNow, Seen, WalkIn};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::pass::{KeyId, Pass, ServiceKey};
use mosh_engine::{Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, bind, test_pass};
use tokio::sync::watch;

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;
const CY: u64 = 80_351_110_224_678_914;

fn service() -> SecretKey {
    SecretKey::from_bytes(&[7; 32])
}

fn pinned() -> Vec<ServiceKey> {
    vec![ServiceKey {
        id: KeyId(1),
        public: *service().public().as_bytes(),
    }]
}

/// Someone signed in: a device key, a pass for it and the friend link that holds both.
struct Person {
    discord: u64,
    secret: SecretKey,
    device: PeerId,
    pass: Pass,
    link: FriendLink,
}

fn person(discord: u64) -> Person {
    let secret = SecretKey::generate();
    let device = PeerId(*secret.public().as_bytes());
    let pass = test_pass(&service(), KeyId(1), discord, device).unwrap();
    let link = FriendLink::new(pinned(), pass, device).unwrap();
    Person {
        discord,
        secret,
        device,
        pass,
        link,
    }
}

impl Person {
    async fn lobby(&self) -> Lobby {
        Lobby::open(self.link.clone(), self.secret.clone(), Relays::Disabled)
            .await
            .unwrap()
    }

    async fn endpoint(&self) -> Endpoint {
        bind(self.secret.clone(), Relays::Disabled).await.unwrap()
    }

    /// Counts each of `friends` as a friend, at the device and address given.
    fn knows(&self, friends: &[(&Person, PeerAddr)]) {
        let mut book = FriendBook::default();
        for (friend, hint) in friends {
            book.note_device(friend.discord, friend.device, hint.clone());
        }
        self.link.set_book(book);
    }
}

fn hint(endpoint: &Endpoint) -> PeerAddr {
    PeerAddr {
        relay: None,
        direct: endpoint.addr().ip_addrs().copied().collect(),
    }
}

fn dial(device: PeerId, hint: &PeerAddr) -> EndpointAddr {
    let id = EndpointId::from_bytes(&device.0).unwrap();
    EndpointAddr::from_parts(id, hint.direct.iter().copied().map(TransportAddr::Ip))
}

async fn seen_when(
    seen: &mut watch::Receiver<Vec<Seen>>,
    pred: impl Fn(&[Seen]) -> bool,
) -> Vec<Seen> {
    let found = seen.wait_for(|s| pred(s));
    tokio::time::timeout(WAIT, found)
        .await
        .expect("the lobby saw it in time")
        .unwrap()
        .clone()
}

/// One ask as a peer that writes the bytes itself. `None` when the peer took the connection and
/// sent nothing back. A dial that fails is the test's own failure.
async fn raw_ask(endpoint: &Endpoint, to: EndpointAddr, frame: &[u8]) -> Option<Vec<u8>> {
    let conn = endpoint.connect(to, ALPN).await.expect("the dial");
    let (mut send, mut recv) = conn.open_bi().await.expect("a stream");
    let len = (frame.len() as u16).to_be_bytes();
    send.write_all(&len).await.ok()?;
    send.write_all(frame).await.ok()?;
    send.finish().ok()?;
    let read = tokio::time::timeout(WAIT, recv.read_to_end(1024));
    let bytes = read.await.expect("the peer closes in time").ok()?;
    // The frame, after its two bytes of length.
    (!bytes.is_empty()).then(|| bytes[2..].to_vec())
}

/// A connection on the friend link that never says a word.
async fn silent(to: EndpointAddr) -> iroh::endpoint::Connection {
    let key = SecretKey::generate();
    let endpoint = bind(key, Relays::Disabled).await.unwrap();
    endpoint.connect(to, ALPN).await.expect("the dial")
}

#[tokio::test]
async fn two_friends_with_the_lobby_open_see_each_other() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    ada.knows(&[(&bix, bix_lobby.hint())]);
    bix.knows(&[(&ada, ada_lobby.hint())]);

    let saw = seen_when(&mut ada_lobby.seen(), |s| !s.is_empty()).await;
    assert_eq!(saw.len(), 1);
    assert_eq!(
        (saw[0].discord.get(), saw[0].device, saw[0].room),
        (BIX, bix.device, None)
    );
    let saw = seen_when(&mut bix_lobby.seen(), |s| !s.is_empty()).await;
    assert_eq!((saw[0].discord.get(), saw[0].device), (ADA, ada.device));
}

#[tokio::test]
async fn a_stranger_with_a_valid_pass_gets_no_answer_at_all() {
    let (ada, cy) = (person(ADA), person(CY));
    let ada_lobby = ada.lobby().await;
    ada.knows(&[]);
    let mut learned = ada.link.learned();

    // Cy counts Ada as a friend and asks through a lobby of its own: one round, nobody seen.
    let cy_lobby = cy.lobby().await;
    let mut seen = cy_lobby.seen();
    seen.borrow_and_update();
    cy.knows(&[(&ada, ada_lobby.hint())]);
    tokio::time::timeout(WAIT, seen.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(seen.borrow().is_empty());
    cy_lobby.close().await;

    // The same ask written by hand: the stream ends with no byte.
    let ask = Msg::Ask { pass: cy.pass }.to_bytes();
    let to = dial(ada.device, &ada_lobby.hint());
    assert_eq!(raw_ask(&cy.endpoint().await, to, &ask).await, None);
    assert!(
        learned.try_recv().is_err(),
        "a stranger's device is not kept"
    );
}

#[tokio::test]
async fn a_friends_pass_from_another_device_gets_no_answer() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let ada_lobby = ada.lobby().await;
    ada.knows(&[(&bix, PeerAddr::default())]);
    let to = dial(ada.device, &ada_lobby.hint());

    // Cy replays Bix's pass over its own connection.
    let replayed = Msg::Ask { pass: bix.pass }.to_bytes();
    assert_eq!(
        raw_ask(&cy.endpoint().await, to.clone(), &replayed).await,
        None
    );
    // Bix itself is answered, so the pass was good.
    let answer = raw_ask(&bix.endpoint().await, to, &replayed).await.unwrap();
    let told = Msg::Answer {
        pass: ada.pass,
        room: None,
    };
    assert_eq!(Msg::parse(&answer), Ok(told));
}

#[tokio::test]
async fn a_friend_who_asks_first_is_learned_by_its_pass() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    // Ada counts Bix as a friend and has never seen a device of theirs.
    let mut book = FriendBook::default();
    book.befriend(BIX);
    ada.link.set_book(book);
    let mut learned = ada.link.learned();

    bix.knows(&[(&ada, ada_lobby.hint())]);
    seen_when(&mut bix_lobby.seen(), |s| !s.is_empty()).await;
    let (who, device) = learned.try_recv().unwrap();
    assert_eq!((who.get(), device), (BIX, bix.device));
}

#[tokio::test]
async fn a_device_that_asks_too_often_stops_being_answered() {
    let (ada, bix) = (person(ADA), person(BIX));
    let ada_lobby = ada.lobby().await;
    ada.knows(&[(&bix, PeerAddr::default())]);
    let to = dial(ada.device, &ada_lobby.hint());
    let endpoint = bix.endpoint().await;
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();

    for _ in 0..ASK_BURST {
        assert!(raw_ask(&endpoint, to.clone(), &ask).await.is_some());
    }
    assert_eq!(raw_ask(&endpoint, to, &ask).await, None);
}

#[tokio::test]
async fn a_host_and_its_guest_answer_from_inside_the_room() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let (host_ep, guest_ep) = (bix.endpoint().await, cy.endpoint().await);
    let (host_at, guest_at) = (hint(&host_ep), hint(&guest_ep));
    let host = Room::host(host_ep, "bix".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let _guest = Room::join(guest_ep, &ticket, "cy".into()).await.unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;
    bix.knows(&[(&ada, PeerAddr::default())]);
    cy.knows(&[(&ada, PeerAddr::default())]);

    let lobby = ada.lobby().await;
    let friends = [(&bix, host_at), (&cy, guest_at)];
    ada.knows(&friends);
    let saw = seen_when(&mut lobby.seen(), |s| s.len() == 2).await;
    for seen in &saw {
        let room = seen.room.expect("both are in the room");
        assert_eq!(
            (room.host, room.headcount, room.capacity),
            (Some(bix.device), 2, 16)
        );
        assert!(
            !room.walk_in,
            "the host's gate is shut until it says otherwise"
        );
    }

    // The host opens its gate to friends. Its own yes settles its guest's "ask the host".
    bix.link.set_walk_in_open(true);
    ada.knows(&friends);
    let open = |s: &[Seen]| s.len() == 2 && s.iter().all(|f| f.room.is_some_and(|r| r.walk_in));
    seen_when(&mut lobby.seen(), open).await;

    // What each said on the wire: the host a yes, the guest "ask the host".
    lobby.close().await;
    let asker = ada.endpoint().await;
    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    for (who, at, walk_in) in [
        (&bix, &friends[0].1, WalkIn::Yes),
        (&cy, &friends[1].1, WalkIn::AskHost),
    ] {
        let answer = raw_ask(&asker, dial(who.device, at), &ask).await.unwrap();
        let room = Some(RoomNow {
            host: HostTag::of(bix.device, ada.device),
            headcount: 2,
            capacity: 16,
            walk_in,
        });
        assert_eq!(
            Msg::parse(&answer),
            Ok(Msg::Answer {
                pass: who.pass,
                room
            })
        );
    }
}

#[tokio::test]
async fn a_room_without_a_friend_link_answers_nobody() {
    let ada = person(ADA);
    let (room, _) = host().await;
    let host_ep = endpoint().await;
    drop(room);
    // A host with no pass: its endpoint takes the friend link's name and says nothing on it.
    let at = hint(&host_ep);
    let device = PeerId(*host_ep.id().as_bytes());
    let _room = Room::host(host_ep, "host".into()).await.unwrap();
    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    assert_eq!(
        raw_ask(&ada.endpoint().await, dial(device, &at), &ask).await,
        None
    );
}

#[tokio::test]
async fn a_guests_friend_who_does_not_know_the_host_never_gets_its_key() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let guest_ep = cy.endpoint().await;
    let guest_at = hint(&guest_ep);
    let host = Room::host(bix.endpoint().await, "bix".into())
        .await
        .unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let _guest = Room::join(guest_ep, &ticket, "cy".into()).await.unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;
    cy.knows(&[(&ada, PeerAddr::default())]);

    // Ada is Cy's friend and has never met Bix, the host.
    let lobby = ada.lobby().await;
    ada.knows(&[(&cy, guest_at.clone())]);
    let saw = seen_when(&mut lobby.seen(), |s| !s.is_empty()).await;
    let room = saw[0].room.unwrap();
    assert_eq!((room.host, room.walk_in, room.headcount), (None, false, 2));
    lobby.close().await;

    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    let answer = raw_ask(&ada.endpoint().await, dial(cy.device, &guest_at), &ask).await;
    let answer = answer.unwrap();
    let key = bix.device.0;
    assert!(
        !answer.windows(32).any(|w| w == key),
        "the host's key is not on the wire"
    );
}

#[tokio::test]
async fn silent_connections_do_not_keep_a_friend_from_being_answered() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = ada.lobby().await;
    ada.knows(&[(&bix, PeerAddr::default())]);
    let to = dial(ada.device, &lobby.hint());

    let mut held = Vec::new();
    for _ in 0..80 {
        held.push(silent(to.clone()).await);
    }
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    assert!(raw_ask(&bix.endpoint().await, to, &ask).await.is_some());
}

#[tokio::test]
async fn keys_minted_to_fill_the_limiter_do_not_lock_a_known_friend_out() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = ada.lobby().await;
    ada.knows(&[(&bix, PeerAddr::default())]);
    let to = dial(ada.device, &lobby.hint());

    // A few at a time: a thousand handshakes at once starve a small machine's own dials.
    let at_once = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
    let mut minted = tokio::task::JoinSet::new();
    for _ in 0..MAX_ASKERS + 16 {
        let (to, at_once) = (to.clone(), at_once.clone());
        minted.spawn(async move {
            let _turn = at_once.acquire_owned().await.unwrap();
            drop(silent(to).await);
        });
    }
    while let Some(dialed) = minted.join_next().await {
        dialed.expect("every minted key reached the lobby");
    }
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    assert!(raw_ask(&bix.endpoint().await, to, &ask).await.is_some());
}

#[tokio::test]
async fn a_friend_who_is_here_does_not_wait_on_devices_that_are_not() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(&[(&ada, PeerAddr::default())]);
    // A device that was bound once and is gone: its ask runs out its whole deadline.
    let gone = person(CY);
    let gone_at = hint(&gone.endpoint().await);
    ada.knows(&[(&gone, gone_at), (&bix, bix_lobby.hint())]);

    let found = ada_lobby.seen();
    let mut found = found.clone();
    let quick = tokio::time::timeout(Duration::from_secs(3), found.wait_for(|s| !s.is_empty()));
    assert_eq!(quick.await.unwrap().unwrap()[0].device, bix.device);
}

#[tokio::test]
async fn silent_strangers_do_not_keep_a_friends_new_device_from_being_answered() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = ada.lobby().await;
    // Ada counts Bix as a friend and holds no device of theirs.
    let mut book = FriendBook::default();
    book.befriend(BIX);
    ada.link.set_book(book);
    let to = dial(ada.device, &lobby.hint());

    let mut held = Vec::new();
    for _ in 0..20 {
        held.push(silent(to.clone()).await);
    }
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    assert!(raw_ask(&bix.endpoint().await, to, &ask).await.is_some());
}

#[tokio::test]
async fn silent_connections_do_not_keep_a_guest_from_answering_a_friend() {
    let (ada, cy) = (person(ADA), person(CY));
    let (host, ticket) = host().await;
    let guest_ep = cy.endpoint().await;
    let to = dial(cy.device, &hint(&guest_ep));
    let _guest = Room::join(guest_ep, &ticket, "cy".into()).await.unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;
    cy.knows(&[(&ada, PeerAddr::default())]);

    let mut held = Vec::new();
    for _ in 0..80 {
        held.push(silent(to.clone()).await);
    }
    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    assert!(raw_ask(&ada.endpoint().await, to, &ask).await.is_some());
}

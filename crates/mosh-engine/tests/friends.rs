//! The friend link between real endpoints on loopback: who gets an answer, and what it says.

mod common;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use iroh::{EndpointAddr, EndpointId, SecretKey, TransportAddr};
use mosh_core::friend::{
    ALPN, ASK_BURST, HostTag, Invite, MAX_ASKERS, Msg, RoomNow, Seen, WalkIn, WatchMsg,
};
use mosh_core::friend_invite::{INVITE_TTL_MS, Pending};
use mosh_core::friends::Friends;
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::pass::{DiscordId, KeyId, Pass, ServiceKey};
use mosh_core::wire::MAX_MEMBERS;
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

/// Dead devices are asked at an address that takes each packet and answers none, so each holds
/// one of the 32 slots for the whole 6 s of an ask.
#[tokio::test]
async fn a_live_friend_shows_in_the_first_round_past_many_dead_devices() {
    let (ada, bix) = (person(ADA), person(BIX));
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, PeerAddr::default())]);
    let lobby = ada.lobby().await;
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let nowhere = PeerAddr {
        relay: None,
        direct: vec![silent.local_addr().unwrap()],
    };
    let mut book = FriendBook::default();
    for friend in 0..64 {
        for _ in 0..4 {
            let device = PeerId(*SecretKey::generate().public().as_bytes());
            book.note_device(1000 + friend, device, nowhere.clone());
        }
    }
    book.note_device(BIX, bix.device, bix_lobby.hint());

    let mut seen = lobby.seen();
    ada.link.set_book(book);
    // The live device is among the first 65 asked, so its slot comes after two rounds of 6 s at
    // the latest. In no order it could wait for all 256 dead ones.
    let found = tokio::time::timeout(Duration::from_secs(30), seen.wait_for(|s| !s.is_empty()));
    let found = found.await.expect("in the first round").unwrap().clone();
    assert_eq!((found.len(), found[0].device), (1, bix.device));
}

/// The directory's word alone does not make a device one the app has heard. Its first ask does.
#[tokio::test]
async fn a_listed_device_is_learned_the_first_time_it_asks() {
    let (ada, bix) = (person(ADA), person(BIX));
    let ada_lobby = ada.lobby().await;
    let endpoint = bix.endpoint().await;
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    let to = dial(ada.device, &ada_lobby.hint());
    let mut learned = ada.link.learned();

    let key = data_encoding::HEXLOWER.encode(&bix.device.0);
    // `listed` last: the ask after the loop meets the book that case left.
    for (list, news) in [("devices", false), ("heard", false), ("listed", true)] {
        let file = format!(r#"{{"friends":[{{"id":"{BIX}","{list}":["{key}"]}}]}}"#);
        let mut book = FriendBook::default();
        for friend in Friends::parse(&file).unwrap().iter() {
            book.note_friend(friend, |_| PeerAddr::default());
        }
        ada.link.set_book(book);
        assert!(raw_ask(&endpoint, to.clone(), &ask).await.is_some());
        let got = learned.try_recv().ok();
        assert_eq!(got, news.then_some((id(&bix), bix.device)), "{list}");
    }
    // Once, and not at the next ask.
    assert!(raw_ask(&endpoint, to, &ask).await.is_some());
    assert!(learned.try_recv().is_err());
}

/// The app saves a learned device and then tells the link, which may hold a book read before the
/// save.
#[tokio::test]
async fn a_kept_device_is_not_learned_again_from_a_book_that_lists_it() {
    let (ada, bix) = (person(ADA), person(BIX));
    let ada_lobby = ada.lobby().await;
    let key = data_encoding::HEXLOWER.encode(&bix.device.0);
    let file = format!(r#"{{"friends":[{{"id":"{BIX}","listed":["{key}"]}}]}}"#);
    let mut book = FriendBook::default();
    for friend in Friends::parse(&file).unwrap().iter() {
        book.note_friend(friend, |_| PeerAddr::default());
    }
    ada.link.set_book(book);
    ada.link.keep(id(&bix), bix.device, PeerAddr::default());

    let mut learned = ada.link.learned();
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    let to = dial(ada.device, &ada_lobby.hint());
    assert!(raw_ask(&bix.endpoint().await, to, &ask).await.is_some());
    assert!(learned.try_recv().is_err());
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

/// What the app does: the lobby closes, a room binds the same key, and the same link answers.
#[tokio::test]
async fn a_member_that_closed_its_lobby_to_join_answers_a_third_friend_from_the_room() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let host_ep = ada.endpoint().await;
    let host = Room::host(host_ep, "ada".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    bix.knows(&[(&cy, PeerAddr::default())]);
    let lobby = bix.lobby().await;
    lobby.close().await;

    let guest_ep = bix.endpoint().await;
    let guest_at = hint(&guest_ep);
    let _guest = Room::join(guest_ep, &ticket, "bix".into()).await.unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;

    let ask = Msg::Ask { pass: cy.pass }.to_bytes();
    let answer = raw_ask(&cy.endpoint().await, dial(bix.device, &guest_at), &ask).await;
    let room = Some(RoomNow {
        host: HostTag::of(ada.device, cy.device),
        headcount: 2,
        capacity: 16,
        walk_in: WalkIn::AskHost,
    });
    assert_eq!(
        Msg::parse(&answer.unwrap()),
        Ok(Msg::Answer {
            pass: bix.pass,
            room
        })
    );
}

#[tokio::test]
async fn a_revoked_link_answers_nobody_while_silent_connections_hold_it() {
    let (ada, bix) = (person(ADA), person(BIX));
    ada.knows(&[(&bix, PeerAddr::default())]);
    let host_ep = ada.endpoint().await;
    let at = hint(&host_ep);
    let _room = Room::host(host_ep, "ada".into()).await.unwrap();
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    let from = bix.endpoint().await;
    assert!(raw_ask(&from, dial(ada.device, &at), &ask).await.is_some());

    // Each connection that has not asked yet holds the link for seconds. Signing out must not
    // wait for them.
    let _held = [
        silent(dial(ada.device, &at)).await,
        silent(dial(ada.device, &at)).await,
    ];
    ada.link.revoke();
    assert_eq!(raw_ask(&from, dial(ada.device, &at), &ask).await, None);
    // A new sign-in answers again.
    let again = FriendLink::new(pinned(), ada.pass, ada.device).unwrap();
    let mut book = FriendBook::default();
    book.note_device(BIX, bix.device, PeerAddr::default());
    again.set_book(book);
    let asker = bix.endpoint().await;
    assert!(raw_ask(&asker, dial(ada.device, &at), &ask).await.is_some());
}

#[tokio::test]
async fn closing_the_lobby_does_not_wait_on_an_ask_to_a_friend_who_is_away() {
    let (ada, bix) = (person(ADA), person(BIX));
    // An address nobody answers on.
    let nowhere = hint(&bind(SecretKey::generate(), Relays::Disabled).await.unwrap());
    ada.knows(&[(&bix, nowhere)]);
    let lobby = ada.lobby().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let began = std::time::Instant::now();
    lobby.close().await;
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
    // The key is free for a room at once.
    let _room = Room::host(ada.endpoint().await, "ada".into())
        .await
        .unwrap();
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

/// The person's Discord id, as their checked pass names it.
fn id(who: &Person) -> DiscordId {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let checked = who
        .pass
        .verify(&pinned(), &who.device, now.as_millis() as u64);
    checked.unwrap().discord()
}

/// The bytes of an invite from `host` into a room of `headcount`.
fn invite_frame(host: &Person, headcount: u8) -> Vec<u8> {
    let invite = Invite {
        headcount,
        capacity: MAX_MEMBERS as u8,
    };
    Msg::Invite {
        pass: host.pass,
        invite,
    }
    .to_bytes()
}

async fn invites_when(
    invites: &mut watch::Receiver<Vec<Pending>>,
    pred: impl Fn(&[Pending]) -> bool,
) -> Vec<Pending> {
    let found = invites.wait_for(|i| pred(i));
    tokio::time::timeout(WAIT, found)
        .await
        .expect("the invites matched in time")
        .unwrap()
        .clone()
}

/// A room `host` hosts, and where to dial it.
async fn hosted_by(host: &Person) -> (Room, PeerAddr) {
    let endpoint = host.endpoint().await;
    let at = hint(&endpoint);
    let room = Room::host(endpoint, "host".into()).await.unwrap();
    (room, at)
}

#[tokio::test]
async fn a_host_invites_a_friend_it_sees_and_the_friends_lobby_shows_it() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let (room, room_at) = hosted_by(&ada).await;
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, room_at)]);
    ada.knows(&[(&bix, bix_lobby.hint())]);

    let mut seen = room.friends_seen().expect("Ada is signed in");
    let saw = seen_when(&mut seen, |s| !s.is_empty()).await;
    assert_eq!(saw[0].discord, id(&bix));
    room.invite_friend(saw[0].discord).await.unwrap();

    let shown = invites_when(&mut bix.link.invites(), |i| !i.is_empty()).await;
    let invite = Invite {
        headcount: 1,
        capacity: MAX_MEMBERS as u8,
    };
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].from, shown[0].host, shown[0].invite),
        (id(&ada), ada.device, invite)
    );
    let ttl = Duration::from_millis(INVITE_TTL_MS);
    let left = bix.link.invite_time_left(&shown[0]);
    assert!(left <= ttl && left > ttl - WAIT, "{left:?}");

    let mut gate = room.gate_watch();
    let listed = gate.wait_for(|g| !g.invited.is_empty());
    let listed = tokio::time::timeout(WAIT, listed).await.unwrap().unwrap();
    assert_eq!(listed.invited, [id(&bix)]);
    drop(listed);

    assert!(
        room.invite_friend(id(&cy)).await.is_err(),
        "no device of Cy's is known"
    );
}

#[tokio::test]
async fn an_invite_from_anyone_but_a_friend_is_never_shown() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let bix_lobby = bix.lobby().await;
    // Bix counts Ada as a friend and has never seen a device of hers.
    let mut book = FriendBook::default();
    book.befriend(ADA);
    bix.link.set_book(book);
    let to = dial(bix.device, &bix_lobby.hint());
    let mut learned = bix.link.learned();
    let invites = bix.link.invites();

    // Cy's own invite, then Ada's replayed from Cy's device. Neither gets a frame back.
    let cys = cy.endpoint().await;
    for frame in [invite_frame(&cy, 1), invite_frame(&ada, 1)] {
        assert_eq!(raw_ask(&cys, to.clone(), &frame).await, None);
        assert!(invites.borrow().is_empty());
    }
    assert!(
        learned.try_recv().is_err(),
        "a stranger's device is not kept"
    );

    // Ada's from Ada's device shows, and gets no frame back either.
    let answer = raw_ask(&ada.endpoint().await, to, &invite_frame(&ada, 1)).await;
    assert_eq!(answer, None);
    assert_eq!(invites.borrow().len(), 1);
    assert_eq!(learned.try_recv().unwrap(), (id(&ada), ada.device));
}

#[tokio::test]
async fn a_fourth_invite_inside_the_window_changes_nothing() {
    let (ada, bix) = (person(ADA), person(BIX));
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, PeerAddr::default())]);
    let to = dial(bix.device, &bix_lobby.hint());
    let mut invites = bix.link.invites();
    let endpoint = ada.endpoint().await;

    for headcount in 1..=3 {
        raw_ask(&endpoint, to.clone(), &invite_frame(&ada, headcount)).await;
        assert_eq!(invites.borrow()[0].invite.headcount, headcount);
    }
    let third = invites.borrow_and_update().clone();
    raw_ask(&endpoint, to, &invite_frame(&ada, 4)).await;
    assert!(!invites.has_changed().unwrap());
    assert_eq!(*invites.borrow(), third);
}

#[tokio::test]
async fn a_dismissed_invite_is_gone_and_a_taken_one_is_given_once() {
    let (ada, bix) = (person(ADA), person(BIX));
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, PeerAddr::default())]);
    let to = dial(bix.device, &bix_lobby.hint());
    let invites = bix.link.invites();
    let endpoint = ada.endpoint().await;
    let from = id(&ada);

    raw_ask(&endpoint, to.clone(), &invite_frame(&ada, 1)).await;
    assert_eq!(invites.borrow().len(), 1);
    bix.link.dismiss_invite(from);
    assert!(invites.borrow().is_empty());
    assert_eq!(bix.link.take_invite(from), None);

    raw_ask(&endpoint, to, &invite_frame(&ada, 1)).await;
    let taken = bix.link.take_invite(from).map(|p| p.host);
    assert_eq!(taken, Some(ada.device));
    assert!(invites.borrow().is_empty());
    assert_eq!(bix.link.take_invite(from), None);
}

#[tokio::test]
async fn an_invite_is_withdrawn_once_its_host_answers_with_no_room() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (room, room_at) = hosted_by(&ada).await;
    let bix_lobby = bix.lobby().await;
    ada.knows(&[(&bix, bix_lobby.hint())]);
    bix.knows(&[(&ada, room_at.clone())]);
    room.invite_friend(id(&bix)).await.unwrap();
    let mut invites = bix.link.invites();
    invites_when(&mut invites, |i| !i.is_empty()).await;

    // A round that finds Ada still hosting keeps the invite.
    bix.knows(&[(&ada, room_at)]);
    let hosting = |s: &[Seen]| s.iter().any(|f| f.room.is_some());
    seen_when(&mut bix_lobby.seen(), hosting).await;
    assert_eq!(invites.borrow().len(), 1);

    room.end().await;
    let ada_lobby = ada.lobby().await;
    bix.knows(&[(&ada, ada_lobby.hint())]);
    invites_when(&mut invites, |i| i.is_empty()).await;
}

#[tokio::test]
async fn a_guest_with_no_code_and_an_unsigned_host_invite_nobody() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let (room, _) = hosted_by(&bix).await;
    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    let guest = Room::join(cy.endpoint().await, &ticket, "cy".into())
        .await
        .unwrap();
    let ada_lobby = ada.lobby().await;
    ada.knows(&[(&bix, PeerAddr::default()), (&cy, PeerAddr::default())]);
    bix.knows(&[(&ada, ada_lobby.hint())]);
    cy.knows(&[(&ada, ada_lobby.hint())]);
    let invites = ada.link.invites();

    let refused = guest.invite_friend(id(&ada)).await.unwrap_err();
    let why = "the host has not let members invite friends";
    assert_eq!(refused.to_string(), why);
    let (unsigned, _) = host().await;
    assert!(unsigned.friends_seen().is_none());
    assert!(unsigned.invite_friend(id(&ada)).await.is_err());
    assert!(invites.borrow().is_empty());

    // The same friend, from the host.
    room.invite_friend(id(&ada)).await.unwrap();
    let mut invites = ada.link.invites();
    let shown = invites_when(&mut invites, |i| !i.is_empty()).await;
    let invite = shown[0].invite;
    assert_eq!((shown[0].host, invite.headcount), (bix.device, 2));
}

#[tokio::test]
async fn an_invite_that_could_not_be_sent_lists_nobody() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (room, _) = hosted_by(&ada).await;
    // Bix's only device, with nowhere to dial it.
    ada.knows(&[(&bix, PeerAddr::default())]);

    let failed = room.invite_friend(id(&bix)).await.unwrap_err();
    assert!(failed.to_string().contains("could not reach"), "{failed}");

    // Answered after every command before it, so the view is as new as the failure.
    room.set_known(Vec::new()).await.unwrap();
    assert_eq!(room.gate_watch().borrow().invited, []);
}

#[tokio::test]
async fn a_failed_second_invite_leaves_the_first_standing() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (room, _) = hosted_by(&ada).await;
    let bix_lobby = bix.lobby().await;
    ada.knows(&[(&bix, bix_lobby.hint())]);
    room.invite_friend(id(&bix)).await.unwrap();

    bix_lobby.close().await;
    ada.knows(&[(&bix, PeerAddr::default())]);
    let failed = room.invite_friend(id(&bix)).await.unwrap_err();
    assert!(failed.to_string().contains("could not reach"), "{failed}");
    // Answered after every command before it, so the view is as new as the failure.
    room.set_known(Vec::new()).await.unwrap();
    assert_eq!(room.gate_watch().borrow().invited, [id(&bix)]);
}

#[tokio::test]
async fn a_rooms_asking_does_not_keep_a_dropped_friend_link_answering() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (room, room_at) = hosted_by(&ada).await;
    // A device that never answers, so the room's first round is still out when the link drops.
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let silent_at = PeerAddr {
        relay: None,
        direct: vec![silent.local_addr().unwrap()],
    };
    let mut book = FriendBook::default();
    book.befriend(BIX);
    book.note_device(CY, person(CY).device, silent_at);
    ada.link.set_book(book);
    room.friends_seen().expect("Ada is signed in");
    let mut packet = [0; 2048];
    let dialed = silent.recv_from(&mut packet);
    tokio::time::timeout(WAIT, dialed).await.unwrap().unwrap();

    let to = dial(ada.device, &room_at);
    let ask = Msg::Ask { pass: bix.pass }.to_bytes();
    let endpoint = bix.endpoint().await;
    assert!(raw_ask(&endpoint, to.clone(), &ask).await.is_some());

    drop(ada.link);
    assert_eq!(raw_ask(&endpoint, to, &ask).await, None);
    assert!(room.friends_seen().is_none());
}

#[tokio::test]
async fn a_room_asks_from_the_new_friend_link_after_a_new_sign_in() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let (room, _) = hosted_by(&ada).await;
    let (bix_lobby, cy_lobby) = (bix.lobby().await, cy.lobby().await);
    bix.knows(&[(&ada, PeerAddr::default())]);
    cy.knows(&[(&ada, PeerAddr::default())]);
    ada.knows(&[(&bix, bix_lobby.hint())]);
    let mut before = room.friends_seen().expect("Ada is signed in");
    seen_when(&mut before, |s| !s.is_empty()).await;

    drop(ada.link);
    let link = FriendLink::new(pinned(), ada.pass, ada.device).unwrap();
    let mut book = FriendBook::default();
    book.note_device(CY, cy.device, cy_lobby.hint());
    link.set_book(book);

    let mut after = room.friends_seen().expect("Ada is signed in again");
    let saw = seen_when(&mut after, |s| !s.is_empty()).await;
    assert_eq!(
        saw.iter().map(|f| f.device).collect::<Vec<_>>(),
        [cy.device]
    );
    // The old watch ends, so nobody waits on the old friends.
    let ended = tokio::time::timeout(WAIT, before.wait_for(|_| false)).await;
    assert!(ended.expect("the old watch ended").is_err());
}

#[tokio::test]
async fn unfriending_takes_the_friends_invite_away() {
    let (ada, bix) = (person(ADA), person(BIX));
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, PeerAddr::default())]);
    let to = dial(bix.device, &bix_lobby.hint());
    let invites = bix.link.invites();
    raw_ask(&ada.endpoint().await, to, &invite_frame(&ada, 1)).await;
    assert_eq!(invites.borrow().len(), 1);

    bix.knows(&[]);
    assert!(invites.borrow().is_empty());
    assert_eq!(bix.link.take_invite(id(&ada)), None);
}

/// The next connection to `endpoint`, held before its handshake: the dialer waits in its connect
/// until [`heard`] takes it.
async fn dialed(endpoint: &Endpoint) -> iroh::endpoint::Incoming {
    let incoming = tokio::time::timeout(WAIT, endpoint.accept()).await;
    incoming
        .expect("a dial in time")
        .expect("the endpoint is up")
}

/// The frame the dialer writes on its first stream. `None` when it goes without writing one.
async fn heard(incoming: iroh::endpoint::Incoming) -> Option<Vec<u8>> {
    let read = async {
        let conn = incoming.accept().ok()?.await.ok()?;
        let (_send, mut recv) = conn.accept_bi().await.ok()?;
        let bytes = recv.read_to_end(1024).await.ok()?;
        conn.close(0u32.into(), b"");
        // The frame, after its two bytes of length.
        bytes.get(2..).map(<[u8]>::to_vec)
    };
    let read = tokio::time::timeout(WAIT, read).await;
    read.expect("the dialer finishes in time")
}

#[tokio::test]
async fn a_revoked_link_sends_no_invite_even_one_already_dialing() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let to = dial(bix.device, &hint(&peer));
    let from = ada.endpoint().await;
    let invite = Invite {
        headcount: 1,
        capacity: MAX_MEMBERS as u8,
    };
    let send = || {
        let (link, from, to) = (ada.link.clone(), from.clone(), to.clone());
        tokio::spawn(async move { link.send_invite(&from, to, invite).await })
    };

    let sending = send();
    let incoming = dialed(&peer).await;
    ada.link.revoke();
    assert_eq!(heard(incoming).await, None);
    assert!(!sending.await.unwrap());

    let sending = send();
    assert_eq!(heard(dialed(&peer).await).await, None);
    assert!(!sending.await.unwrap());
}

#[tokio::test]
async fn a_rooms_asking_stops_once_its_link_is_revoked() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (room, _) = hosted_by(&ada).await;
    let peer = bix.endpoint().await;
    let at = hint(&peer);
    ada.knows(&[(&bix, at.clone())]);
    let mut seen = room.friends_seen().expect("Ada is signed in");
    let first = heard(dialed(&peer).await).await.expect("a watch");
    let watch = WatchMsg::Watch { pass: ada.pass };
    assert_eq!(WatchMsg::parse(&first), Ok(watch));

    // Each new book starts a round. Revoked while this one's ask dials, it says nothing.
    ada.knows(&[(&bix, at.clone())]);
    let incoming = dialed(&peer).await;
    ada.link.revoke();
    assert_eq!(heard(incoming).await, None);

    // The next round does not dial, and the asking ends.
    ada.knows(&[(&bix, at)]);
    let ended = tokio::time::timeout(WAIT, seen.wait_for(|_| false)).await;
    assert!(ended.expect("the asking ended").is_err());
    let again = tokio::time::timeout(Duration::from_secs(1), peer.accept()).await;
    assert!(again.is_err(), "a revoked link dialed");
}

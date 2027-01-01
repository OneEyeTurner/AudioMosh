//! A member's invite between real endpoints on loopback: who is sent the host's code, who may
//! fetch it from a member, and what the friend does with it.
mod common;

use std::net::Ipv4Addr;
use std::time::Duration;

use common::freeze::Peer;
use common::*;
use iroh::endpoint::{ConnectOptions, RecvStream, SendStream, presets};
use iroh::{EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr};
use mosh_core::avatar::Avatar;
use mosh_core::friend::{ALPN, HostTag, Msg, RoomNow, Seen, WATCH_ALPN, WalkIn, WatchMsg};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InviteToken;
use mosh_core::pass::{KeyId, Pass, ServiceKey};
use mosh_core::room::Profile;
use mosh_core::wire::{ALPN_35, HostMsg, ProfileJoinCode, encode_frame};
use mosh_engine::{
    Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, RoomTicket, bind, test_pass,
};
use tokio::sync::watch;

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;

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

async fn send_frame(send: &mut SendStream, frame: &[u8]) {
    let len = (frame.len() as u16).to_be_bytes();
    send.write_all(&len).await.unwrap();
    send.write_all(frame).await.unwrap();
}

/// The next frame, after its two bytes of length.
async fn read_frame(recv: &mut RecvStream) -> Vec<u8> {
    let read = async {
        let mut len = [0; 2];
        recv.read_exact(&mut len).await.unwrap();
        let mut frame = vec![0; usize::from(u16::from_be_bytes(len))];
        recv.read_exact(&mut frame).await.unwrap();
        frame
    };
    tokio::time::timeout(WAIT, read).await.expect("a frame")
}

/// Waits until `room` holds `want` as the code its friends knock with.
async fn wait_code(room: &Room, want: Option<&str>) {
    let mut rx = room.member_invite();
    let held = rx.wait_for(|c| c.as_ref().map(ProfileJoinCode::as_str) == want);
    tokio::time::timeout(WAIT, held)
        .await
        .expect("the code never matched")
        .unwrap();
}

/// Every member invite code `raw` reads until `quiet` passes with no message of any kind, or the
/// connection ends.
async fn codes_read(raw: &mut RawGuest, quiet: Duration) -> Vec<Option<String>> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(quiet, raw.next_msg()).await {
        if let HostMsg::MemberInvite(c) = msg {
            read.push(c.map(|c| c.as_str().to_owned()));
        }
    }
    read
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_hold_the_hosts_member_code_until_it_changes_or_is_taken_back() {
    let (h, ticket) = host().await;
    let (first, second) = (code(h.peer(), 1), code(h.peer(), 2));
    let early = guest(&ticket, "early").await;
    assert!(early.member_invite().borrow().is_none());
    h.set_member_invite(Some(first.clone())).unwrap();
    wait_code(&early, Some(&first)).await;
    let late = guest(&ticket, "late").await;
    wait_code(&late, Some(&first)).await;
    assert!(
        h.member_invite().borrow().is_none(),
        "a host is sent no code"
    );
    h.set_member_invite(Some(second.clone())).unwrap();
    for g in [&early, &late] {
        wait_code(g, Some(&second)).await;
        assert!(
            g.profile_join().borrow().is_none(),
            "the two codes are apart"
        );
    }
    h.set_member_invite(None).unwrap();
    for g in [&early, &late] {
        wait_code(g, None).await;
    }
    assert!(early.set_member_invite(Some(first)).is_err(), "host only");
    assert!(h.set_member_invite(Some("mosh2 no".into())).is_err());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_guest_and_a_listener_are_sent_no_member_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    let mut new = RawGuest::join(&ticket, "new").await;
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_35).await;
    let listener = Profile {
        listen_only: true,
        ..Profile::new("listener", Avatar::default())
    };
    let listener = Room::join(endpoint().await, &ticket, listener)
        .await
        .unwrap();
    h.set_member_invite(None).unwrap();
    h.set_member_invite(Some(shared.clone())).unwrap();
    let quiet = Duration::from_millis(500);
    let read = codes_read(&mut new, quiet).await;
    assert_eq!(read.last(), Some(&Some(shared)));
    assert!(codes_read(&mut old, quiet).await.is_empty());
    assert!(old.conn.close_reason().is_none());
    assert!(listener.member_invite().borrow().is_none());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_member_is_never_sent_the_member_code_that_replaces_its_own() {
    let (h, ticket) = host().await;
    let stays = guest(&ticket, "stays").await;
    for round in 0..20u8 {
        let mut kicked = RawGuest::join(&ticket, "kicked").await;
        let fresh = code(h.peer(), 100 + round);
        h.kick(kicked.me).unwrap();
        // Queued right behind the kick, while the kicked member's connection lingers.
        h.set_member_invite(Some(fresh.clone())).unwrap();
        let read = codes_read(&mut kicked, WAIT).await;
        assert!(!read.contains(&Some(fresh.clone())), "round {round}");
        wait_code(&stays, Some(&fresh)).await;
    }
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_or_handed_over_member_forgets_the_member_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    let kicked = guest(&ticket, "kicked").await;
    let heir = guest(&ticket, "heir").await;
    for g in [&kicked, &heir] {
        wait_code(g, Some(&shared)).await;
    }
    h.kick(kicked.me()).unwrap();
    wait_code(&kicked, None).await;
    h.transfer(heir.me()).await.unwrap();
    wait_state(&heir, |s| s.host == heir.me()).await;
    wait_code(&heir, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_forgets_the_member_code_once_its_link_is_lost() {
    let (h, ticket) = Peer::host("host").await;
    let g = guest(&ticket, "ann").await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    wait_code(&g, Some(&shared)).await;
    h.freeze();
    let mut rx = g.member_invite();
    tokio::time::timeout(Duration::from_secs(16), rx.wait_for(Option::is_none))
        .await
        .expect("still held after the host vanished")
        .unwrap();
}

/// The room's state is the lying host's own word, so the connection's key vouches for a code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_code_that_names_another_computer_is_dropped_and_the_link_stays() {
    let ep = endpoint().await;
    let host = mosh_core::ids::PeerId(*ep.id().as_bytes());
    let victim = stranger();
    let ticket = RoomTicket {
        addr: ep.addr(),
        invite: InviteToken([1; 16]),
    };
    let lying = tokio::spawn(lying_host(ep, victim));
    let g = guest(&ticket, "ann").await;
    let (conn, mut send) = lying.await.unwrap();
    let mut say = async |code: String| {
        let msg = HostMsg::MemberInvite(Some(ProfileJoinCode::new(code).unwrap()));
        send.write_all(&encode_frame(&msg)).await.unwrap();
    };
    let own = code(host, 1);
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    say(code(victim, 2)).await;
    wait_code(&g, None).await;
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    say("mosh2aaaa".into()).await;
    wait_code(&g, None).await;
    assert!(conn.close_reason().is_none(), "the link stays");
}

/// An app from before `audiomosh/37`: it lists only the watch's first name and the ask.
async fn old_app(secret: SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(secret)
        .alpns(vec![WATCH_ALPN.to_vec(), ALPN.to_vec()])
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_new_app_says_over_the_watch_that_it_reads_a_members_invite() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(&[(&ada, PeerAddr::default())]);
    ada.knows(&[(&bix, bix_lobby.hint())]);

    let mut seen = ada_lobby.seen();
    let saw = seen_when(&mut seen, |s| !s.is_empty()).await;
    assert!(saw[0].member_invites, "from the Answer");
    // A room Bix hosts reaches Ada as a Now.
    let room = Room::host(bix.endpoint().await, "bix".into())
        .await
        .unwrap();
    let saw = seen_when(&mut seen, |s| s.iter().any(|f| f.room.is_some())).await;
    assert!(saw[0].member_invites, "and from each Now");
    room.leave().await;
}

#[tokio::test]
async fn an_old_app_that_answers_reads_no_members_invite() {
    let (ada, bix) = (person(ADA), person(BIX));
    let old = old_app(bix.secret.clone()).await;
    let old_at = hint(&old);
    let pass = bix.pass;
    let host = HostTag::of(bix.device, ada.device);
    let room = Some(RoomNow {
        host,
        headcount: 1,
        capacity: 16,
        walk_in: WalkIn::No,
    });
    let answering = tokio::spawn(async move {
        let conn = old.accept().await.unwrap().accept().unwrap().await.unwrap();
        assert_eq!(conn.alpn(), WATCH_ALPN);
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let watch = read_frame(&mut recv).await;
        assert!(matches!(
            WatchMsg::parse(&watch),
            Ok(WatchMsg::Watch { .. })
        ));
        send_frame(&mut send, &Msg::Answer { pass, room: None }.to_bytes()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        send_frame(&mut send, &WatchMsg::Now { room }.to_bytes()).await;
        (old, conn, send)
    });

    let ada_lobby = ada.lobby().await;
    let mut seen = ada_lobby.seen();
    ada.knows(&[(&bix, old_at)]);
    let saw = seen_when(&mut seen, |s| !s.is_empty()).await;
    assert!(!saw[0].member_invites);
    let saw = seen_when(&mut seen, |s| s.iter().any(|f| f.room.is_some())).await;
    assert!(!saw[0].member_invites);
    answering.await.unwrap();
}

#[tokio::test]
async fn an_old_app_that_watches_is_served_as_before() {
    let (ada, bix) = (person(ADA), person(BIX));
    let bix_lobby = bix.lobby().await;
    bix.knows(&[(&ada, PeerAddr::default())]);

    let endpoint = old_app(ada.secret.clone()).await;
    let older = ConnectOptions::new().with_additional_alpns(vec![ALPN.to_vec()]);
    let to = dial(bix.device, &bix_lobby.hint());
    let connecting = endpoint.connect_with_opts(to, WATCH_ALPN, older);
    let conn = connecting.await.unwrap().await.unwrap();
    assert_eq!(conn.alpn(), WATCH_ALPN);
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send_frame(&mut send, &WatchMsg::Watch { pass: ada.pass }.to_bytes()).await;
    let answer = Msg::Answer {
        pass: bix.pass,
        room: None,
    };
    assert_eq!(Msg::parse(&read_frame(&mut recv).await), Ok(answer));
    let beat = read_frame(&mut recv).await;
    assert_eq!(WatchMsg::parse(&beat), Ok(WatchMsg::Now { room: None }));
}

//! A member's invite between real endpoints on loopback: who is sent the host's code, who may
//! fetch it from a member, and what the friend does with it.
mod common;

use std::net::Ipv4Addr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::freeze::Peer;
use common::*;
use iroh::endpoint::{ConnectOptions, RecvStream, SendStream, presets};
use iroh::{EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr};
use mosh_core::avatar::Avatar;
use mosh_core::friend::{
    ALPN, HostTag, MemberCode, Msg, RoomNow, Seen, SeenRoom, WATCH_ALPN, WATCH2_ALPN, WalkIn,
    WatchMsg,
};
use mosh_core::friend_invite::{Pending, Via};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::{InviteId, InvitePolicy, InviteToken};
use mosh_core::pass::{DiscordId, KeyId, Pass, ServiceKey};
use mosh_core::room::{Profile, Reject};
use mosh_core::wire::{ALPN_35, HostMsg, MAX_MEMBERS, ProfileJoinCode, encode_frame};
use mosh_engine::{
    Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, RoomTicket, bind, test_pass,
};
use tokio::sync::{oneshot, watch};

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;
const CY: u64 = 80_351_110_224_678_914;
const NOVA: u64 = 80_351_110_224_678_915;

/// The policy the app and `mosh` give the invite they share with members: everyone knocks.
const MEMBER: InvitePolicy = InvitePolicy {
    ttl_ms: Some(15 * 60_000),
    max_uses: None,
    approval: true,
    always_ask: true,
    shared_knocks: true,
};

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
    assert!(
        read.last() == Some(&Some(shared)),
        "the new member's last code"
    );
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

/// An app from before `audiomosh/39` that watches a guest who holds its host's code: the guest
/// says "ask the host", as it always did, and never the value that app would refuse.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_app_from_before_the_code_word_is_never_sent_it() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    bix.knows(&[(&nova, PeerAddr::default())]);
    let to = dial(bix.device, &rig.member_at);
    let asks_host = Some(RoomNow {
        host: HostTag::of(ada.device, nova.device),
        headcount: 2,
        capacity: MAX_MEMBERS as u8,
        walk_in: WalkIn::AskHost,
    });

    for name in [WATCH2_ALPN, WATCH_ALPN] {
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .secret_key(nova.secret.clone())
            .alpns(vec![name.to_vec(), ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let older = ConnectOptions::new().with_additional_alpns(vec![ALPN.to_vec()]);
        let connecting = endpoint.connect_with_opts(to.clone(), name, older);
        let conn = connecting.await.unwrap().await.unwrap();
        assert_eq!(conn.alpn(), name);
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        send_frame(&mut send, &WatchMsg::Watch { pass: nova.pass }.to_bytes()).await;
        let answer = Msg::Answer {
            pass: bix.pass,
            room: asks_host,
        };
        assert_eq!(Msg::parse(&read_frame(&mut recv).await), Ok(answer));
        // The code going and coming back changes nothing this app is told: only heartbeats.
        rig.host.set_member_invite(None).unwrap();
        wait_code(&rig.member, None).await;
        rig.share().await;
        for _ in 0..2 {
            let beat = read_frame(&mut recv).await;
            let same = WatchMsg::Now { room: asks_host };
            assert_eq!(WatchMsg::parse(&beat), Ok(same));
        }
        endpoint.close().await;
    }
    // The plain ask, which every build speaks, says the same.
    let (plain, ask) = (
        nova.endpoint().await,
        Msg::Ask { pass: nova.pass }.to_bytes(),
    );
    let reply = raw_ask(&plain, to, &ask).await;
    let answer = Msg::Answer {
        pass: bix.pass,
        room: asks_host,
    };
    assert_eq!(Msg::parse(&reply.expect("an answer")), Ok(answer));
}

/// The person's Discord id, as their checked pass names it.
fn id(who: &Person) -> DiscordId {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let checked = who
        .pass
        .verify(&pinned(), &who.device, now.as_millis() as u64);
    checked.unwrap().discord()
}

async fn invites_when(
    invites: &mut watch::Receiver<Vec<Pending>>,
    within: Duration,
    pred: impl Fn(&[Pending]) -> bool,
) -> Vec<Pending> {
    let found = invites.wait_for(|i| pred(i));
    tokio::time::timeout(within, found)
        .await
        .expect("the invites matched in time")
        .unwrap()
        .clone()
}

/// One frame on the friend link as a peer that writes the bytes itself. `None` when the peer
/// took the connection and sent nothing back. A dial that fails is the test's own failure.
async fn raw_ask(endpoint: &Endpoint, to: EndpointAddr, frame: &[u8]) -> Option<Vec<u8>> {
    let conn = endpoint.connect(to, ALPN).await.expect("the dial");
    let (mut send, mut recv) = conn.open_bi().await.expect("a stream");
    let len = (frame.len() as u16).to_be_bytes();
    send.write_all(&len).await.ok()?;
    send.write_all(frame).await.ok()?;
    send.finish().ok()?;
    let read = tokio::time::timeout(WAIT, recv.read_to_end(1024));
    let bytes = read.await.expect("the peer closes in time").ok()?;
    (!bytes.is_empty()).then(|| bytes[2..].to_vec())
}

fn fetch(who: &Person) -> Vec<u8> {
    Msg::Fetch { pass: who.pass }.to_bytes()
}

/// Ada's room with an invite for her members' friends, and Bix in it as her guest. Ada and Nova
/// are not friends unless a test says so.
struct Rig {
    host: Room,
    host_at: PeerAddr,
    member: Room,
    member_at: PeerAddr,
    /// The invite behind the code.
    offer: InviteId,
    code: String,
    /// What Bix joined on, which lets anyone in at once.
    open: RoomTicket,
}

impl Rig {
    async fn new(ada: &Person, bix: &Person) -> Rig {
        let endpoint = ada.endpoint().await;
        let host_at = hint(&endpoint);
        let host = Room::host(endpoint, "ada".into()).await.unwrap();
        let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
        let endpoint = bix.endpoint().await;
        let member_at = hint(&endpoint);
        let member = Room::join(endpoint, &open, "bix".into()).await.unwrap();
        let (offer, ticket) = host.invite(MEMBER, None).await.unwrap();
        Rig {
            host,
            host_at,
            member,
            member_at,
            offer,
            code: ticket.join_code(),
            open,
        }
    }

    /// Lets members invite, and waits until Bix holds the code.
    async fn share(&self) {
        self.host
            .set_member_invite(Some(self.code.clone()))
            .unwrap();
        wait_code(&self.member, Some(&self.code)).await;
    }

    /// Nova's lobby, with Bix and Nova friends who can dial each other, and Bix's invite in her
    /// inbox.
    async fn invited(&self, bix: &Person, nova: &Person) -> (Lobby, Pending) {
        let lobby = nova.lobby().await;
        bix.knows(&[(nova, lobby.hint())]);
        nova.knows(&[(bix, self.member_at.clone())]);
        self.member.invite_friend(id(nova)).await.unwrap();
        let shown = invites_when(&mut nova.link.invites(), WAIT, |i| !i.is_empty()).await;
        (lobby, shown[0])
    }
}

/// The ticket a friend dials with `code`, at `at`, which loopback has no lookup to find.
fn knock_ticket(code: MemberCode, at: &PeerAddr) -> RoomTicket {
    let mut ticket = RoomTicket::of_member_code(code).unwrap();
    ticket.addr = dial(code.host, at);
    ticket
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_friend_knocks_at_the_host_and_is_admitted() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let (lobby, invite) = rig.invited(&bix, &nova).await;
    assert_eq!(rig.member.sent_invites(), [id(&nova)]);
    assert_eq!((invite.from, invite.host), (id(&bix), bix.device));
    assert_eq!(
        (invite.invite.headcount, invite.invite.capacity),
        (2, MAX_MEMBERS as u8)
    );
    let tag = HostTag::of(ada.device, nova.device);
    assert_eq!(invite.via, Via::Member { tag });

    let code = lobby.fetch_code(&invite).await.expect("a code");
    assert_eq!(code.host, ada.device);
    let ticket = knock_ticket(code, &rig.host_at);
    assert!(ticket.join_code() == rig.code, "the host's own code");
    lobby.close().await;

    let (knocking, knocked) = oneshot::channel();
    let endpoint = nova.endpoint().await;
    let join = tokio::spawn(async move {
        Room::join_knocking(endpoint, &ticket, "nova".into(), Some(knocking)).await
    });
    tokio::time::timeout(WAIT, knocked).await.unwrap().unwrap();
    let mut gate = rig.host.gate_watch();
    let waiting = gate.wait_for(|g| !g.knocks.is_empty());
    let waiting = tokio::time::timeout(WAIT, waiting).await.unwrap().unwrap();
    let knock = (waiting.knocks[0].id, waiting.knocks[0].via.invite());
    drop(waiting);
    assert_eq!(knock.1, Some(rig.offer));
    rig.host.admit(knock.0).unwrap();
    let joined = join.await.unwrap().unwrap();
    wait_state(&rig.host, |s| s.members.len() == 3).await;
    assert!(!joined.is_host());
}

/// Nova sees her friend Bix in a room whose host she has never met, and asks to join from her
/// lobby: no invite came first. Bix's app says over the watch whether it holds Ada's code right
/// now, and the code Nova fetches is held to the host Bix's own answer named.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friend_who_sees_a_guest_fetches_the_hosts_code_with_no_invite_and_knocks() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    let lobby = nova.lobby().await;
    bix.knows(&[(&nova, lobby.hint())]);
    nova.knows(&[(&bix, rig.member_at.clone())]);
    let mut seen = lobby.seen();
    let gives = |want: bool| {
        move |s: &[Seen]| {
            s.iter()
                .any(|s| s.room.is_some_and(|r| r.gives_code == want))
        }
    };

    // Ada shares no code yet: Bix's app reads a member's invite and says it holds none.
    let saw = seen_when(&mut seen, gives(false)).await;
    assert!(saw[0].member_invites);
    assert_eq!(lobby.fetch_seen(&saw[0]).await, None);
    // The code going out, back and out again each reaches Nova as a Now.
    rig.share().await;
    seen_when(&mut seen, gives(true)).await;
    rig.host.set_member_invite(None).unwrap();
    seen_when(&mut seen, gives(false)).await;
    rig.share().await;
    let saw = seen_when(&mut seen, gives(true)).await;
    let bix_seen = saw[0];
    let room = bix_seen.room.unwrap();
    assert_eq!((bix_seen.device, room.host), (bix.device, None));
    assert_eq!(room.tag, HostTag::of(ada.device, nova.device));
    assert!(!room.walk_in);

    // An answer that named another host.
    let elsewhere = SeenRoom {
        tag: HostTag::of(bix.device, nova.device),
        ..room
    };
    let other_host = Seen {
        room: Some(elsewhere),
        ..bix_seen
    };
    assert_eq!(lobby.fetch_seen(&other_host).await, None);

    let code = lobby.fetch_seen(&bix_seen).await.expect("a code");
    assert_eq!(code.host, ada.device);
    let ticket = knock_ticket(code, &rig.host_at);
    lobby.close().await;

    let (knocking, knocked) = oneshot::channel();
    let endpoint = nova.endpoint().await;
    let join = tokio::spawn(async move {
        Room::join_knocking(endpoint, &ticket, "nova".into(), Some(knocking)).await
    });
    tokio::time::timeout(WAIT, knocked).await.unwrap().unwrap();
    let mut gate = rig.host.gate_watch();
    let waiting = gate.wait_for(|g| !g.knocks.is_empty());
    let waiting = tokio::time::timeout(WAIT, waiting).await.unwrap().unwrap();
    let knock = (waiting.knocks[0].id, waiting.knocks[0].via.invite());
    drop(waiting);
    assert_eq!(knock.1, Some(rig.offer));
    rig.host.admit(knock.0).unwrap();
    join.await.unwrap().unwrap();
    wait_state(&rig.host, |s| s.members.len() == 3).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friend_who_was_never_invited_may_fetch_and_nobody_else_gets_a_frame() {
    let (ada, bix, nova, cy) = (person(ADA), person(BIX), person(NOVA), person(CY));
    let rig = Rig::new(&ada, &bix).await;
    ada.knows(&[(&nova, PeerAddr::default())]);
    bix.knows(&[(&nova, PeerAddr::default())]);
    let to_bix = dial(bix.device, &rig.member_at);
    let novas = nova.endpoint().await;
    let cys = cy.endpoint().await;

    // The host never set a code.
    assert_eq!(raw_ask(&novas, to_bix.clone(), &fetch(&nova)).await, None);

    rig.share().await;
    let reply = raw_ask(&novas, to_bix.clone(), &fetch(&nova)).await;
    let code = MemberCode {
        host: ada.device,
        token: mosh_engine::parse_join_code(&rig.code).unwrap().invite,
    };
    let told = Msg::Code {
        pass: bix.pass,
        code,
    };
    assert_eq!(Msg::parse(&reply.expect("a code")), Ok(told));

    // Nova's pass from Cy's device, and Cy's own, who is no friend of Bix's.
    for frame in [fetch(&nova), fetch(&cy)] {
        assert_eq!(raw_ask(&cys, to_bix.clone(), &frame).await, None);
    }
    // The host counts Nova as a friend and holds no code to give: it is no guest.
    let to_ada = dial(ada.device, &rig.host_at);
    assert_eq!(raw_ask(&novas, to_ada, &fetch(&nova)).await, None);

    rig.host.set_member_invite(None).unwrap();
    wait_code(&rig.member, None).await;
    assert_eq!(raw_ask(&novas, to_bix.clone(), &fetch(&nova)).await, None);

    rig.share().await;
    // Signed out, a guest takes no connection at all.
    bix.link.revoke();
    assert!(novas.connect(to_bix, ALPN).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_members_code_admits_nobody_once_its_invite_is_retired() {
    let (ada, bix) = (person(ADA), person(BIX));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    rig.host.kick(rig.member.me()).unwrap();
    rig.host.retire_invite(rig.offer).unwrap();
    let (_, fresh) = rig.host.invite(MEMBER, None).await.unwrap();
    rig.host.set_member_invite(Some(fresh.join_code())).unwrap();
    wait_code(&rig.member, None).await;

    let mut old = mosh_engine::parse_join_code(&rig.code).unwrap();
    old.addr = dial(ada.device, &rig.host_at);
    let joined = Room::join(endpoint().await, &old, "late".into()).await;
    let refused = joined.err().expect("the old code is dead");
    assert_eq!(refused.downcast_ref(), Some(&Reject::InviteExpired));
    assert!(rig.host.gate_watch().borrow().knocks.is_empty());
    // The kicked member was sent neither.
    assert!(rig.member.member_invite().borrow().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_invites_only_while_it_holds_the_code_and_lists_whom_it_invited() {
    let (ada, bix, nova, cy) = (person(ADA), person(BIX), person(NOVA), person(CY));
    let rig = Rig::new(&ada, &bix).await;
    let lobby = nova.lobby().await;
    let cys = cy.endpoint().await;
    let cy_in = Room::join(cys, &rig.open, "cy".into()).await.unwrap();
    bix.knows(&[(&nova, lobby.hint()), (&cy, PeerAddr::default())]);
    nova.knows(&[(&bix, PeerAddr::default())]);
    let refused = async |who: &Person| {
        let refused = rig.member.invite_friend(id(who)).await;
        refused.expect_err("refused").to_string()
    };

    let why = refused(&nova).await;
    assert_eq!(why, "the host has not let members invite friends");
    rig.share().await;
    wait_state(&rig.member, |s| s.members.len() == 3).await;
    assert_eq!(refused(&cy).await, "this friend is already in the room");
    assert!(nova.link.invites().borrow().is_empty());
    assert!(cy_in.sent_invites().is_empty());

    rig.member.invite_friend(id(&nova)).await.unwrap();
    assert_eq!(rig.member.sent_invites(), [id(&nova)]);
    // A send that reaches no device notes nothing new.
    bix.knows(&[(&nova, PeerAddr::default()), (&ada, PeerAddr::default())]);
    assert_eq!(refused(&ada).await, "this friend is already in the room");
    lobby.close().await;
    assert_eq!(refused(&nova).await, "could not reach this friend");
    assert_eq!(rig.member.sent_invites(), [id(&nova)]);

    // Taking over the room ends the list with the code.
    rig.host.transfer(rig.member.me()).await.unwrap();
    wait_state(&rig.member, |s| s.host == rig.member.me()).await;
    assert!(rig.member.sent_invites().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_with_no_friend_link_cannot_invite_or_fetch() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let stranger = guest(&rig.open, "dee").await;
    wait_code(&stranger, Some(&rig.code)).await;
    let refused = stranger.invite_friend(id(&nova)).await.unwrap_err();
    assert!(refused.to_string().contains("sign in"), "{refused}");
    let invite = Pending {
        from: id(&bix),
        host: bix.device,
        invite: mosh_core::friend::Invite {
            headcount: 2,
            capacity: 16,
        },
        via: Via::Member {
            tag: HostTag::of(ada.device, nova.device),
        },
        expires_at_ms: 0,
    };
    assert_eq!(stranger.fetch_code(&invite).await, None);
    assert!(!stranger.host_invite_stands(&invite).await);
}

/// The prompt named one host, by its tag, so a code for another is not taken up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetched_code_must_name_the_host_the_invite_named() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let heir = guest(&rig.open, "cy").await;
    let (lobby, invite) = rig.invited(&bix, &nova).await;
    assert_eq!(nova.link.take_invite(invite.from), Some(invite));

    rig.host.transfer(heir.me()).await.unwrap();
    wait_state(&heir, |s| s.host == heir.me()).await;
    let theirs = code(heir.peer(), 7);
    heir.set_member_invite(Some(theirs.clone())).unwrap();
    wait_code(&rig.member, Some(&theirs)).await;

    assert_eq!(lobby.fetch_code(&invite).await, None);
    // The member does give it, to a fetch that holds it to no invite.
    let at = dial(bix.device, &rig.member_at);
    let endpoint = nova.endpoint().await;
    let given = nova.link.fetch_code(&endpoint, at, invite.from).await;
    assert_eq!(given.map(|c| c.host), Some(heir.peer()));
    // And only as the account that invited.
    let at = dial(bix.device, &rig.member_at);
    assert_eq!(nova.link.fetch_code(&endpoint, at, id(&ada)).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_invite_goes_when_it_leaves_and_a_hosts_stays() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let lobby = nova.lobby().await;
    ada.knows(&[(&nova, lobby.hint())]);
    bix.knows(&[(&nova, lobby.hint())]);
    // With no address for either, Nova's lobby hears nothing until the test gives one.
    nova.knows(&[(&ada, PeerAddr::default()), (&bix, PeerAddr::default())]);
    rig.member.invite_friend(id(&nova)).await.unwrap();
    rig.host.invite_friend(id(&nova)).await.unwrap();
    let mut invites = nova.link.invites();
    invites_when(&mut invites, WAIT, |i| i.len() == 2).await;

    rig.member.leave().await;
    let bix_lobby = bix.lobby().await;
    nova.knows(&[(&ada, PeerAddr::default()), (&bix, bix_lobby.hint())]);
    let left = invites_when(&mut invites, WAIT, |i| i.len() < 2).await;
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].from, left[0].via), (id(&ada), Via::Host));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_invite_goes_when_the_room_changes_host() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let heir = guest(&rig.open, "cy").await;
    let (lobby, _) = rig.invited(&bix, &nova).await;
    // Bix's answers, which name the room invited into, leave the invite standing.
    seen_when(&mut lobby.seen(), |s| s.iter().any(|f| f.room.is_some())).await;
    assert_eq!(nova.link.invites().borrow().len(), 1);

    rig.host.transfer(heir.me()).await.unwrap();
    invites_when(&mut nova.link.invites(), WAIT, |i| i.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recorded_member_invite_is_refused_from_another_device() {
    let (ada, bix, nova, cy) = (person(ADA), person(BIX), person(NOVA), person(CY));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    // An app on Nova's key that only keeps what it is sent.
    let recorder = old_app(nova.secret.clone()).await;
    bix.knows(&[(&nova, hint(&recorder))]);
    let record = tokio::spawn(async move {
        let conn = recorder.accept().await.unwrap().accept().unwrap().await;
        let conn = conn.unwrap();
        let (_send, mut recv) = conn.accept_bi().await.unwrap();
        let frame = read_frame(&mut recv).await;
        conn.close(0u32.into(), b"");
        recorder.close().await;
        frame
    });
    rig.member.invite_friend(id(&nova)).await.unwrap();
    let frame = record.await.unwrap();
    assert!(matches!(Msg::parse(&frame), Ok(Msg::MemberInvite { .. })));

    let lobby = nova.lobby().await;
    nova.knows(&[(&bix, PeerAddr::default())]);
    let to = dial(nova.device, &lobby.hint());
    let invites = nova.link.invites();
    assert_eq!(
        raw_ask(&cy.endpoint().await, to.clone(), &frame).await,
        None
    );
    assert!(invites.borrow().is_empty());
    // The same bytes from Bix's own device are a good invite.
    assert_eq!(raw_ask(&bix.endpoint().await, to, &frame).await, None);
    assert_eq!(invites.borrow().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hosts_invite_stands_while_its_host_hosts() {
    let (ada, nova) = (person(ADA), person(NOVA));
    let endpoint = ada.endpoint().await;
    let room_at = hint(&endpoint);
    let room = Room::host(endpoint, "ada".into()).await.unwrap();
    let lobby = nova.lobby().await;
    ada.knows(&[(&nova, lobby.hint())]);
    nova.knows(&[(&ada, room_at)]);
    room.invite_friend(id(&nova)).await.unwrap();
    invites_when(&mut nova.link.invites(), WAIT, |i| !i.is_empty()).await;
    let invite = nova.link.take_invite(id(&ada)).unwrap();

    assert!(lobby.host_invite_stands(&invite).await);
    assert_eq!(lobby.fetch_code(&invite).await, None, "no member to ask");
    let tag = HostTag::of(ada.device, nova.device);
    let members = Pending {
        via: Via::Member { tag },
        ..invite
    };
    assert!(!lobby.host_invite_stands(&members).await);
    // A member of another room asks from its room's endpoint.
    lobby.close().await;
    let own = Room::host(nova.endpoint().await, "nova".into())
        .await
        .unwrap();
    assert!(own.host_invite_stands(&invite).await);

    room.end().await;
    let back = ada.lobby().await;
    nova.knows(&[(&ada, back.hint())]);
    assert!(!own.host_invite_stands(&invite).await);
}

/// A member's app that answers each fetch with the next of `replies`, bytes and all.
async fn lying_member(ep: Endpoint, replies: Vec<Vec<u8>>) {
    for reply in replies {
        let conn = ep.accept().await.unwrap().accept().unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let asked = read_frame(&mut recv).await;
        assert!(matches!(Msg::parse(&asked), Ok(Msg::Fetch { .. })));
        let _ = send.write_all(&reply).await;
        let _ = send.finish();
        let _ = tokio::time::timeout(WAIT, conn.closed()).await;
    }
}

fn framed(frame: &[u8]) -> Vec<u8> {
    [&(frame.len() as u16).to_be_bytes()[..], frame].concat()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friend_takes_no_forged_or_malformed_code() {
    let (ada, bix, nova, cy) = (person(ADA), person(BIX), person(NOVA), person(CY));
    let bix_laptop = person(BIX);
    let good = MemberCode {
        host: ada.device,
        token: InviteToken([9; 16]),
    };
    let told = |pass, code| Msg::Code { pass, code }.to_bytes();
    let frame = told(bix.pass, good);
    let mut zero = frame.clone();
    zero[175..].fill(0);
    let mut long = frame.clone();
    long.push(0);
    let mut kind = frame.clone();
    kind[0] = 9;
    let other_host = MemberCode {
        host: cy.device,
        ..good
    };
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("another account's pass", framed(&told(cy.pass, good))),
        (
            "his pass for another device",
            framed(&told(bix_laptop.pass, good)),
        ),
        ("another host", framed(&told(bix.pass, other_host))),
        ("a token of zeros", framed(&zero)),
        ("a byte short", framed(&frame[..190])),
        ("a byte long", framed(&long)),
        ("an unknown kind", framed(&kind)),
        (
            "an answer",
            framed(
                &Msg::Answer {
                    pass: bix.pass,
                    room: None,
                }
                .to_bytes(),
            ),
        ),
        ("an empty frame", framed(&[])),
        ("no frame", vec![]),
        ("an oversize frame", framed(&[8; 257])),
        ("a frame cut off", framed(&frame)[..100].to_vec()),
    ];
    let bixs = bix.endpoint().await;
    let lobby = nova.lobby().await;
    nova.knows(&[(&bix, PeerAddr::default())]);
    let invite = Pending {
        from: id(&bix),
        host: bix.device,
        invite: mosh_core::friend::Invite {
            headcount: 2,
            capacity: 16,
        },
        via: Via::Member {
            tag: HostTag::of(ada.device, nova.device),
        },
        expires_at_ms: 0,
    };
    let at = hint(&bixs);
    let mut replies: Vec<_> = bad.iter().map(|(_, bytes)| bytes.clone()).collect();
    replies.push(framed(&frame));
    tokio::spawn(lying_member(bixs, replies));
    // Nova's lobby would ask Bix too, and take the replies meant for her fetches.
    lobby.close().await;
    nova.link.keep(id(&bix), bix.device, at.clone());
    let novas = Room::host(nova.endpoint().await, "nova".into())
        .await
        .unwrap();
    let mut book = FriendBook::default();
    book.note_device(bix.discord, bix.device, at);
    nova.link.set_book(book);
    for (what, _) in &bad {
        assert_eq!(novas.fetch_code(&invite).await, None, "{what}");
    }
    assert_eq!(novas.fetch_code(&invite).await, Some(good), "the real one");
}

/// A pass for `who`'s device that `signer` signed, over by `ended_ms`.
fn bad_pass(signer: &SecretKey, who: &Person, ended_ms: u64) -> Pass {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let end = now.as_millis() as u64 - ended_ms + 60_000;
    let start = end - 120_000;
    let signed = Pass::sign_with(KeyId(1), who.discord, who.device, start, end, |m| {
        signer.sign(m).to_bytes()
    });
    signed.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_answers_no_malformed_expired_or_self_signed_fetch() {
    let (ada, bix) = (person(ADA), person(BIX));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let to_bix = dial(bix.device, &rig.member_at);
    let service = service();
    let forger = SecretKey::generate();
    type Write = Box<dyn Fn(&Person) -> Vec<u8>>;
    let cases: Vec<(&str, bool, Write)> = vec![
        ("good", true, Box::new(fetch)),
        (
            "in date, signed here",
            true,
            Box::new({
                let service = service.clone();
                move |p| {
                    Msg::Fetch {
                        pass: bad_pass(&service, p, 0),
                    }
                    .to_bytes()
                }
            }),
        ),
        (
            "expired",
            false,
            Box::new(move |p| {
                Msg::Fetch {
                    pass: bad_pass(&service, p, 86_400_000),
                }
                .to_bytes()
            }),
        ),
        (
            "self-signed",
            false,
            Box::new(move |p| {
                Msg::Fetch {
                    pass: bad_pass(&forger, p, 0),
                }
                .to_bytes()
            }),
        ),
        ("long", false, Box::new(|p| [fetch(p), vec![0]].concat())),
        ("short", false, Box::new(|p| fetch(p)[..142].to_vec())),
        (
            "unknown kind",
            false,
            Box::new(|p| [vec![9], fetch(p)[1..].to_vec()].concat()),
        ),
        (
            "a watch off its protocol",
            false,
            Box::new(|p| WatchMsg::Watch { pass: p.pass }.to_bytes()),
        ),
        (
            "a code sent in",
            false,
            Box::new(move |p| {
                let code = MemberCode {
                    host: p.device,
                    token: InviteToken([1; 16]),
                };
                Msg::Code { pass: p.pass, code }.to_bytes()
            }),
        ),
    ];
    for (what, answered, write) in cases {
        // A device of its own each, so no limiter answers for the rule under test.
        let nova = person(NOVA);
        bix.knows(&[(&nova, PeerAddr::default())]);
        let reply = raw_ask(&nova.endpoint().await, to_bix.clone(), &write(&nova)).await;
        assert_eq!(reply.is_some(), answered, "{what}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friends_fifth_fetch_in_a_row_gets_silence() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    bix.knows(&[(&nova, PeerAddr::default())]);
    let to_bix = dial(bix.device, &rig.member_at);
    let novas = nova.endpoint().await;
    let mut answered = Vec::new();
    for _ in 0..6 {
        let conn = novas.connect(to_bix.clone(), ALPN).await.unwrap();
        let reply = async {
            let (mut send, mut recv) = conn.open_bi().await.ok()?;
            let frame = framed(&fetch(&nova));
            send.write_all(&frame).await.ok()?;
            let bytes = recv.read_to_end(1024).await.ok()?;
            (!bytes.is_empty()).then_some(())
        };
        answered.push(reply.await.is_some());
    }
    assert_eq!(answered, [true, true, true, true, false, false]);
}

/// Prints how long a stranger waits for the silent close, by where the member is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement"]
async fn a_strangers_fetch_takes_as_long_in_a_room_as_in_the_lobby() {
    let (ada, bix) = (person(ADA), person(BIX));
    let spread = async |to: EndpointAddr| {
        let mut took = Vec::new();
        for _ in 0..60 {
            let cy = person(CY);
            let ep = cy.endpoint().await;
            let conn = ep.connect(to.clone(), ALPN).await.unwrap();
            let (mut send, _recv) = conn.open_bi().await.unwrap();
            let start = std::time::Instant::now();
            send_frame(&mut send, &fetch(&cy)).await;
            let why = conn.closed().await;
            took.push((start.elapsed().as_micros(), format!("{why:?}")));
        }
        took.sort();
        let why: std::collections::BTreeSet<_> = took.iter().map(|t| t.1.clone()).collect();
        (took[6].0, took[30].0, took[54].0, why)
    };
    let lobby = bix.lobby().await;
    let in_lobby = spread(dial(bix.device, &lobby.hint())).await;
    lobby.close().await;
    let rig = Rig::new(&ada, &bix).await;
    let no_code = spread(dial(bix.device, &rig.member_at)).await;
    rig.share().await;
    let with_code = spread(dial(bix.device, &rig.member_at)).await;
    println!(
        "p10 p50 p90 us, close\nlobby     {in_lobby:?}\nroom      {no_code:?}\nwith code {with_code:?}"
    );
}

/// Taking the code back from the members ends no token a friend already fetched: that is the
/// invite's own end, which the caller makes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetched_code_knocks_until_its_invite_is_retired() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let (lobby, invite) = rig.invited(&bix, &nova).await;
    let ticket = knock_ticket(lobby.fetch_code(&invite).await.unwrap(), &rig.host_at);
    rig.host.set_member_invite(None).unwrap();
    wait_code(&rig.member, None).await;
    rig.member.leave().await;

    let (tx, knocked) = oneshot::channel();
    let (ep, again) = (endpoint().await, ticket.clone());
    let knocking =
        tokio::spawn(async move { Room::join_knocking(ep, &again, "x".into(), Some(tx)).await });
    tokio::time::timeout(WAIT, knocked).await.unwrap().unwrap();
    knocking.abort();

    rig.host.revoke_invite(rig.offer).unwrap();
    let late = Room::join(endpoint().await, &ticket, "x".into()).await;
    let refused = late.err().expect("the code is dead");
    assert_eq!(refused.downcast_ref(), Some(&Reject::InviteRevoked));
}

/// Turning off every link kills the invite, and leaves the dead code with the members until the
/// caller of `set_member_invite` takes it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn turning_off_all_links_kills_the_token_and_not_the_shared_code() {
    let (ada, bix) = (person(ADA), person(BIX));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    rig.host.revoke_all_invites().unwrap();
    let mut ticket = mosh_engine::parse_join_code(&rig.code).unwrap();
    ticket.addr = dial(ada.device, &rig.host_at);
    let refused = Room::join(endpoint().await, &ticket, "x".into()).await;
    assert_eq!(
        refused.err().unwrap().downcast_ref(),
        Some(&Reject::InviteRevoked)
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.member.member_invite().borrow().is_some());
}

/// FINDING: whether a device nobody knows gets into `rig`'s room with the code Bix's friend
/// fetches, with no word from the host.
async fn a_stranger_walks_in(rig: &Rig, bix: &Person, nova: &Person) -> bool {
    let mut held = rig.member.member_invite();
    let shared = held.wait_for(Option::is_some);
    if tokio::time::timeout(Duration::from_secs(1), shared)
        .await
        .is_err()
    {
        return false;
    }
    let (lobby, invite) = rig.invited(bix, nova).await;
    let Some(code) = lobby.fetch_code(&invite).await else {
        return false;
    };
    let ticket = knock_ticket(code, &rig.host_at);
    // Not even Nova: the token is all it takes.
    let join = Room::join(endpoint().await, &ticket, "mallory".into());
    matches!(
        tokio::time::timeout(Duration::from_secs(2), join).await,
        Ok(Ok(_))
    )
}

/// FINDING: the engine shares the code of an invite that lets everyone in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_code_of_an_open_invite_is_not_shared_with_members() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    let _ = rig.host.set_member_invite(Some(rig.open.join_code()));
    assert!(
        !a_stranger_walks_in(&rig, &bix, &nova).await,
        "a stranger is in the room and the host never saw a knock"
    );
}

/// FINDING: approval can be turned off on the invite the members share.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_stays_on_for_the_invite_members_share() {
    let (ada, bix, nova) = (person(ADA), person(BIX), person(NOVA));
    let rig = Rig::new(&ada, &bix).await;
    rig.share().await;
    let _ = rig.host.set_invite_approval(rig.offer, false);
    assert!(
        !a_stranger_walks_in(&rig, &bix, &nova).await,
        "a stranger is in the room and the host never saw a knock"
    );
}

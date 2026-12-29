//! The watch between real endpoints on loopback: a friend's change reaches the lobby by itself,
//! and nobody hears one who would get no answer to an ask.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::{ConnectOptions, Connection, QuicTransportConfig, RecvStream, presets};
use iroh::{EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr};
use mosh_core::friend::{
    ALPN, ASK_BURST, HostTag, Invite, Msg, RoomNow, Seen, WATCH_ALPN, WalkIn, WatchMsg,
};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::pass::{KeyId, Pass, ServiceKey};
use mosh_core::wire::{ALPNS, MAX_MEMBERS};
use mosh_engine::{Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, bind, test_pass};
use tokio::net::UdpSocket;
use tokio::sync::watch;

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;
const CY: u64 = 80_351_110_224_678_914;

fn service() -> SecretKey {
    SecretKey::from_bytes(&[7; 32])
}

/// Someone signed in, on one device.
struct Person {
    discord: u64,
    secret: SecretKey,
    device: PeerId,
    pass: Pass,
    link: FriendLink,
}

fn person(discord: u64) -> Person {
    let pinned = vec![ServiceKey {
        id: KeyId(1),
        public: *service().public().as_bytes(),
    }];
    let secret = SecretKey::generate();
    let device = PeerId(*secret.public().as_bytes());
    let pass = test_pass(&service(), KeyId(1), discord, device).unwrap();
    let link = FriendLink::new(pinned, pass, device).unwrap();
    Person {
        discord,
        secret,
        device,
        pass,
        link,
    }
}

impl Person {
    fn knows(&self, friend: &Person, hint: PeerAddr) {
        let mut book = FriendBook::default();
        book.note_device(friend.discord, friend.device, hint);
        self.link.set_book(book);
    }

    async fn lobby(&self) -> Lobby {
        Lobby::open(self.link.clone(), self.secret.clone(), Relays::Disabled)
            .await
            .unwrap()
    }

    async fn endpoint(&self) -> Endpoint {
        bind(self.secret.clone(), Relays::Disabled).await.unwrap()
    }

    /// A room this person hosts, on an endpoint of its own.
    async fn hosts(&self) -> Room {
        Room::host(self.endpoint().await, "host".into())
            .await
            .unwrap()
    }
}

fn at(direct: impl IntoIterator<Item = SocketAddr>) -> PeerAddr {
    PeerAddr {
        relay: None,
        direct: direct.into_iter().collect(),
    }
}

fn hint(endpoint: &Endpoint) -> PeerAddr {
    at(endpoint.addr().ip_addrs().copied())
}

fn dial(device: PeerId, hint: &PeerAddr) -> EndpointAddr {
    let id = EndpointId::from_bytes(&device.0).unwrap();
    EndpointAddr::from_parts(id, hint.direct.iter().copied().map(TransportAddr::Ip))
}

/// Seconds until `seen` matches, from now.
async fn secs_until(seen: &mut watch::Receiver<Vec<Seen>>, pred: impl Fn(&[Seen]) -> bool) -> f64 {
    let from = Instant::now();
    let found = tokio::time::timeout(Duration::from_secs(20), seen.wait_for(|s| pred(s)));
    found
        .await
        .expect("the lobby showed the change in time")
        .unwrap();
    from.elapsed().as_secs_f64()
}

fn here(s: &[Seen]) -> bool {
    s.len() == 1 && s[0].room.is_none()
}

fn in_a_room(s: &[Seen]) -> bool {
    s.iter().any(|f| f.room.is_some())
}

/// Ada's lobby watching Bix's, once it shows Bix. Bix's lobby stays open beside any room Bix
/// hosts, on an endpoint of its own, and answers for that room too.
async fn ada_watches(ada: &Person, bix: &Person) -> (Lobby, Lobby, watch::Receiver<Vec<Seen>>) {
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(ada, PeerAddr::default());
    ada.knows(bix, bix_lobby.hint());
    let mut seen = ada_lobby.seen();
    secs_until(&mut seen, here).await;
    (ada_lobby, bix_lobby, seen)
}

/// Runs `secs` of the lobbies' clocks in a moment, in steps short enough that every timer and the
/// packets it sends keep their order. Needs a test's own single-threaded runtime.
async fn skip(secs: u64) {
    skip_by(1, secs, Duration::from_millis(5)).await;
}

/// `steps` steps of `secs` seconds, with `real` time after each for its packets.
async fn skip_by(secs: u64, steps: u64, real: Duration) {
    for _ in 0..steps {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(secs)).await;
        tokio::time::resume();
        tokio::time::sleep(real).await;
    }
}

/// How long each change takes to show, from the moment the friend's app makes it.
#[tokio::test]
async fn each_change_shows_within_two_seconds_and_a_friend_who_quits_goes_in_five() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (_ada_lobby, bix_lobby, mut seen) = ada_watches(&ada, &bix).await;

    let room = bix.hosts().await;
    let opened = secs_until(&mut seen, in_a_room).await;

    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    let _guest = guest(&ticket, "cy").await;
    let two = |s: &[Seen]| s.iter().any(|f| f.room.is_some_and(|r| r.headcount == 2));
    let headcount = secs_until(&mut seen, two).await;

    bix.link.set_walk_in_open(true);
    let open = |s: &[Seen]| s.iter().any(|f| f.room.is_some_and(|r| r.walk_in));
    let walk_in = secs_until(&mut seen, open).await;

    room.end().await;
    let closed = secs_until(&mut seen, here).await;

    bix_lobby.close().await;
    let quit = secs_until(&mut seen, |s| s.is_empty()).await;

    println!("room opened  -> shown   {opened:4.2} s");
    println!("guest joined -> shown   {headcount:4.2} s");
    println!("walk-in on   -> shown   {walk_in:4.2} s");
    println!("room closed  -> gone    {closed:4.2} s");
    println!("friend quit  -> dropped {quit:4.2} s");
    for shown in [opened, headcount, walk_in, closed] {
        assert!(shown < 2.0, "{shown}");
    }
    assert!((4.0..6.5).contains(&quit), "{quit}");
}

/// A socket at one address that carries one dialer's packets to wherever [`Forward::to`] last
/// said. It stands for the relay and address lookup, which find a device by its key alone once it
/// has a new address.
struct Forward {
    hint: PeerAddr,
    to: watch::Sender<SocketAddr>,
    _task: tokio::task::JoinSet<()>,
}

impl Forward {
    async fn new(first: &PeerAddr) -> Self {
        let near = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let hint = at([near.local_addr().unwrap()]);
        let (to, mut target) = watch::channel(first.direct[0]);
        let mut task = tokio::task::JoinSet::new();
        task.spawn(async move {
            let bind = || UdpSocket::bind((Ipv4Addr::LOCALHOST, 0));
            let mut far = bind().await.unwrap();
            let mut dialer = None;
            let (mut there, mut back) = ([0; 4096], [0; 4096]);
            loop {
                tokio::select! {
                    Ok((n, from)) = near.recv_from(&mut there) => {
                        dialer = Some(from);
                        let to = *target.borrow();
                        let _ = far.send_to(&there[..n], to).await;
                    }
                    Ok((n, _)) = far.recv_from(&mut back) => {
                        if let Some(dialer) = dialer {
                            let _ = near.send_to(&back[..n], dialer).await;
                        }
                    }
                    Ok(()) = target.changed() => far = bind().await.unwrap(),
                }
            }
        });
        Self {
            hint,
            to,
            _task: task,
        }
    }
}

/// What the app does on Host: the lobby closes, and a room binds the same key at a new address.
/// Then back. Ada holds one address for Bix throughout, and never sees them leave.
#[tokio::test]
async fn a_friend_who_moves_between_lobby_and_room_shows_the_room_within_three_seconds() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(&ada, PeerAddr::default());
    let old = bix_lobby.hint();
    let forward = Forward::new(&old).await;
    ada.knows(&bix, forward.hint.clone());
    let mut seen = ada_lobby.seen();
    secs_until(&mut seen, here).await;

    bix_lobby.close().await;
    let endpoint = bix.endpoint().await;
    let new = hint(&endpoint);
    assert_ne!(old, new);
    forward.to.send_replace(new.direct[0]);
    let room = Room::host(endpoint, "bix".into()).await.unwrap();
    let shown = secs_until(&mut seen, |s| s.is_empty() || in_a_room(s)).await;
    println!("lobby -> room shown {shown:4.2} s after the room is up");
    assert!(in_a_room(&seen.borrow()), "Bix never left the lobby");
    assert!(shown < 3.0, "{shown}");

    room.end().await;
    let back = bix.lobby().await;
    forward.to.send_replace(back.hint().direct[0]);
    let shown = secs_until(&mut seen, |s| s.is_empty() || here(s)).await;
    println!("room -> lobby shown {shown:4.2} s after the lobby is up");
    assert!(here(&seen.borrow()), "Bix never left the lobby");
    assert!(shown < 3.0, "{shown}");
}

/// A watch as a peer that writes the bytes itself.
struct RawWatch {
    conn: Connection,
    recv: RecvStream,
}

impl RawWatch {
    /// Dials with `/34` alone and sends `frame`.
    async fn open(endpoint: &Endpoint, to: EndpointAddr, frame: &[u8]) -> Self {
        let conn = endpoint.connect(to, WATCH_ALPN).await.expect("the dial");
        let recv = say(&conn, frame).await;
        Self { conn, recv }
    }

    /// The next frame, or `None` once the peer closed.
    async fn frame(&mut self) -> Option<Vec<u8>> {
        let read = async {
            let mut len = [0; 2];
            self.recv.read_exact(&mut len).await.ok()?;
            let mut frame = vec![0; usize::from(u16::from_be_bytes(len))];
            self.recv.read_exact(&mut frame).await.ok()?;
            Some(frame)
        };
        tokio::time::timeout(WAIT, read)
            .await
            .expect("a frame or a close in time")
    }

    /// Waits for the peer's close, which gives code 0 and no reason, and says how long it took.
    async fn closed(&self) -> Duration {
        let from = Instant::now();
        let why = tokio::time::timeout(WAIT, self.conn.closed()).await;
        match why.expect("the peer closed in time") {
            iroh::endpoint::ConnectionError::ApplicationClosed(why) => {
                assert_eq!((why.error_code, why.reason.len()), (0u32.into(), 0));
            }
            other => panic!("not the peer's own close: {other}"),
        }
        from.elapsed()
    }
}

/// Sends one frame on a new stream and leaves the stream open.
async fn say(conn: &Connection, frame: &[u8]) -> RecvStream {
    let (mut send, recv) = conn.open_bi().await.expect("a stream");
    let len = (frame.len() as u16).to_be_bytes();
    let _ = send.write_all(&[&len, frame].concat()).await;
    // Dropping it would end the stream, which a watcher may do.
    recv
}

fn watch_frame(who: &Person) -> Vec<u8> {
    WatchMsg::Watch { pass: who.pass }.to_bytes()
}

fn answer(who: &Person, room: Option<RoomNow>) -> Option<Vec<u8>> {
    Some(
        Msg::Answer {
            pass: who.pass,
            room,
        }
        .to_bytes(),
    )
}

#[tokio::test]
async fn a_watcher_gets_the_answer_and_then_heartbeats() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    let from = Instant::now();
    let idle = WatchMsg::Now { room: None }.to_bytes();
    assert_eq!(held.frame().await, Some(idle));
    let quiet = from.elapsed().as_secs_f64();
    assert!((2.5..4.5).contains(&quiet), "{quiet}");

    let _room = bix.hosts().await;
    let room = Some(RoomNow {
        host: HostTag::of(bix.device, ada.device),
        headcount: 1,
        capacity: MAX_MEMBERS as u8,
        walk_in: WalkIn::No,
    });
    assert_eq!(held.frame().await, Some(WatchMsg::Now { room }.to_bytes()));
}

#[tokio::test]
async fn a_stranger_a_replayed_pass_and_any_other_frame_get_silence() {
    let (ada, bix, cy) = (person(ADA), person(BIX), person(CY));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let (adas, cys) = (ada.endpoint().await, cy.endpoint().await);
    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    let now = WatchMsg::Now { room: None }.to_bytes();
    let frames = [
        (&cys, watch_frame(&cy)),
        (&cys, watch_frame(&ada)),
        (&adas, ask),
        (&adas, now),
    ];
    for (from, frame) in frames {
        let mut refused = RawWatch::open(from, to.clone(), &frame).await;
        assert_eq!(refused.frame().await, None);
        refused.closed().await;
    }
    let mut held = RawWatch::open(&adas, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None), "Ada's own is good");
}

#[tokio::test]
async fn unfriending_and_revoking_each_end_a_watch() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;

    let mut held = RawWatch::open(&endpoint, to.clone(), &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    bix.link.set_book(FriendBook::default());
    assert!(held.closed().await < Duration::from_secs(2));
    assert_eq!(held.frame().await, None);

    bix.knows(&ada, PeerAddr::default());
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    bix.link.revoke();
    assert!(held.closed().await < Duration::from_secs(2));
}

#[tokio::test]
async fn dropping_the_link_ends_the_watches_on_a_room() {
    let (ada, bix) = (person(ADA), person(BIX));
    let endpoint = bix.endpoint().await;
    let to = dial(bix.device, &hint(&endpoint));
    let _room = Room::host(endpoint, "bix".into()).await.unwrap();
    bix.knows(&ada, PeerAddr::default());
    let endpoint = ada.endpoint().await;
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert!(held.frame().await.is_some());
    drop(bix.link);
    assert!(held.closed().await < Duration::from_secs(2));
}

#[tokio::test]
async fn a_watcher_that_revokes_its_link_ends_the_watches_it_holds() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (_ada_lobby, _bix_lobby, mut seen) = ada_watches(&ada, &bix).await;
    ada.link.revoke();
    let ended = tokio::time::timeout(WAIT, seen.wait_for(|_| false)).await;
    assert!(ended.expect("the asking ended").is_err());
}

#[tokio::test]
async fn a_second_watch_from_one_device_ends_the_first() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;
    let mut first = RawWatch::open(&endpoint, to.clone(), &watch_frame(&ada)).await;
    assert!(first.frame().await.is_some());
    let mut second = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert!(second.frame().await.is_some());
    first.closed().await;
    assert!(second.frame().await.is_some(), "the second goes on");
}

#[tokio::test]
async fn a_second_frame_ends_a_watch() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let frame = watch_frame(&ada);
    let twice = [&frame[..], &143u16.to_be_bytes(), &frame].concat();
    let endpoint = ada.endpoint().await;
    let conn = endpoint.connect(to, WATCH_ALPN).await.unwrap();
    let (mut send, recv) = conn.open_bi().await.unwrap();
    let mut held = RawWatch { conn, recv };
    send.write_all(&143u16.to_be_bytes()).await.unwrap();
    send.write_all(&twice).await.unwrap();
    assert_eq!(held.frame().await, answer(&bix, None));
    held.closed().await;
}

#[tokio::test]
async fn an_account_past_its_four_watches_is_answered_as_an_ask_is() {
    let bix = person(BIX);
    let lobby = bix.lobby().await;
    let devices: Vec<Person> = (0..5).map(|_| person(ADA)).collect();
    bix.knows(&devices[0], PeerAddr::default());
    let mut held = Vec::new();
    for device in &devices {
        let to = dial(bix.device, &lobby.hint());
        let endpoint = device.endpoint().await;
        let mut watch = RawWatch::open(&endpoint, to, &watch_frame(device)).await;
        assert_eq!(watch.frame().await, answer(&bix, None));
        held.push((endpoint, watch));
    }
    let (_, mut fifth) = held.pop().unwrap();
    let ended = fifth.recv.read(&mut [0]).await;
    assert_eq!(ended.unwrap(), None, "the stream ends after the answer");
    for (_, watch) in &mut held {
        assert!(watch.frame().await.is_some(), "the first four go on");
    }
}

/// Bix answers each of Ada's watches and holds none, as an app past its caps does.
#[tokio::test]
async fn a_friend_whose_app_holds_no_watch_stays_by_the_round() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let answers = async {
        let conn = peer.accept().await.unwrap().await.unwrap();
        assert_eq!(conn.alpn(), WATCH_ALPN);
        let (mut send, _recv) = conn.accept_bi().await.unwrap();
        let frame = answer(&bix, None).unwrap();
        send.write_all(&144u16.to_be_bytes()).await.unwrap();
        send.write_all(&frame).await.unwrap();
        send.finish().unwrap();
        conn.closed().await;
    };
    let mut seen = lobby.seen();
    tokio::join!(answers, secs_until(&mut seen, here));
    // Past the grace a lost watch gets, and short of the next round.
    skip(10).await;
    assert!(here(&seen.borrow()));
}

/// Bix's app stops, without a packet to say so: 8 s of silence, then 5 s of grace.
#[tokio::test]
async fn a_friend_whose_machine_vanishes_is_gone_in_thirteen_seconds() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let mut seen = lobby.seen();
    let answers = async {
        let conn = peer.accept().await.unwrap().await.unwrap();
        let (mut send, recv) = conn.accept_bi().await.unwrap();
        let frame = answer(&bix, None).unwrap();
        send.write_all(&144u16.to_be_bytes()).await.unwrap();
        send.write_all(&frame).await.unwrap();
        (conn, send, recv)
    };
    // QUIC keeps the connection alive: only the watch is silent.
    let (_held, _) = tokio::join!(answers, secs_until(&mut seen, here));
    skip(6).await;
    assert!(here(&seen.borrow()));
    skip(8).await;
    secs_until(&mut seen, |s| s.is_empty()).await;
}

#[tokio::test]
async fn a_watch_ends_after_ten_minutes() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    skip_by(2, 285, Duration::from_millis(5)).await;
    assert!(held.conn.close_reason().is_none());
    skip(32).await;
    held.closed().await;
}

/// Ten minutes of both lobbies' clocks end the watch, and Ada proves its pass on a new one.
#[tokio::test]
async fn a_watch_that_runs_out_is_renewed_and_nobody_leaves_the_rail() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (_ada_lobby, _bix_lobby, mut seen) = ada_watches(&ada, &bix).await;
    let mut all = seen.clone();
    let stays = tokio::spawn(async move { all.wait_for(|s| s.is_empty()).await.is_err() });
    skip_by(2, 290, Duration::from_millis(5)).await;
    // Slowly past the end, since the new watch needs whole handshakes.
    skip_by(1, 25, Duration::from_millis(150)).await;
    let _room = bix.hosts().await;
    let shown = secs_until(&mut seen, in_a_room).await;
    assert!(shown < 2.0, "{shown}");
    assert!(!stays.is_finished(), "Bix left the rail");
}

#[tokio::test]
async fn an_invite_goes_with_the_room_it_is_for() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, _bix_lobby, mut seen) = ada_watches(&ada, &bix).await;
    let room = bix.hosts().await;
    secs_until(&mut seen, in_a_room).await;
    let invite = Invite {
        headcount: 1,
        capacity: MAX_MEMBERS as u8,
    };
    let from = bix.endpoint().await;
    let to = dial(ada.device, &ada_lobby.hint());
    assert!(bix.link.send_invite(&from, to, invite).await);
    let mut invites = ada.link.invites();
    assert_eq!(invites.borrow_and_update().len(), 1);
    room.end().await;
    let gone = tokio::time::timeout(WAIT, invites.wait_for(|i| i.is_empty())).await;
    gone.expect("the invite went with the room").unwrap();
}

/// A room endpoint as the builds before the watch bind it: `/33` and no `/34`.
async fn old_build(who: &Person) -> Endpoint {
    let alpns = ALPNS.iter().copied().chain([ALPN]);
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(who.secret.clone())
        .alpns(alpns.map(<[u8]>::to_vec).collect())
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_friend_on_an_older_build_still_shows_by_asking() {
    let (ada, bix) = (person(ADA), person(BIX));
    let endpoint = old_build(&bix).await;
    let bix_at = hint(&endpoint);
    let room = Room::host(endpoint, "bix".into()).await.unwrap();
    bix.knows(&ada, PeerAddr::default());
    let lobby = ada.lobby().await;
    ada.knows(&bix, bix_at);
    let mut seen = lobby.seen();
    secs_until(&mut seen, in_a_room).await;

    // A change waits for the next round: nothing pushes it.
    bix.link.set_walk_in_open(true);
    let open = |s: &[Seen]| s.iter().any(|f| f.room.is_some_and(|r| r.walk_in));
    skip(10).await;
    assert!(!open(&seen.borrow()));
    skip(12).await;
    secs_until(&mut seen, open).await;
    room.end().await;
}

#[tokio::test]
async fn an_older_build_that_offers_only_the_ask_is_answered() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;
    let raw = async |alpn: &[u8], frame: Vec<u8>| {
        let opts = ConnectOptions::new();
        let dialing = endpoint.connect_with_opts(to.clone(), alpn, opts).await;
        let conn = dialing.unwrap().await.unwrap();
        assert_eq!(conn.alpn(), alpn);
        let recv = say(&conn, &frame).await;
        RawWatch { conn, recv }
    };
    // Watches have a limiter of their own, so a burst of them costs no ask.
    for _ in 0..ASK_BURST {
        let mut watch = raw(WATCH_ALPN, watch_frame(&ada)).await;
        assert!(watch.frame().await.is_some());
    }
    assert_eq!(raw(WATCH_ALPN, watch_frame(&ada)).await.frame().await, None);
    let ask = Msg::Ask { pass: ada.pass }.to_bytes();
    let mut asked = raw(ALPN, ask).await;
    assert_eq!(asked.frame().await, answer(&bix, None));
    assert_eq!(asked.recv.read(&mut [0]).await.unwrap(), None, "one answer");
    // The watch's own kinds are unknown on the friend link.
    for frame in [watch_frame(&ada), WatchMsg::Now { room: None }.to_bytes()] {
        assert_eq!(raw(ALPN, frame).await.frame().await, None);
    }
}

#[tokio::test]
async fn a_watcher_that_stops_reading_loses_its_watch() {
    let (ada, bix) = (person(ADA), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    // Credit for the Answer and its length, and for no Now.
    let window = QuicTransportConfig::builder()
        .stream_receive_window(147u32.into())
        .build();
    let stingy = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(ada.secret.clone())
        .transport_config(window)
        .bind()
        .await
        .unwrap();
    let to = dial(bix.device, &lobby.hint());
    let held = RawWatch::open(&stingy, to, &watch_frame(&ada)).await;
    // The first heartbeat at 3 s and the 2 s it may take to write.
    skip(3).await;
    held.closed().await;
}

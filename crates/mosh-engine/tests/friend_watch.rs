//! The watch between real endpoints on loopback: a friend's change reaches the lobby by itself,
//! and nobody hears one who would get no answer to an ask.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use iroh::endpoint::{
    ConnectOptions, Connection, QuicTransportConfig, RecvStream, SendStream, presets,
};
use iroh::{EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr};
use mosh_core::friend::{
    ALPN, ASK_BURST, HostTag, Invite, Msg, RoomNow, Seen, WATCH_ALPN, WATCH2_ALPN, WalkIn, WatchMsg,
};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::pass::{CLOCK_SKEW_MS, KeyId, PASS_LIFETIME_MS, Pass, ServiceKey};
use mosh_core::wire::{ALPNS, MAX_MEMBERS};
use mosh_engine::{Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, bind};
use tokio::net::UdpSocket;
use tokio::sync::watch;

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;
const CY: u64 = 80_351_110_224_678_914;

/// How long a test waits for what must come. Only a hang or a break reaches it.
const PATIENCE: Duration = Duration::from_secs(30);
/// A change that was pushed shows in 1 s, and one that waited for the round in up to 20 s. This
/// tells them apart on a machine that stalls.
const PUSHED: f64 = 5.0;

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

fn unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as u64
}

fn person(discord: u64) -> Person {
    person_until(discord, unix_ms() + PASS_LIFETIME_MS)
}

/// Someone whose pass counts until `counts_until`, which is its expiry and the clock skew.
fn person_until(discord: u64, counts_until: u64) -> Person {
    let pinned = vec![ServiceKey {
        id: KeyId(1),
        public: *service().public().as_bytes(),
    }];
    let secret = SecretKey::generate();
    let device = PeerId(*secret.public().as_bytes());
    let expires = counts_until - CLOCK_SKEW_MS;
    let issued = expires - PASS_LIFETIME_MS;
    let sign = |m: &[u8]| service().sign(m).to_bytes();
    let pass = Pass::sign_with(KeyId(1), discord, device, issued, expires, sign).unwrap();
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
    let found = tokio::time::timeout(PATIENCE, seen.wait_for(|s| pred(s)));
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

/// Runs `secs` of the lobbies' clocks in a moment.
async fn skip(secs: u64) {
    skip_to(tokio::time::Instant::now(), secs).await;
}

/// Runs the lobbies' clocks to `secs` seconds after `from`, in steps short enough that every timer
/// and the packets it sends keep their order. Needs a test's own single-threaded runtime.
async fn skip_to(from: tokio::time::Instant, secs: u64) {
    while from.elapsed() < Duration::from_secs(secs) {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::time::resume();
        // For the step's packets.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A device that only the friend directory listed is watched as one the app has met is.
#[tokio::test]
async fn a_device_the_directory_listed_is_watched() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(&ada, PeerAddr::default());
    let key = data_encoding::HEXLOWER.encode(&bix.device.0);
    let file = format!(r#"{{"friends":[{{"id":"{BIX}","listed":["{key}"]}}]}}"#);
    let mut book = FriendBook::default();
    for friend in mosh_core::friends::Friends::parse(&file).unwrap().iter() {
        book.note_friend(friend, |_| bix_lobby.hint());
    }
    ada.link.set_book(book);
    let mut seen = ada_lobby.seen();
    secs_until(&mut seen, here).await;

    let endpoint = bind(bix.secret.clone(), Relays::Disabled).await.unwrap();
    let _room = Room::host(endpoint, "bix".into()).await.unwrap();
    let opened = secs_until(&mut seen, |s| s.iter().any(|f| f.room.is_some())).await;
    assert!(opened < PUSHED, "{opened}");
}

/// How long each change takes to show, from the moment the friend's app makes it.
#[tokio::test]
async fn each_change_is_pushed_and_a_friend_who_quits_goes_after_the_grace() {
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

    // From before the close, so a slow close cannot make the grace look short.
    let from = Instant::now();
    bix_lobby.close().await;
    secs_until(&mut seen, |s| s.is_empty()).await;
    let quit = from.elapsed().as_secs_f64();

    println!("room opened  -> shown   {opened:4.2} s");
    println!("guest joined -> shown   {headcount:4.2} s");
    println!("walk-in on   -> shown   {walk_in:4.2} s");
    println!("room closed  -> gone    {closed:4.2} s");
    println!("friend quit  -> dropped {quit:4.2} s");
    for shown in [opened, headcount, walk_in, closed] {
        assert!(shown < PUSHED, "{shown}");
    }
    // A change that only rode the 3 s heartbeat would take about 3 s each time. One stall can
    // slow one of these, not all three.
    let fastest = headcount.min(walk_in).min(closed);
    assert!(fastest < 2.0, "{fastest}");
    assert!((4.0..12.0).contains(&quit), "{quit}");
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
async fn a_friend_who_moves_between_lobby_and_room_never_leaves_the_rail() {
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
    assert!(shown < PUSHED, "{shown}");

    room.end().await;
    let back = bix.lobby().await;
    forward.to.send_replace(back.hint().direct[0]);
    let shown = secs_until(&mut seen, |s| s.is_empty() || here(s)).await;
    println!("room -> lobby shown {shown:4.2} s after the lobby is up");
    assert!(here(&seen.borrow()), "Bix never left the lobby");
    assert!(shown < PUSHED, "{shown}");
}

/// The next watch on `peer`, answered as `who` in no room. The caller says the rest.
async fn answers(peer: &Endpoint, who: &Person) -> (Connection, SendStream, RecvStream) {
    loop {
        let incoming = peer.accept().await.expect("the endpoint is open");
        // A dial that lost to another one ends before its stream.
        let Ok(conn) = incoming.await else { continue };
        let Ok((mut send, recv)) = conn.accept_bi().await else {
            continue;
        };
        assert_eq!(conn.alpn(), WATCH2_ALPN);
        tell(&mut send, &answer(who, None).unwrap()).await.unwrap();
        return (conn, send, recv);
    }
}

async fn tell(send: &mut SendStream, frame: &[u8]) -> Option<()> {
    let len = (frame.len() as u16).to_be_bytes();
    send.write_all(&[&len, frame].concat()).await.ok()
}

/// Repeats a heartbeat for as long as the watcher holds the watch.
async fn beats(mut send: SendStream) {
    let now = WatchMsg::Now { room: None }.to_bytes();
    while tell(&mut send, &now).await.is_some() {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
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
        tokio::time::timeout(PATIENCE, read)
            .await
            .expect("a frame or a close in time")
    }

    /// Waits for the peer's close, which gives code 0 and no reason, and says how long it took.
    async fn closed(&self) -> Duration {
        let from = Instant::now();
        let why = tokio::time::timeout(PATIENCE, self.conn.closed()).await;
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
    let _ = tell(&mut send, frame).await;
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
    // From before the watch, so a slow start cannot make the first silence look short.
    let from = Instant::now();
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    let idle = Some(WatchMsg::Now { room: None }.to_bytes());
    assert_eq!(held.frame().await, idle);
    let quiet = from.elapsed().as_secs_f64();
    assert!((2.5..7.5).contains(&quiet), "{quiet}");

    let _room = bix.hosts().await;
    let room = Some(RoomNow {
        host: HostTag::of(bix.device, ada.device),
        headcount: 1,
        capacity: MAX_MEMBERS as u8,
        walk_in: WalkIn::No,
    });
    let mut told = held.frame().await;
    while told == idle {
        told = held.frame().await;
    }
    assert_eq!(told, Some(WatchMsg::Now { room }.to_bytes()));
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
    assert!(held.closed().await.as_secs_f64() < PUSHED);
    assert_eq!(held.frame().await, None);

    bix.knows(&ada, PeerAddr::default());
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    bix.link.revoke();
    assert!(held.closed().await.as_secs_f64() < PUSHED);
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
    assert!(held.closed().await.as_secs_f64() < PUSHED);
}

#[tokio::test]
async fn a_watcher_that_revokes_its_link_ends_the_watches_it_holds() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let mut seen = lobby.seen();
    let (held, _) = tokio::join!(answers(&peer, &bix), secs_until(&mut seen, here));
    let from = Instant::now();
    ada.link.revoke();
    let ended = tokio::time::timeout(PATIENCE, seen.wait_for(|_| false)).await;
    assert!(ended.expect("the asking ended").is_err());
    // The lobby's endpoint is still open, and Bix's silence would end the watch only at 8 s.
    let gone = tokio::time::timeout(PATIENCE, held.0.closed()).await;
    gone.expect("Bix saw the watch end");
    assert!(from.elapsed().as_secs_f64() < PUSHED);
}

/// A pass admits its device until its expiry and the clock skew, and a watch lasts as long.
#[tokio::test]
async fn a_watch_ends_when_the_watchers_pass_stops_counting() {
    let counts_until = unix_ms() + 8_000;
    let (ada, bix) = (person_until(ADA, counts_until), person(BIX));
    let lobby = bix.lobby().await;
    bix.knows(&ada, PeerAddr::default());
    let to = dial(bix.device, &lobby.hint());
    let endpoint = ada.endpoint().await;
    let mut held = RawWatch::open(&endpoint, to, &watch_frame(&ada)).await;
    assert_eq!(held.frame().await, answer(&bix, None));
    while held.frame().await.is_some() {}
    let past = unix_ms().checked_sub(counts_until);
    let past = past.expect("the watch lived as long as the pass counted");
    assert!(past < 5_000, "{past} ms");
    held.closed().await;
}

/// Bix's app goes on after its pass stops counting, and Ada's lobby drops it all the same.
#[tokio::test]
async fn a_friend_whose_pass_stops_counting_leaves_the_rail() {
    let counts_until = unix_ms() + 8_000;
    let (ada, bix) = (person(ADA), person_until(BIX, counts_until));
    let peer = bix.endpoint().await;
    let lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let mut seen = lobby.seen();
    let (held, _) = tokio::join!(answers(&peer, &bix), secs_until(&mut seen, here));
    let (_conn, send, _recv) = held;
    let beating = tokio::spawn(beats(send));
    secs_until(&mut seen, |s| s.is_empty()).await;
    assert!(unix_ms() >= counts_until);
    beating.await.expect("Ada's app closed the watch");
}

/// Bix's app never ends the watch, as an honest one does at ten minutes.
#[tokio::test]
async fn a_watcher_leaves_a_watch_that_outlives_ten_minutes() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let mut seen = lobby.seen();
    let (held, _) = tokio::join!(answers(&peer, &bix), secs_until(&mut seen, here));
    let from = tokio::time::Instant::now();
    let (conn, send, _recv) = held;
    let _beating = tokio::spawn(beats(send));
    skip_to(from, 605).await;
    assert!(conn.close_reason().is_none(), "the honest end comes first");
    skip_to(from, 635).await;
    let left = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
    left.expect("Ada's app left the watch");
}

/// Bix's app breaks each watch right after its Answer. It would answer a burst of four and meet a
/// fifth with silence, so Ada's app leaves that one to the round.
#[tokio::test]
async fn a_burst_of_lost_watches_stays_within_what_the_friends_app_answers() {
    let (ada, bix) = (person(ADA), person(BIX));
    let peer = bix.endpoint().await;
    let _lobby = ada.lobby().await;
    ada.knows(&bix, hint(&peer));
    let mut watches = 0;
    // Longer than the four quick dials take, and short of the next round.
    let quick = Duration::from_secs(6);
    while let Ok((conn, mut send, _recv)) = tokio::time::timeout(quick, answers(&peer, &bix)).await
    {
        watches += 1;
        // The length of a frame longer than any may be.
        send.write_all(&u16::MAX.to_be_bytes()).await.unwrap();
        conn.closed().await;
    }
    assert_eq!(watches, ASK_BURST);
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
        if held.len() < 4 {
            assert_eq!(watch.frame().await, answer(&bix, None));
        } else {
            // One read to the end, since the answerer closes the connection after 2 s.
            let all = watch.recv.read_to_end(1024).await;
            let all = all.expect("the stream ends after the answer");
            assert_eq!(all[2..], answer(&bix, None).unwrap());
        }
        held.push((endpoint, watch));
    }
    held.pop();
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
    let asked = async {
        let (conn, mut send, _recv) = answers(&peer, &bix).await;
        send.finish().unwrap();
        conn.closed().await;
    };
    let mut seen = lobby.seen();
    tokio::join!(asked, secs_until(&mut seen, here));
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
    // QUIC keeps the connection alive: only the watch is silent.
    let (_held, _) = tokio::join!(answers(&peer, &bix), secs_until(&mut seen, here));
    let from = tokio::time::Instant::now();
    skip_to(from, 6).await;
    assert!(here(&seen.borrow()));
    skip_to(from, 13).await;
    let gone = seen.wait_for(|s| s.is_empty());
    let gone = tokio::time::timeout(Duration::from_secs(5), gone).await;
    gone.expect("gone by then").unwrap();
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
    let from = tokio::time::Instant::now();
    skip_to(from, 570).await;
    assert!(held.conn.close_reason().is_none());
    skip_to(from, 601).await;
    held.closed().await;
}

/// Ten minutes of both lobbies' clocks end the watch, and Ada proves its pass on a new one.
#[tokio::test]
async fn a_watch_that_runs_out_is_renewed_and_nobody_leaves_the_rail() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (_ada_lobby, _bix_lobby, mut seen) = ada_watches(&ada, &bix).await;
    let mut all = seen.clone();
    let stays = tokio::spawn(async move { all.wait_for(|s| s.is_empty()).await.is_err() });
    let from = tokio::time::Instant::now();
    skip_to(from, 597).await;
    // In real time past the end and the grace, since the new watch needs whole handshakes.
    tokio::time::sleep_until(from + Duration::from_secs(607)).await;
    let _room = bix.hosts().await;
    let shown = secs_until(&mut seen, in_a_room).await;
    assert!(shown < PUSHED, "{shown}");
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
    let gone = tokio::time::timeout(PATIENCE, invites.wait_for(|i| i.is_empty())).await;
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

//! The rail's lifecycle against real loopback endpoints.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};

use iroh::endpoint::Connection;
use iroh::{EndpointAddr, EndpointId, TransportAddr};
use mosh_core::friend::{ALPN, Msg, WalkIn};
use mosh_core::friends::{FriendId, Seen as Listed};
use mosh_core::pass::{KeyId, PASS_LIFETIME_MS};
use mosh_engine::{Endpoint, Room, bind, test_pass};
use tokio::sync::Semaphore;

use super::*;
use crate::friends::view::FriendSeen;

mod directory;
mod invites;

const WAIT: Duration = Duration::from_secs(10);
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

fn device_of(key: &SecretKey) -> PeerId {
    PeerId(*key.public().as_bytes())
}

fn pass_for(discord: u64, device: PeerId) -> Pass {
    test_pass(&service(), KeyId(1), discord, device).unwrap()
}

/// What the rail reads, as a test sets it, and what it was told.
#[derive(Default)]
struct Told {
    pass: Mutex<Option<Pass>>,
    friends: Mutex<Option<Friends>>,
    hints: Mutex<HashMap<PeerId, PeerAddr>>,
    noted: Mutex<Vec<(u64, PeerId)>>,
    shown: watch::Sender<FriendsView>,
    /// Every view told, in order.
    views: Mutex<Vec<FriendsView>>,
    /// How far ahead the rail's clock runs.
    later_ms: AtomicU64,
    /// One permit for each picture that may load.
    pictures: Option<Arc<Semaphore>>,
    pictures_out: AtomicUsize,
    pictures_asked: Mutex<Vec<u64>>,
    /// Set: telling the page of friends takes a while, and says here that it has begun.
    slow_show: Option<watch::Sender<bool>>,
}

struct Fake {
    key: SecretKey,
    told: Arc<Told>,
}

impl World for Fake {
    fn pass(&self) -> Option<Pass> {
        *self.told.pass.lock().unwrap()
    }

    fn friends(&self) -> Option<Friends> {
        self.told.friends.lock().unwrap().clone()
    }

    fn device(&self) -> Option<SecretKey> {
        Some(self.key.clone())
    }

    /// As the store does: the device joins the friend's entry in the list.
    fn note_heard(&self, discord: DiscordId, device: PeerId) {
        self.told
            .noted
            .lock()
            .unwrap()
            .push((discord.get(), device));
        if let Some(friends) = &mut *self.told.friends.lock().unwrap() {
            friends.note_heard(discord, device);
        }
    }

    fn mute_invites(&self, friend: FriendId, muted: bool) {
        if let Some(friends) = &mut *self.told.friends.lock().unwrap() {
            friends.mute_invites(friend, muted);
        }
    }

    fn hint(&self, device: PeerId) -> PeerAddr {
        let hints = self.told.hints.lock().unwrap();
        hints.get(&device).cloned().unwrap_or_default()
    }

    fn picture(&self, friend: FriendId) -> BoxFuture<Option<String>> {
        let told = self.told.clone();
        Box::pin(async move {
            told.pictures_asked.lock().unwrap().push(friend.get());
            told.pictures_out.fetch_add(1, SeqCst);
            let turn = told.pictures.as_ref()?.acquire().await.ok()?;
            turn.forget();
            told.pictures_out.fetch_sub(1, SeqCst);
            // Cy's never loads.
            (friend.get() != CY).then(|| format!("data:image/png;base64,{}", friend.get()))
        })
    }

    fn show(&self, view: &FriendsView) {
        if let Some(begun) = &self.told.slow_show
            && *view != FriendsView::Off
        {
            begun.send_replace(true);
            std::thread::sleep(Duration::from_millis(200));
        }
        self.told.shown.send_replace(view.clone());
        self.told.views.lock().unwrap().push(view.clone());
    }

    fn now_ms(&self) -> u64 {
        unix_ms() + self.told.later_ms.load(SeqCst)
    }
}

/// The app under test: its rail, and this device's key.
struct Me {
    rail: Rail,
    told: Arc<Told>,
    key: SecretKey,
}

impl Me {
    fn new() -> Me {
        Me::with(Told::default())
    }

    fn with(told: Told) -> Me {
        let key = SecretKey::generate();
        let told = Arc::new(told);
        let world = Fake {
            key: key.clone(),
            told: told.clone(),
        };
        let rail = Rail::new(world, pinned(), Relays::Disabled);
        Me { rail, told, key }
    }

    fn device(&self) -> PeerId {
        device_of(&self.key)
    }

    async fn sign_in(&self) {
        *self.told.pass.lock().unwrap() = Some(pass_for(ADA, self.device()));
        self.rail.reconcile().await;
    }

    /// Lists each friend with the devices given.
    async fn befriend(&self, friends: &[(u64, &str, &[PeerId])]) {
        *self.told.friends.lock().unwrap() = Some(list(friends));
        self.rail.reconcile().await;
    }

    /// Where the open lobby can be dialed. `None` while it is shut.
    async fn lobby(&self) -> Option<PeerAddr> {
        let held = self.rail.0.state.lock().await;
        held.lobby.as_ref().map(|open| open.lobby.hint())
    }

    async fn books_handed(&self) -> usize {
        let held = self.rail.0.state.lock().await;
        held.linked.as_ref().map_or(0, |l| l.books_handed)
    }

    async fn opens(&self) -> PeerAddr {
        let opened = async {
            loop {
                if let Some(at) = self.lobby().await {
                    return at;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(WAIT, opened)
            .await
            .expect("the lobby opened")
    }

    async fn shows(&self, pred: impl Fn(&FriendsView) -> bool) -> FriendsView {
        let mut shown = self.told.shown.subscribe();
        let found = shown.wait_for(|v| pred(v));
        tokio::time::timeout(WAIT, found)
            .await
            .expect("the view in time")
            .unwrap()
            .clone()
    }
}

fn hex(device: &PeerId) -> String {
    device.0.iter().map(|b| format!("{b:02x}")).collect()
}

fn list(friends: &[(u64, &str, &[PeerId])]) -> Friends {
    let friends: Vec<_> = friends
        .iter()
        .map(|(id, name, devices)| {
            let devices: Vec<String> = devices.iter().map(hex).collect();
            serde_json::json!({ "id": id.to_string(), "name": name, "devices": devices })
        })
        .collect();
    Friends::parse(&serde_json::json!({ "friends": friends }).to_string()).unwrap()
}

/// Bix alone, with these devices as the friend directory gave them.
fn bix_listed_at(listed: &[PeerId]) -> Friends {
    let mut friends = list(&[(BIX, "Bix", &[])]);
    let bix = FriendId::parse(&BIX.to_string()).unwrap();
    friends.set_listed(&[(bix, listed.to_vec())]);
    friends
}

fn dial(device: PeerId, at: &PeerAddr) -> EndpointAddr {
    let id = EndpointId::from_bytes(&device.0).unwrap();
    EndpointAddr::from_parts(id, at.direct.iter().copied().map(TransportAddr::Ip))
}

fn hint(endpoint: &Endpoint) -> PeerAddr {
    PeerAddr {
        relay: None,
        direct: endpoint.addr().ip_addrs().copied().collect(),
    }
}

async fn endpoint(key: &SecretKey) -> Endpoint {
    bind(key.clone(), Relays::Disabled).await.unwrap()
}

/// One ask on the friend link, and the answer to it. `None` when nothing came back.
async fn ask(from: &Endpoint, to: EndpointAddr, pass: Pass) -> Option<Msg> {
    let asked = async {
        let conn = from.connect(to, ALPN).await.ok()?;
        let (mut send, mut recv) = conn.open_bi().await.ok()?;
        let frame = Msg::Ask { pass }.to_bytes();
        send.write_all(&(frame.len() as u16).to_be_bytes())
            .await
            .ok()?;
        send.write_all(&frame).await.ok()?;
        send.finish().ok()?;
        let bytes = recv.read_to_end(1024).await.ok()?;
        conn.close(0u32.into(), b"");
        Msg::parse(bytes.get(2..)?).ok()
    };
    tokio::time::timeout(WAIT, asked).await.ok()?
}

/// The pass a friend of this app hears back when it asks the lobby.
async fn answered_with(me: &Me, friend: &SecretKey, discord: u64) -> Option<Pass> {
    let at = me.lobby().await?;
    let from = endpoint(friend).await;
    let pass = pass_for(discord, device_of(friend));
    match ask(&from, dial(me.device(), &at), pass).await? {
        Msg::Answer { pass, .. } => Some(pass),
        _ => None,
    }
}

#[test]
fn the_book_holds_every_friend_and_each_device_with_where_to_dial_it() {
    let told = Arc::new(Told::default());
    let [first, second] = [1, 2].map(|n| device_of(&SecretKey::from_bytes(&[n; 32])));
    let at = PeerAddr {
        relay: None,
        direct: vec!["127.0.0.1:9".parse().unwrap()],
    };
    told.hints.lock().unwrap().insert(first, at.clone());
    let world = Fake {
        key: SecretKey::generate(),
        told,
    };
    let friends = list(&[(BIX, "Bix", &[first, second]), (CY, "Cy", &[])]);

    let mut want = FriendBook::default();
    want.befriend(CY);
    want.note_device(BIX, first, at);
    want.note_device(BIX, second, PeerAddr::default());
    assert_eq!(book_of(&friends, &world), want);
    assert_eq!(book_of(&Friends::default(), &world), FriendBook::default());
}

#[test]
fn the_book_keeps_a_friends_vouched_devices_over_the_heard_ones() {
    let world = Fake {
        key: SecretKey::generate(),
        told: Arc::default(),
    };
    let device = |n: u8| device_of(&SecretKey::from_bytes(&[n; 32]));
    let vouched: Vec<PeerId> = (1..=8).map(device).collect();
    let file = |heard: &[PeerId]| {
        let entry = serde_json::json!({
            "id": BIX.to_string(),
            "devices": vouched.iter().map(hex).collect::<Vec<_>>(),
            "heard": heard.iter().map(hex).collect::<Vec<_>>(),
        });
        Friends::parse(&serde_json::json!({ "friends": [entry] }).to_string()).unwrap()
    };

    let mut want = FriendBook::default();
    for &device in &vouched {
        want.note_device(BIX, device, PeerAddr::default());
    }
    assert_eq!(book_of(&file(&[device(9), device(10)]), &world), want);
    // With room for it, a heard device is asked too.
    let few = list(&[(BIX, "Bix", &vouched[..1])]);
    let mut heard = few.clone();
    let pass = pass_for(BIX, device(9));
    let discord = pass.verify(&pinned(), &device(9), unix_ms()).unwrap();
    assert!(heard.note_heard(discord.discord(), device(9)));
    assert_ne!(book_of(&heard, &world), book_of(&few, &world));
}

#[tokio::test]
async fn the_lobby_opens_once_there_is_a_pass_and_answers_a_friend() {
    let me = Me::new();
    let bix = SecretKey::generate();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    assert_eq!(me.lobby().await, None);
    assert!(me.rail.link().is_none());
    assert_eq!(me.rail.view(), FriendsView::Off);

    me.sign_in().await;
    assert!(me.rail.link().is_some());
    me.shows(|v| matches!(v, FriendsView::Friends { .. })).await;
    let answer = answered_with(&me, &bix, BIX).await.expect("an answer");
    assert_eq!(Some(answer), *me.told.pass.lock().unwrap());
}

#[tokio::test]
async fn a_hold_returns_with_the_lobby_shut_and_the_key_free_for_a_room() {
    let me = Me::new();
    let bix = SecretKey::generate();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    me.sign_in().await;
    let at = me.opens().await;
    let asker = endpoint(&bix).await;
    let pass = pass_for(BIX, device_of(&bix));
    assert!(ask(&asker, dial(me.device(), &at), pass).await.is_some());

    let hold = me.rail.hold().await;
    assert_eq!(me.lobby().await, None);
    // Nothing answers where the lobby was, and a room binds the same key.
    let after = ask(&asker, dial(me.device(), &at), pass);
    let after = tokio::time::timeout(Duration::from_secs(1), after).await;
    assert!(!matches!(after, Ok(Some(_))), "the lobby still answers");
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    room.leave().await;
    drop(hold);
    me.opens().await;
}

#[tokio::test]
async fn the_lobby_stays_shut_until_the_last_hold_drops() {
    let me = Me::new();
    me.sign_in().await;
    let (first, second) = (me.rail.hold().await, me.rail.hold().await);
    drop(first);
    while me.rail.0.holds.load(SeqCst) != 1 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    me.rail.reconcile().await;
    assert_eq!(me.lobby().await, None);
    drop(second);
    me.opens().await;
}

#[tokio::test]
async fn a_hold_waits_for_its_rooms_endpoint_to_close_before_the_lobby_opens() {
    let me = Me::new();
    me.sign_in().await;
    let mut hold = me.rail.hold().await;
    let room = endpoint(&me.key).await;
    hold.until(room.closed());
    drop(hold);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(me.lobby().await, None);
    room.close().await;
    me.opens().await;
}

#[tokio::test]
async fn a_hold_given_up_while_it_waits_is_released() {
    let me = Me::new();
    me.sign_in().await;
    let held = me.rail.0.state.lock().await;
    let gave_up = tokio::time::timeout(Duration::from_millis(50), me.rail.hold()).await;
    assert!(gave_up.is_err());
    drop(held);
    me.opens().await;
}

#[tokio::test]
async fn signing_out_drops_the_link_and_the_rail_goes_off() {
    let me = Me::new();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    me.sign_in().await;
    me.shows(|v| *v != FriendsView::Off).await;

    *me.told.pass.lock().unwrap() = None;
    me.rail.reconcile().await;
    assert!(me.rail.link().is_none());
    assert_eq!(me.lobby().await, None);
    assert_eq!(me.rail.view(), FriendsView::Off);
    assert_eq!(*me.told.shown.borrow(), FriendsView::Off);
}

#[tokio::test]
async fn signing_out_while_the_page_is_told_of_friends_still_ends_off() {
    let begun = watch::Sender::new(false);
    let me = Me::with(Told {
        slow_show: Some(begun.clone()),
        ..Told::default()
    });
    me.sign_in().await;
    let mut begun = begun.subscribe();
    let telling = begun.wait_for(|begun| *begun);
    tokio::time::timeout(WAIT, telling).await.unwrap().unwrap();

    *me.told.pass.lock().unwrap() = None;
    me.rail.reconcile().await;
    // Past the time a slow word takes to land.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(me.rail.view(), FriendsView::Off);
    let views = me.told.views.lock().unwrap();
    let off = views.iter().position(|v| *v == FriendsView::Off);
    let after = &views[off.expect("told off")..];
    assert!(after.iter().all(|v| *v == FriendsView::Off), "{views:?}");
}

#[tokio::test]
async fn a_pass_that_does_not_check_out_gives_no_link() {
    let me = Me::new();
    let week = PASS_LIFETIME_MS;
    let now = unix_ms();
    let expired = Pass::sign_with(
        KeyId(1),
        ADA,
        me.device(),
        now - week,
        now - week / 7,
        |m| service().sign(m).to_bytes(),
    )
    .unwrap();
    let another = pass_for(ADA, device_of(&SecretKey::generate()));
    let unsigned = test_pass(&SecretKey::generate(), KeyId(1), ADA, me.device()).unwrap();
    for pass in [expired, another, unsigned] {
        *me.told.pass.lock().unwrap() = Some(pass);
        me.rail.reconcile().await;
        assert!(me.rail.link().is_none());
        assert_eq!(me.lobby().await, None);
        assert_eq!(me.rail.view(), FriendsView::Off);
    }
}

#[tokio::test]
async fn a_link_goes_when_its_pass_runs_out_and_a_renewed_pass_replaces_it() {
    let me = Me::new();
    let bix = SecretKey::generate();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    me.sign_in().await;
    let first = *me.told.pass.lock().unwrap();

    let now = unix_ms();
    let renewed = Pass::sign_with(
        KeyId(1),
        ADA,
        me.device(),
        now,
        now + PASS_LIFETIME_MS / 2,
        |m| service().sign(m).to_bytes(),
    )
    .unwrap();
    assert_ne!(Some(renewed), first);
    *me.told.pass.lock().unwrap() = Some(renewed);
    me.rail.reconcile().await;
    assert_eq!(answered_with(&me, &bix, BIX).await, Some(renewed));

    me.told.later_ms.store(PASS_LIFETIME_MS, SeqCst);
    me.rail.reconcile().await;
    assert!(me.rail.link().is_none());
    assert_eq!(me.lobby().await, None);
    assert_eq!(me.rail.view(), FriendsView::Off);
}

/// A friend's device as a bare endpoint, which counts what the app does with it.
async fn next_ask(at: &Endpoint, within: Duration) -> Option<Connection> {
    let incoming = tokio::time::timeout(within, at.accept()).await.ok()??;
    incoming.await.ok()
}

#[tokio::test]
async fn a_device_a_friend_proves_is_kept_without_starting_a_round_of_asks() {
    let me = Me::new();
    let bix = SecretKey::generate();
    let bix_at = endpoint(&bix).await;
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(device_of(&bix), hint(&bix_at));
    // A device from an earlier room, so the list reads the new one ahead of it.
    let old = device_of(&SecretKey::generate());
    me.befriend(&[(BIX, "Bix", &[old])]).await;
    me.sign_in().await;
    let handed = me.books_handed().await;
    let at = me.opens().await;
    let pass = pass_for(BIX, device_of(&bix));
    ask(&bix_at, dial(me.device(), &at), pass)
        .await
        .expect("an answer");

    let kept = async {
        while me.told.noted.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(WAIT, kept).await.unwrap();
    assert_eq!(*me.told.noted.lock().unwrap(), [(BIX, device_of(&bix))]);
    // Asking vouches for nothing: the host is still to be told of a walk-in from this device.
    let checked = pass.verify(&pinned(), &device_of(&bix), unix_ms()).unwrap();
    let mut friends = me.told.friends.lock().unwrap().clone().unwrap();
    let entry = friends.get(checked.discord()).unwrap();
    assert_eq!(entry.heard(), [device_of(&bix)]);
    assert_eq!(entry.devices(), [old]);
    assert!(friends.note_device(checked.discord(), device_of(&bix)));
    // The next tick reads the list, which holds the device now.
    me.rail.reconcile().await;
    assert_eq!(me.books_handed().await, handed);
    assert!(next_ask(&bix_at, Duration::from_secs(1)).await.is_none());

    // A change the user made does start a round, and it reaches the learned device.
    me.befriend(&[(BIX, "Bix", &[old, device_of(&bix)]), (CY, "Cy", &[])])
        .await;
    assert_eq!(me.books_handed().await, handed + 1);
    assert!(next_ask(&bix_at, WAIT).await.is_some());
}

#[tokio::test]
async fn a_listed_device_is_asked_and_one_that_asks_is_kept_as_heard() {
    let me = Me::new();
    let bix = SecretKey::generate();
    let bix_at = endpoint(&bix).await;
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(device_of(&bix), hint(&bix_at));
    *me.told.friends.lock().unwrap() = Some(bix_listed_at(&[device_of(&bix)]));
    me.sign_in().await;
    // No shared room: the directory's word alone makes the lobby ask it.
    let asked = next_ask(&bix_at, WAIT)
        .await
        .expect("the listed device is asked");
    asked.close(0u32.into(), b"");

    let handed = me.books_handed().await;
    let at = me.opens().await;
    ask(
        &bix_at,
        dial(me.device(), &at),
        pass_for(BIX, device_of(&bix)),
    )
    .await
    .expect("an answer");
    let kept = async {
        while me.told.noted.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(WAIT, kept).await.unwrap();
    let friends = me.told.friends.lock().unwrap().clone().unwrap();
    let entry = friends.iter().next().unwrap();
    assert_eq!(entry.heard(), [device_of(&bix)]);
    assert_eq!((entry.listed(), entry.devices()), (&[][..], &[][..]));
    // The next tick reads the same devices, so it starts no round of asks.
    me.rail.reconcile().await;
    assert_eq!(me.books_handed().await, handed);
}

#[tokio::test]
async fn a_friends_open_room_shows_and_the_rail_names_the_door_to_it() {
    let me = Me::new();
    let bix = SecretKey::generate();
    let link = FriendLink::new(pinned(), pass_for(BIX, device_of(&bix)), device_of(&bix)).unwrap();
    link.set_walk_in_open(true);
    let mut book = FriendBook::default();
    book.befriend(ADA);
    link.set_book(book);
    let bix_ep = endpoint(&bix).await;
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(device_of(&bix), hint(&bix_ep));
    let _room = Room::host(bix_ep, "bix".into()).await.unwrap();

    me.befriend(&[(BIX, "Bix", &[device_of(&bix)])]).await;
    me.sign_in().await;
    let view = me
        .shows(|v| matches!(v, FriendsView::Friends { rooms, .. } if !rooms.is_empty()))
        .await;
    let FriendsView::Friends { rooms, open } = view else {
        unreachable!("matched above");
    };
    assert_eq!(open, Vec::<FriendSeen>::new());
    assert_eq!(rooms[0].host_name.as_deref(), Some("Bix"));
    assert!(rooms[0].can_join);
    assert_eq!(
        me.rail.door(&rooms[0].key),
        Some(Door::Host(device_of(&bix)))
    );
    assert_eq!(
        me.rail
            .door(&device_of(&bix).0.map(|b| format!("{b:02x}")).concat()),
        None
    );

    // A join the person asked for shuts the lobby. Asking again names the same host, and no
    // other room does.
    let asks = async |key: &str| me.rail.ticket_to_ask(key).await.map(|t| t.addr.id);
    let host = Some(EndpointId::from_bytes(&device_of(&bix).0).unwrap());
    assert_eq!(asks(&rooms[0].key).await, host);
    let hold = me.rail.hold().await;
    assert_eq!(asks(&rooms[0].key).await, host, "while the lobby is shut");
    assert_eq!(asks("00").await, None);
    drop(hold);
    me.opens().await;
    assert_eq!(asks(&rooms[0].key).await, host);
    assert_eq!(asks("00").await, None);

    *me.told.pass.lock().unwrap() = None;
    me.rail.reconcile().await;
    assert_eq!(me.rail.door(&rooms[0].key), None);
    assert!(me.rail.ticket_to_ask(&rooms[0].key).await.is_none());
    // Signed in again, before the lobby has heard from anyone: the old ticket is forgotten.
    *me.told.pass.lock().unwrap() = Some(pass_for(ADA, me.device()));
    me.rail.reconcile().await;
    if me.rail.door(&rooms[0].key).is_none() {
        assert!(me.rail.ticket_to_ask(&rooms[0].key).await.is_none());
    }
}

#[tokio::test]
async fn a_new_link_starts_with_the_walk_in_word_and_a_change_reaches_it() {
    let me = Me::new();
    let bix = SecretKey::generate();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    // Said before there is any link, as for a member who signs in while hosting.
    let first = me.rail.next_room();
    me.rail.set_walk_in_open(first, true);
    me.sign_in().await;
    // A room on this device's key, as the app hosts one, answers for it.
    let _hold = me.rail.hold().await;
    let room_ep = endpoint(&me.key).await;
    let at = hint(&room_ep);
    let _room = Room::host(room_ep, "ada".into()).await.unwrap();
    let from = endpoint(&bix).await;
    let pass = pass_for(BIX, device_of(&bix));
    let walk_in = async || match ask(&from, dial(me.device(), &at), pass).await {
        Some(Msg::Answer { room, .. }) => room.map(|r| r.walk_in),
        _ => panic!("no answer"),
    };
    assert_eq!(walk_in().await, Some(WalkIn::Yes));
    me.rail.set_walk_in_open(first, false);
    assert_eq!(walk_in().await, Some(WalkIn::No));
    // A room that hosted earlier ends late: its "no" does not shut the room that hosts now.
    let second = me.rail.next_room();
    me.rail.set_walk_in_open(second, true);
    me.rail.set_walk_in_open(first, false);
    assert_eq!(walk_in().await, Some(WalkIn::Yes));
}

#[tokio::test]
async fn pictures_load_one_at_a_time_and_a_failed_one_is_not_asked_again() {
    let turns = Arc::new(Semaphore::new(0));
    let me = Me::with(Told {
        pictures: Some(turns.clone()),
        ..Told::default()
    });
    me.sign_in().await;
    let avatar = mosh_core::friends::AvatarHash::parse(&"a".repeat(32));
    let listed = [(BIX, "Bix"), (CY, "Cy")].map(|(id, name)| Listed {
        id: FriendId::parse(&id.to_string()).unwrap(),
        name: name.into(),
        avatar: avatar.clone(),
    });
    let friends = Friends::default().refreshed(listed.into(), 1);
    // Drive the lobby's watching by hand: who answered is what a real lobby would report.
    let seen = watch::Sender::new(Vec::new());
    me.rail.0.friends.send_replace(friends);
    let showing = spawn(show_lobby(Arc::downgrade(&me.rail.0), seen.subscribe()));
    let answered = [BIX, CY].map(|id| {
        let key = SecretKey::generate();
        let keys = pinned();
        let pass = pass_for(id, device_of(&key));
        let verified = pass.verify(&keys, &device_of(&key), unix_ms()).unwrap();
        Seen {
            discord: verified.discord(),
            device: device_of(&key),
            room: None,
            member_invites: false,
        }
    });
    seen.send_replace(answered.to_vec());

    let asked = async |n: usize| {
        let at_least = async {
            while me.told.pictures_asked.lock().unwrap().len() < n {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(WAIT, at_least).await.unwrap();
    };
    asked(1).await;
    // A new answer while one loads asks for no other.
    seen.send_replace(answered.to_vec());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(me.told.pictures_out.load(SeqCst), 1);
    assert_eq!(me.told.pictures_asked.lock().unwrap().len(), 1);
    turns.add_permits(2);
    asked(2).await;
    let view = me
        .shows(|v| {
            matches!(v, FriendsView::Friends { open, .. }
                if open.iter().any(|f| f.picture.is_some()))
        })
        .await;
    let FriendsView::Friends { open, .. } = view else {
        unreachable!("matched above");
    };
    let pictures: Vec<bool> = open.iter().map(|f| f.picture.is_some()).collect();
    assert_eq!(pictures, [true, false]);
    for _ in 0..3 {
        seen.send_replace(answered.to_vec());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(me.told.pictures_asked.lock().unwrap().len(), 2);
    showing.abort();
}

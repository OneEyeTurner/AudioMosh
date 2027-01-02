//! The friend link's I/O: answering a friend's ask from the lobby or from inside a room, and
//! asking each friend's device while the lobby is open. The rules are `mosh_core::friend`. A
//! friend whose app speaks the watch stays connected and hears each change (`friend/watch.rs`).
//!
//! A [`FriendLink`] is this device's side of the link: its pass, the keys it pins and its friends.
//! While one is alive, every endpoint of this device answers asks: a [`Lobby`]'s own endpoint, and
//! a room's, whose accept paths hand friend-link connections to [`sort`]. A room says what it is
//! through [`in_room`], and hands over the code a guest's friends may fetch.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream};
use iroh::{Endpoint, SecretKey};
use mosh_core::friend::{
    ALPN, ASK_EVERY_MS, AskLimiter, Heard, MAX_FRAME, MemberCode, Msg, Seen, WATCH_ALPN,
    WATCH2_ALPN, WATCH3_ALPN, hear_ask, hear_fetch, room_now, settle,
};
use mosh_core::friend_invite::Pending;
use mosh_core::friends::Friend;
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::pass::{DiscordId, Pass, PassError, ServiceKey};
use mosh_core::room::RoomState;
use mosh_core::wire::ProfileJoinCode;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::host::Slots;
use crate::net::{self, Relays};
use crate::room::Shared;
use crate::ticket::parse_join_code;

mod invite;
// Not named `watch`: that is the tokio channel here.
#[path = "friend/watch.rs"]
mod watching;
pub(crate) use invite::Asking;
use watching::{Event, Reply, Watches};

/// How often the lobby asks each friend's device that it holds no watch on. A friend's app answers
/// one ask every [`ASK_EVERY_MS`] once a device has spent its burst, so asking any faster would get
/// silence.
pub const POLL_EVERY: Duration = Duration::from_secs(20);
const _: () = assert!(POLL_EVERY.as_millis() > ASK_EVERY_MS as u128);
/// Asks in a row a friend who answered may miss and still show, so one lost ask does not hide
/// them: the ask that lands while their app moves from the lobby to a room, say.
const MISSES_KEPT: u32 = 1;
/// One ask, from dial to answer.
const ASK_DEADLINE: Duration = Duration::from_secs(6);
/// One answer, from the QUIC handshake to the answer's last byte: the room's own deadline for
/// a first message.
const SERVE_DEADLINE: Duration = crate::host::HELLO_DEADLINE;
/// How long the answerer waits for the asker to close after the answer is written.
const CLOSE_WAIT: Duration = Duration::from_secs(2);
/// How long [`Lobby::close`] waits for its endpoint to close.
const CLOSE_GRACE: Duration = Duration::from_millis(300);
/// Asks from devices in the book that this app answers at once. One more is dropped unanswered.
const MAX_SERVING: usize = 32;
/// The same for devices the book does not hold, which anyone can mint: a friend's new device
/// among them, and every stranger.
const MAX_SERVING_UNKNOWN: usize = 8;
/// Asks the lobby has out at once.
const MAX_ASKING: usize = 32;
/// Devices the lobby asks in one round.
pub const MAX_DEVICES: usize = 512;
/// Device keys the link keeps for one friend. A new one past this drops the first noted.
pub const MAX_DEVICES_PER_FRIEND: usize = 8;

/// The friends this app knows and the devices seen for each. The app fills it from
/// `friends.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FriendBook {
    /// Each friend's devices, lowest rank first: the order they were noted in.
    friends: HashMap<u64, Vec<Device>>,
}

/// One device of a friend, as the book holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Device {
    key: PeerId,
    hint: PeerAddr,
    /// Only the friend directory gave it, so its first ask is news to the app.
    listed: bool,
}

impl Device {
    fn to_dial(&self) -> (PeerId, PeerAddr) {
        (self.key, self.hint.clone())
    }
}

impl FriendBook {
    /// Counts `discord` as a friend, with no device yet.
    pub fn befriend(&mut self, discord: u64) {
        self.friends.entry(discord).or_default();
    }

    /// Counts `friend` as a friend, with the devices `friends.json` keeps for them: the heard,
    /// then the listed, then the vouched. So a full book drops them in that order. `hint` is as
    /// in [`FriendBook::note_device`].
    pub fn note_friend(&mut self, friend: &Friend, hint: impl Fn(PeerId) -> PeerAddr) {
        self.befriend(friend.id.get());
        let listed = friend.listed();
        let keys = friend.heard().iter().chain(listed);
        for &key in keys.chain(friend.devices()) {
            let device = Device {
                key,
                hint: hint(key),
                listed: listed.contains(&key),
            };
            self.push(friend.id.get(), device);
        }
    }

    /// Notes a device of a friend, ranked above those noted before it. `hint` says where to dial
    /// it: empty outside tests, where the device key alone finds it. `false` when the book knew
    /// it already.
    pub fn note_device(&mut self, discord: u64, device: PeerId, hint: PeerAddr) -> bool {
        let device = Device {
            key: device,
            hint,
            listed: false,
        };
        self.push(discord, device)
    }

    fn push(&mut self, discord: u64, device: Device) -> bool {
        let devices = self.friends.entry(discord).or_default();
        if devices.iter().any(|known| known.key == device.key) {
            return false;
        }
        if devices.len() >= MAX_DEVICES_PER_FRIEND {
            devices.remove(0);
        }
        devices.push(device);
        true
    }

    /// Notes a device a friend asked from. `true` when that is news to keep: the book did not
    /// hold it, or held it only as listed.
    fn hear(&mut self, discord: u64, device: PeerId, hint: PeerAddr) -> bool {
        let devices = self.friends.get_mut(&discord);
        match devices.and_then(|d| d.iter_mut().find(|d| d.key == device)) {
            Some(held) => std::mem::take(&mut held.listed),
            None => self.note_device(discord, device, hint),
        }
    }

    fn knows(&self, discord: DiscordId) -> bool {
        self.friends.contains_key(&discord.get())
    }

    fn holds(&self, device: PeerId) -> bool {
        let mut all = self.friends.values().flatten();
        all.any(|known| known.key == device)
    }

    /// The devices one round asks, in the order it asks them, at most [`MAX_DEVICES`]: every
    /// friend's best before any friend's second. A friend's best is one that `answered`, then
    /// the one of highest rank. Among friends, those whose device answered go first.
    fn round(&self, answered: impl Fn(&PeerId) -> bool) -> Vec<(PeerId, PeerAddr)> {
        let mut all = Vec::new();
        for devices in self.friends.values() {
            let mut best_first: Vec<_> = devices
                .iter()
                .rev()
                .map(|device| (!answered(&device.key), device))
                .collect();
            // Stable: rank still orders the devices that answered, and those that did not.
            best_first.sort_by_key(|(silent, _)| *silent);
            let placed = best_first.into_iter().enumerate();
            all.extend(placed.map(|(place, (silent, device))| (place, silent, device)));
        }
        all.sort_by_key(|(place, silent, _)| (*place, *silent));
        let asked = all.into_iter().take(MAX_DEVICES);
        asked.map(|(_, _, device)| device.to_dial()).collect()
    }

    /// Where to dial `device`. `None` when the book does not hold it.
    fn hint(&self, device: PeerId) -> Option<PeerAddr> {
        let mut all = self.friends.values().flatten();
        all.find(|known| known.key == device)
            .map(|known| known.hint.clone())
    }
}

struct Inner {
    keys: Vec<ServiceKey>,
    pass: Pass,
    device: PeerId,
    book: watch::Sender<FriendBook>,
    /// Counts each [`FriendLink::set_book`], which starts a round of asks. A device learned from
    /// an ask does not, so a friend cannot make this app ask faster.
    book_set: watch::Sender<u64>,
    /// Connections still owing their handshake or their ask, a guest's unsorted ones among them.
    /// A new one evicts the oldest, so silent connections cannot keep a friend, who asks within
    /// milliseconds, from being heard.
    pending: Mutex<Slots>,
    /// Devices in the book have a limiter and slots of their own, so keys minted to fill the
    /// strangers' cannot lock a known friend out.
    limiter: Mutex<AskLimiter>,
    stranger_limiter: Mutex<AskLimiter>,
    serving: Arc<Semaphore>,
    serving_unknown: Arc<Semaphore>,
    walk_in_open: AtomicBool,
    /// Set by [`FriendLink::revoke`]. A connection being served holds this link for seconds, so
    /// dropping the app's handles alone would not stop it answering.
    revoked: AtomicBool,
    learned: broadcast::Sender<(DiscordId, PeerId)>,
    invites: invite::Invites,
    watched: watching::Watched,
}

/// What this process knows about one device key of its own: the link that answers for it and the
/// room it is in. Rooms and links are made apart, in either order, and meet here.
#[derive(Default)]
struct Local {
    link: Weak<Inner>,
    room: Option<Here>,
}

/// A room this device is in, as its friend link reads it.
struct Here {
    state: watch::Receiver<RoomState>,
    shared: Arc<Shared>,
    /// The host's code for this member's friends, while this member is its guest.
    member_invite: watch::Receiver<Option<ProfileJoinCode>>,
}

static LOCAL: LazyLock<Mutex<HashMap<PeerId, Local>>> = LazyLock::new(Mutex::default);

fn local<T>(device: PeerId, f: impl FnOnce(&mut Local) -> T) -> T {
    let mut all = LOCAL.lock().expect("no panic while held");
    let out = f(all.entry(device).or_default());
    all.retain(|_, l| l.link.strong_count() > 0 || l.room.is_some());
    out
}

/// This device's side of the friend link. Cheap to clone. Dropping the last clone stops every
/// endpoint of this device from answering.
#[derive(Clone)]
pub struct FriendLink(Arc<Inner>);

impl FriendLink {
    /// `pass` must be this device's own and in date, checked against `keys` as a friend's is.
    pub fn new(keys: Vec<ServiceKey>, pass: Pass, device: PeerId) -> Result<Self, PassError> {
        pass.verify(&keys, &device, unix_ms())?;
        let inner = Arc::new(Inner {
            keys,
            pass,
            device,
            book: watch::Sender::new(FriendBook::default()),
            book_set: watch::Sender::new(0),
            pending: Mutex::default(),
            limiter: Mutex::default(),
            stranger_limiter: Mutex::default(),
            serving: Arc::new(Semaphore::new(MAX_SERVING)),
            serving_unknown: Arc::new(Semaphore::new(MAX_SERVING_UNKNOWN)),
            walk_in_open: AtomicBool::new(false),
            revoked: AtomicBool::new(false),
            learned: broadcast::Sender::new(64),
            invites: Default::default(),
            watched: Default::default(),
        });
        local(device, |l| l.link = Arc::downgrade(&inner));
        Ok(Self(inner))
    }

    /// Stops this link for good, at once: no endpoint of this device answers on it again, and it
    /// writes its pass nowhere again, in an answer, an ask, an invite or a fetch. The watches it
    /// holds end at once, and those held on it within a second. The app calls it when the account
    /// signs out or its pass is replaced or runs out.
    pub fn revoke(&self) {
        self.0.revoked.store(true, Relaxed);
        local(self.0.device, |l| {
            if std::ptr::eq(l.link.as_ptr(), Arc::as_ptr(&self.0)) {
                l.link = Weak::new();
            }
        });
        // The round this starts finds the link revoked, and ends the asking.
        self.0.book_set.send_modify(|n| *n += 1);
    }

    fn revoked(&self) -> bool {
        self.0.revoked.load(Relaxed)
    }

    /// Notes a device of a friend that the app holds, without starting a round of asks. A book
    /// the app set since this link learned the device may lack it.
    pub fn keep(&self, discord: DiscordId, device: PeerId, hint: PeerAddr) {
        self.0
            .book
            .send_if_modified(|b| b.knows(discord) && b.hear(discord.get(), device, hint));
    }

    /// Replaces the friends this link answers and asks.
    pub fn set_book(&self, book: FriendBook) {
        self.0.book.send_replace(book);
        self.drop_unfriended();
        self.0.book_set.send_modify(|n| *n += 1);
    }

    /// The host's word that a friend who asks would pass its gate. Off until the app says so.
    pub fn set_walk_in_open(&self, open: bool) {
        self.0.walk_in_open.store(open, Relaxed);
    }

    /// Each device key a friend proved with a pass that the book did not hold, or held only as
    /// listed, for the app to keep. The link's own book holds it as heard already.
    pub fn learned(&self) -> broadcast::Receiver<(DiscordId, PeerId)> {
        self.0.learned.subscribe()
    }

    /// Answers one connection on the friend link, or says nothing at all.
    async fn serve(&self, accepting: Accepting) {
        // Until its ask has arrived a connection is only pending, and a newer one may evict it.
        let Ok(evicted) = self.0.pending.lock().map(|mut p| p.take()) else {
            return;
        };
        let asked = tokio::select! {
            _ = evicted => return,
            asked = tokio::time::timeout(SERVE_DEADLINE, self.receive(accepting)) => asked,
        };
        let Ok(Some((conn, send, recv, frame))) = asked else {
            return;
        };
        let answer = async {
            if is_watch(conn.alpn()) {
                return self.answer_watch(&conn, send, recv, &frame).await;
            }
            drop(recv);
            self.answer(&conn, send, &frame).await
        };
        let answered = tokio::time::timeout(SERVE_DEADLINE, answer);
        if !matches!(answered.await, Ok(Some(()))) {
            // Every refusal looks the same from outside.
            conn.close(0u32.into(), b"");
        }
    }

    /// The handshake and the first frame's bytes, from a device within its limit.
    async fn receive(
        &self,
        accepting: Accepting,
    ) -> Option<(Connection, SendStream, RecvStream, Vec<u8>)> {
        let conn = accepting.await.ok()?;
        let peer = PeerId(*conn.remote_id().as_bytes());
        let in_book = self.0.book.borrow().holds(peer);
        let limiter = match in_book {
            _ if is_watch(conn.alpn()) => self.0.watched.limiter(in_book),
            true => &self.0.limiter,
            false => &self.0.stranger_limiter,
        };
        let allowed = limiter.lock().ok()?.allow(peer, mono_ms());
        let asked = match allowed {
            true => read_ask(&conn).await,
            false => None,
        };
        if asked.is_none() {
            conn.close(0u32.into(), b"");
        }
        asked.map(|(send, recv, frame)| (conn, send, recv, frame))
    }

    async fn answer(&self, conn: &Connection, mut send: SendStream, frame: &[u8]) -> Option<()> {
        let peer = PeerId(*conn.remote_id().as_bytes());
        // An invite gets no frame back, so it takes no answer slot.
        if self.revoked() {
            return None;
        }
        let msg = Msg::parse(frame).ok()?;
        if matches!(msg, Msg::Invite { .. } | Msg::MemberInvite { .. }) {
            return self.receive_invite(frame, peer);
        }
        let _slot = self.answer_slot(peer)?;
        let is_friend = |id| self.0.book.borrow().knows(id);
        let reply = match msg {
            // A fetch changes nothing here, so it does not teach the link the asker's device.
            Msg::Fetch { .. } => {
                hear_fetch(frame, &peer, &self.0.keys, is_friend, unix_ms()).ok()?;
                Msg::Code {
                    pass: self.0.pass,
                    code: self.member_code()?,
                }
            }
            _ => {
                let asker = hear_ask(frame, &peer, &self.0.keys, is_friend, unix_ms()).ok()?;
                if self.revoked() {
                    return None;
                }
                self.learn(asker.discord(), peer);
                Msg::Answer {
                    pass: self.0.pass,
                    room: self.room(peer, false),
                }
            }
        };
        if self.revoked() {
            return None;
        }
        write_frame(&mut send, &reply.to_bytes()).await?;
        let _ = tokio::time::timeout(CLOSE_WAIT, conn.closed()).await;
        Some(())
    }

    fn answer_slot(&self, peer: PeerId) -> Option<OwnedSemaphorePermit> {
        let slots = match self.0.book.borrow().holds(peer) {
            true => &self.0.serving,
            false => &self.0.serving_unknown,
        };
        slots.clone().try_acquire_owned().ok()
    }

    /// What this device answers `asker` about its room. `reads_code` says the asker's
    /// connection reads a guest's word that it holds its host's code ([`WATCH3_ALPN`]).
    fn room(&self, asker: PeerId, reads_code: bool) -> Option<mosh_core::friend::RoomNow> {
        let open = self.0.walk_in_open.load(Relaxed);
        let says_code = reads_code && self.member_code().is_some();
        local(self.0.device, |l| {
            let here = l.room.as_ref()?;
            room_now(
                &here.state.borrow(),
                here.shared.me(),
                asker,
                open,
                says_code,
            )
        })
    }

    /// The code of the room this device is a guest in, while its host shares one.
    fn member_code(&self) -> Option<MemberCode> {
        local(self.0.device, |l| {
            let here = l.room.as_ref()?;
            // A member that takes over is the state's host a moment before its old code goes.
            if here.state.borrow().host == here.shared.me() {
                return None;
            }
            code_of(&here.member_invite.borrow())
        })
    }

    fn learn(&self, discord: DiscordId, device: PeerId) {
        let new = self
            .0
            .book
            .send_if_modified(|b| b.hear(discord.get(), device, PeerAddr::default()));
        if new {
            let _ = self.0.learned.send((discord, device));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        local(self.device, |_| ());
    }
}

/// The join code a guest holds, as a Code frame carries it.
pub(crate) fn code_of(code: &Option<ProfileJoinCode>) -> Option<MemberCode> {
    let ticket = parse_join_code(code.as_ref()?.as_str()).ok()?;
    Some(MemberCode {
        host: PeerId(*ticket.addr.id.as_bytes()),
        token: ticket.invite,
    })
}

/// Holds a room's place in what this device answers. Dropping it ends that.
pub(crate) struct InRoom(PeerId, Arc<Shared>);

/// Tells this device's friend link, now or once there is one, which room it is in.
pub(crate) fn in_room(
    device: PeerId,
    state: watch::Receiver<RoomState>,
    shared: Arc<Shared>,
    member_invite: watch::Receiver<Option<ProfileJoinCode>>,
) -> InRoom {
    let here = Here {
        state,
        shared: shared.clone(),
        member_invite,
    };
    local(device, |l| l.room = Some(here));
    InRoom(device, shared)
}

impl Drop for InRoom {
    fn drop(&mut self) {
        // A room this device entered since is another handle's to clear.
        local(self.0, |l| {
            if l.room
                .as_ref()
                .is_some_and(|here| Arc::ptr_eq(&here.shared, &self.1))
            {
                l.room = None;
            }
        });
    }
}

/// `link` while it lives and is not revoked.
fn unrevoked(link: &Weak<Inner>) -> Option<FriendLink> {
    link.upgrade().map(FriendLink).filter(|l| !l.revoked())
}

/// The link that answers for this device, unless it was revoked.
fn live(me: PeerId) -> Option<FriendLink> {
    let link = local(me, |l| l.link.upgrade()).map(FriendLink)?;
    (!link.revoked()).then_some(link)
}

/// Whether a connection speaks the watch, by any of its names.
fn is_watch(alpn: &[u8]) -> bool {
    alpn == WATCH3_ALPN || alpn == WATCH2_ALPN || alpn == WATCH_ALPN
}

/// Takes a friend-link connection off a room's accept path and has it answered. `Some` hands
/// back a connection that is the room's own. The caller bounds the wait for the handshake, as it
/// does for a room connection.
pub(crate) async fn sort(me: PeerId, mut accepting: Accepting) -> Option<Accepting> {
    match accepting.alpn().await {
        Ok(alpn) if alpn == ALPN || is_watch(&alpn) => {
            let link = live(me);
            if let Some(link) = link {
                tokio::spawn(async move { link.serve(accepting).await });
            }
            None
        }
        _ => Some(accepting),
    }
}

/// A guest's whole accept path: an ask on the friend link is answered, and anything else is
/// refused. Without a friend link nothing is accepted at all, as before there was one.
pub(crate) fn answer_or_refuse(endpoint: &Endpoint, incoming: iroh::endpoint::Incoming) {
    let me = PeerId(*endpoint.id().as_bytes());
    let Some(link) = live(me) else {
        return incoming.refuse();
    };
    let Ok(evicted) = link.0.pending.lock().map(|mut p| p.take()) else {
        return incoming.refuse();
    };
    if let Ok(accepting) = incoming.accept() {
        tokio::spawn(async move {
            // A connection that is not the friend link's is dropped, which closes it.
            tokio::select! {
                _ = evicted => {}
                _ = tokio::time::timeout(SERVE_DEADLINE, sort(me, accepting)) => {}
            }
        });
    }
}

/// The friend link while the lobby is open: an endpoint of its own that answers friends and asks
/// each friend's device every [`POLL_EVERY`], unless it holds a watch on it. Close it before a room
/// binds this device's key.
pub struct Lobby {
    link: FriendLink,
    endpoint: Endpoint,
    seen: watch::Receiver<Vec<Seen>>,
    tasks: [JoinHandle<()>; 2],
}

impl Lobby {
    pub async fn open(link: FriendLink, secret: SecretKey, relays: Relays) -> Result<Lobby> {
        ensure!(
            *secret.public().as_bytes() == link.0.device.0,
            "the pass belongs to another device"
        );
        let endpoint = net::bind_friend_link(secret, relays)
            .await
            .context("bind the friend link")?;
        let (seen_tx, seen) = watch::channel(Vec::new());
        let tasks = [
            tokio::spawn(accept(endpoint.clone(), link.clone())),
            tokio::spawn(poll(endpoint.clone(), Arc::downgrade(&link.0), seen_tx)),
        ];
        Ok(Lobby {
            link,
            endpoint,
            seen,
            tasks,
        })
    }

    /// The friends who answer, updated as each answer or change arrives. One whose watch is lost
    /// goes within seconds, and one who is only asked with the second ask in a row they miss.
    pub fn seen(&self) -> watch::Receiver<Vec<Seen>> {
        self.seen.clone()
    }

    /// The code a member's `invite` needs, fetched from that member. As [`Room::fetch_code`], but
    /// it borrows nothing of the lobby: a lobby that closes, or a link that is revoked, ends it
    /// with `None`.
    ///
    /// [`Room::fetch_code`]: crate::Room::fetch_code
    pub fn fetch_code(
        &self,
        invite: &Pending,
    ) -> impl Future<Output = Option<MemberCode>> + Send + 'static {
        let (link, endpoint, invite) = (self.link.clone(), self.endpoint.clone(), *invite);
        async move { link.fetch_for(&endpoint, &invite).await }
    }

    /// The code to knock with at the host of the room `seen` is a guest in, fetched from that
    /// friend with no invite from them, for a person who asked to join the room the lobby shows.
    /// `None` when the friend's app gives no code, or gives one for another host than the one
    /// its answer named. The fetch borrows nothing of the lobby, so a caller need not keep the
    /// lobby from closing while it runs: a lobby that closes, or a link that is revoked, ends it
    /// with `None`.
    pub fn fetch_seen(
        &self,
        seen: &Seen,
    ) -> impl Future<Output = Option<MemberCode>> + Send + 'static {
        let (link, endpoint, seen) = (self.link.clone(), self.endpoint.clone(), *seen);
        async move { link.fetch_seen(&endpoint, &seen).await }
    }

    /// Whether a host's `invite` still stands. As [`Room::host_invite_stands`].
    ///
    /// [`Room::host_invite_stands`]: crate::Room::host_invite_stands
    pub async fn host_invite_stands(&self, invite: &Pending) -> bool {
        self.link.host_invite_stands(&self.endpoint, invite).await
    }

    /// Where a relay-less test dials this lobby.
    pub fn hint(&self) -> PeerAddr {
        crate::addr::own_hint(&self.endpoint)
    }

    /// Stops asking and answering, and frees this device's key for a room's endpoint. An ask to
    /// a friend who is away would keep a graceful close waiting for seconds, and the lobby has
    /// nothing to flush, so the wait is bounded at [`CLOSE_GRACE`]. The close then finishes in
    /// the background, and a room can bind the key meanwhile.
    pub async fn close(mut self) {
        for task in &mut self.tasks {
            task.abort();
            let _ = task.await;
        }
        let _ = tokio::time::timeout(CLOSE_GRACE, self.endpoint.close()).await;
    }
}

impl Drop for Lobby {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn accept(endpoint: Endpoint, link: FriendLink) {
    while let Some(incoming) = endpoint.accept().await {
        let Ok(accepting) = incoming.accept() else {
            continue;
        };
        let link = link.clone();
        tokio::spawn(async move { link.serve(accepting).await });
    }
}

async fn poll(endpoint: Endpoint, link: Weak<Inner>, seen: watch::Sender<Vec<Seen>>) {
    let Some((me, mut book_set)) = link.upgrade().map(|l| (l.device, l.book_set.subscribe()))
    else {
        return;
    };
    // Each friend's last answer, and the asks they have missed since.
    let mut last: HashMap<PeerId, (Heard, u32)> = HashMap::new();
    let mut watches = Watches::new(link.clone(), endpoint);
    loop {
        book_set.borrow_and_update();
        let round = |l: FriendLink| l.0.book.borrow().round(|d| last.contains_key(d));
        let Some(devices) = unrevoked(&link).map(round) else {
            return;
        };
        let in_book = |device: PeerId| devices.iter().any(|(known, _)| *known == device);
        last.retain(|device, _| in_book(*device));
        watches.retain(in_book);
        let mut waiting: VecDeque<PeerId> = devices.iter().map(|(device, _)| *device).collect();
        // Each device is dialed at most once a round, and not at all while it is watched.
        let mut dialed = HashSet::new();
        let mut asks = JoinSet::new();
        ask_more(&mut asks, &mut waiting, &mut dialed, &watches);
        // Each answer shows at once, so a friend who is here never waits on one who is not.
        let show = |last: &HashMap<PeerId, (Heard, u32)>| {
            let heard: Vec<Heard> = last.values().map(|(heard, _)| *heard).collect();
            seen.send_replace(settle(&heard, me));
        };
        // Someone the new book dropped leaves at once.
        show(&last);
        let next_round = tokio::time::sleep(POLL_EVERY);
        tokio::pin!(next_round);
        loop {
            tokio::select! {
                Some(done) = asks.join_next() => {
                    match done {
                        Ok((device, Some(reply))) => {
                            last.insert(device, (watches.take(device, reply), 0));
                        }
                        Ok((device, None)) => {
                            let gone = last.get_mut(&device).is_some_and(|(_, missed)| {
                                *missed += 1;
                                *missed > MISSES_KEPT
                            });
                            if gone {
                                last.remove(&device);
                            }
                        }
                        Err(_) => {}
                    }
                    ask_more(&mut asks, &mut waiting, &mut dialed, &watches);
                    show(&last);
                }
                (device, event) = watches.next() => {
                    match event {
                        Event::Heard(heard) => {
                            last.insert(device, (heard, 0));
                        }
                        Event::Due => {
                            // Ahead of the devices still waiting: this one answered a moment ago.
                            waiting.push_front(device);
                            ask_more(&mut asks, &mut waiting, &mut dialed, &watches);
                        }
                        Event::Gone => {
                            last.remove(&device);
                        }
                    }
                    show(&last);
                }
                // A new book starts a new round. Dropping `asks` ends the old one's.
                changed = book_set.changed() => match changed {
                    Ok(()) => break,
                    Err(_) => return,
                },
                _ = &mut next_round, if asks.is_empty() => break,
            }
        }
    }
}

/// Asks the next of a round's `waiting` devices until [`MAX_ASKING`] asks are out, so they go
/// out in the round's order. It skips a device that is watched or that this round `dialed`.
fn ask_more(
    asks: &mut JoinSet<(PeerId, Option<Reply>)>,
    waiting: &mut VecDeque<PeerId>,
    dialed: &mut HashSet<PeerId>,
    watches: &Watches,
) {
    while asks.len() < MAX_ASKING {
        let Some(device) = waiting.pop_front() else {
            return;
        };
        if watches.holds(device) || !dialed.insert(device) {
            continue;
        }
        let asked = watches.ask(device);
        asks.spawn(async move { (device, asked.await) });
    }
}

async fn read_ask(conn: &Connection) -> Option<(SendStream, RecvStream, Vec<u8>)> {
    let (send, mut recv) = conn.accept_bi().await.ok()?;
    let frame = read_frame(&mut recv).await?;
    Some((send, recv, frame))
}

async fn read_frame(recv: &mut RecvStream) -> Option<Vec<u8>> {
    let mut len = [0; 2];
    recv.read_exact(&mut len).await.ok()?;
    read_body(recv, len).await
}

/// The rest of a frame whose two bytes of length were read.
async fn read_body(recv: &mut RecvStream, len: [u8; 2]) -> Option<Vec<u8>> {
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_FRAME {
        return None;
    }
    let mut frame = vec![0; len];
    recv.read_exact(&mut frame).await.ok()?;
    Some(frame)
}

/// Writes the last frame of a stream.
async fn write_frame(send: &mut SendStream, frame: &[u8]) -> Option<()> {
    write_open(send, frame).await?;
    send.finish().ok()
}

/// Writes a frame that more may follow.
async fn write_open(send: &mut SendStream, frame: &[u8]) -> Option<()> {
    let len = u16::try_from(frame.len()).ok()?;
    send.write_all(&len.to_be_bytes()).await.ok()?;
    send.write_all(frame).await.ok()
}

fn unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

/// The clock of the invites, made and held: this process's monotonic one.
pub(crate) fn mono_ms() -> u64 {
    crate::process_start().elapsed().as_millis() as u64
}

/// Signs a pass with `service`, as the pass service would. For `mosh` and tests, which pin that
/// key themselves: no build pins a key this can sign for.
pub fn test_pass(
    service: &SecretKey,
    key: mosh_core::pass::KeyId,
    discord: u64,
    device: PeerId,
) -> Result<Pass> {
    let now = unix_ms();
    let expires = now + mosh_core::pass::PASS_LIFETIME_MS;
    let pass = Pass::sign_with(key, discord, device, now, expires, |m| {
        service.sign(m).to_bytes()
    });
    match pass {
        Ok(pass) => Ok(pass),
        Err(e) => bail!("the test pass does not parse: {e}"),
    }
}

#[cfg(test)]
mod tests;

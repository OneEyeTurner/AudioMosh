//! The friend link and the lobby behind the rail, and the webview's view of them.
//!
//! One [`Rail`] holds them. Its inputs are the stored pass and friends list, the rooms that hold
//! the lobby shut, and whether friends may walk in. Every change calls [`Rail::reconcile`], which
//! moves to what the inputs want: a link exactly while the pass checks out for this device, and
//! the lobby open exactly while there is a link and no room.

pub mod invites;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use mosh_core::friend::Seen;
use mosh_core::friends::{FriendId, Friends};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::pass::{DiscordId, Pass, ServiceKey};
use mosh_engine::{FriendBook, FriendLink, Lobby, Relays, RoomTicket, SecretKey};
use tauri::async_runtime::{JoinHandle, spawn, spawn_blocking};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::watch;

pub(crate) use view::name_of;
pub use view::{Door, FriendsView};

use crate::discord::{DiscordStore, unix_ms};

/// How long a dropped hold waits for its room's endpoint to close before it gives up on it.
const CLOSE_WAIT: Duration = Duration::from_secs(10);

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What the rail reads and tells. The app's is [`App`].
pub trait World: Send + Sync + 'static {
    /// The pass held, in date or not.
    fn pass(&self) -> Option<Pass>;
    /// The friends list. `None` while signed out or while Discord withholds it.
    fn friends(&self) -> Option<Friends>;
    /// This device's key.
    fn device(&self) -> Option<SecretKey>;
    /// Keeps a device a friend proved by asking. It vouches for nothing.
    fn note_heard(&self, discord: DiscordId, device: PeerId);
    /// Keeps whether this user muted a friend's invites.
    fn mute_invites(&self, friend: FriendId, muted: bool);
    /// A friend's picture as a `data:` URL.
    fn picture(&self, friend: FriendId) -> BoxFuture<Option<String>>;
    /// The view changed.
    fn show(&self, view: &FriendsView);

    /// Where to dial a friend's device. Empty: the device key alone finds it.
    fn hint(&self, _device: PeerId) -> PeerAddr {
        PeerAddr::default()
    }

    fn now_ms(&self) -> u64 {
        unix_ms()
    }
}

/// The app's own store, identity key and webview.
pub struct App(pub AppHandle);

impl World for App {
    fn pass(&self) -> Option<Pass> {
        self.0.try_state::<DiscordStore>()?.pass()
    }

    fn friends(&self) -> Option<Friends> {
        self.0.try_state::<DiscordStore>()?.friends()
    }

    fn device(&self) -> Option<SecretKey> {
        let path = crate::commands::identity_path(&self.0).ok()?;
        mosh_engine::load_or_create_identity(&path).ok()
    }

    fn note_heard(&self, discord: DiscordId, device: PeerId) {
        if let Some(store) = self.0.try_state::<DiscordStore>() {
            store.note_heard(discord, device);
        }
    }

    fn mute_invites(&self, friend: FriendId, muted: bool) {
        if let Some(store) = self.0.try_state::<DiscordStore>() {
            store.mute_invites(friend, muted);
        }
    }

    fn picture(&self, friend: FriendId) -> BoxFuture<Option<String>> {
        let app = self.0.clone();
        Box::pin(async move {
            app.try_state::<DiscordStore>()?
                .friend_picture(friend)
                .await
        })
    }

    fn show(&self, view: &FriendsView) {
        let _ = self.0.emit("friends", view);
    }
}

/// The friend link, the lobby and the view, for the whole run of the app. Cheap to clone.
#[derive(Clone)]
pub struct Rail(Arc<Shared>);

struct Shared {
    world: Box<dyn World>,
    /// The pass service keys a pass must be signed by, this device's and a friend's alike.
    keys: Vec<ServiceKey>,
    relays: Relays,
    /// Rooms whose endpoint is up or on its way. The lobby stays shut while there is one.
    holds: AtomicUsize,
    /// What callers that cannot wait read and write.
    now: Mutex<Now>,
    state: tokio::sync::Mutex<Held>,
    /// The friends list as last read.
    friends: watch::Sender<Friends>,
    /// Who the lobby last saw. Empty without a link.
    seen: watch::Sender<Vec<Seen>>,
    view: watch::Sender<FriendsView>,
    /// Held while a new view is kept and told, so the page hears them in the order kept.
    telling: Mutex<()>,
}

#[derive(Default)]
struct Now {
    link: watch::Sender<Option<FriendLink>>,
    /// This device, once its key has loaded.
    me: Option<PeerId>,
    walk_in: bool,
    /// The room whose word `walk_in` is. A room that hosted before it has no say any more.
    walk_in_room: u64,
    rooms: u64,
    /// The last room this member asked to join from the rail, and the ticket it asked with.
    /// Joining shuts the lobby, so a knock that timed out is sent again before the rail shows
    /// the room again.
    asked: Option<(String, RoomTicket)>,
}

/// What the rail finds for a room someone asked to join, read while the lobby is held.
enum Found {
    Ticket(Option<RoomTicket>),
    /// The code a friend in the room gives, still to be fetched.
    Fetch(BoxFuture<Option<mosh_core::friend::MemberCode>>),
    /// The open lobby shows no such room.
    Gone,
    /// The lobby is shut or has heard from nobody yet: only the room asked last has a ticket.
    Asked,
}

/// What [`Rail::reconcile`] moves, one caller at a time.
#[derive(Default)]
struct Held {
    /// This device's key, once it has loaded.
    device: Option<SecretKey>,
    linked: Option<Linked>,
    lobby: Option<Open>,
}

struct Linked {
    pass: Pass,
    link: FriendLink,
    /// What [`book_of`] made of the list last handed to the link, with the devices it learned
    /// since.
    book: FriendBook,
    learning: JoinHandle<()>,
    #[cfg(test)]
    books_handed: usize,
}

struct Open {
    lobby: Lobby,
    /// Runs [`show_lobby`]. None once it has ended.
    showing: Option<JoinHandle<()>>,
}

impl Open {
    /// Ends the task that shows what the lobby sees, and waits until it has.
    async fn stop_showing(&mut self) {
        if let Some(showing) = self.showing.take() {
            showing.abort();
            let _ = showing.await;
        }
    }
}

impl Rail {
    pub fn new(world: impl World, keys: Vec<ServiceKey>, relays: Relays) -> Rail {
        Rail(Arc::new(Shared {
            world: Box::new(world),
            keys,
            relays,
            holds: AtomicUsize::new(0),
            now: Mutex::default(),
            state: tokio::sync::Mutex::default(),
            friends: watch::Sender::default(),
            seen: watch::Sender::default(),
            view: watch::Sender::default(),
            telling: Mutex::default(),
        }))
    }

    /// The pass or the friends list may have changed: moves the rail to match, and tells the open
    /// room.
    pub fn sync(app: &AppHandle) {
        if let Some(rail) = app.try_state::<Rail>() {
            let rail = rail.inner().clone();
            spawn(async move { rail.reconcile().await });
        }
        crate::commands::apply_pass(app);
    }

    /// Moves the link, its book and the lobby to what the inputs want now.
    pub async fn reconcile(&self) {
        let mut held = self.0.state.lock().await;
        self.relink(&mut held).await;
        self.hand_book(&mut held);
        self.place_lobby(&mut held).await;
    }

    /// Shuts the lobby before a room binds this device's key, and keeps it shut until the hold
    /// drops. Returns once [`Lobby::close`] has.
    pub async fn hold(&self) -> RoomHold {
        self.0.holds.fetch_add(1, SeqCst);
        // Made before the wait, so a caller that gives up still releases it.
        let hold = RoomHold {
            rail: self.clone(),
            closed: None,
        };
        let rail = self.clone();
        // On a task of its own, so a caller that gives up never leaves the lobby half closed.
        let _ = spawn(async move { rail.reconcile().await }).await;
        hold
    }

    /// Shuts the lobby for good, as the app exits.
    pub async fn close(&self) {
        self.0.holds.fetch_add(1, SeqCst);
        self.reconcile().await;
    }

    /// The link held now.
    pub fn link(&self) -> Option<FriendLink> {
        self.now().link.borrow().clone()
    }

    /// Names the next room that will say whether friends may walk in. An older room's word, such
    /// as the "no" its follow says as it ends, then changes nothing.
    pub fn next_room(&self) -> u64 {
        let mut now = self.now();
        now.rooms += 1;
        now.rooms
    }

    /// The host's word, from the room [`Self::next_room`] named `room`, that a friend who asks
    /// would be let in. A new link starts with it.
    pub fn set_walk_in_open(&self, room: u64, open: bool) {
        let mut now = self.now();
        if room < now.walk_in_room {
            return;
        }
        now.walk_in_room = room;
        now.walk_in = open;
        if let Some(link) = &*now.link.borrow() {
            link.set_walk_in_open(open);
        }
    }

    pub fn view(&self) -> FriendsView {
        self.0.view.borrow().clone()
    }

    /// The way to the host of the room the rail shows as `key`. See [`view::door`].
    pub fn door(&self, key: &str) -> Option<Door> {
        // The friends first, as `follow_invites` borrows them: a writer that waits between two
        // borrows taken in opposite orders would hold both readers for good.
        let friends = self.0.friends.borrow();
        view::door(&self.0.seen.borrow(), &friends, key)
    }

    /// What to dial for a join of the room `key` that the person asked for: the host's key
    /// with the asking token when the host is a friend who answers, and else the code that a
    /// friend in the room gives, fetched now through the open lobby. While the lobby is shut, or
    /// has heard from nobody since it opened again, the room asked last still has its ticket, so
    /// Knock again works right after a knock timed out. A link that ended gives none, and
    /// forgets that ticket. Call it before the join takes its hold, which shuts the lobby. The
    /// fetch runs with nothing of the rail held, so it delays no sign-out, Host or Join.
    pub async fn ticket_to_ask(&self, key: &str) -> Option<RoomTicket> {
        self.link()?;
        let found = {
            let held = self.0.state.lock().await;
            // What a shut lobby last saw is stale, and one just opened has seen nobody yet.
            match (&held.lobby, self.door(key)) {
                (Some(_), Some(Door::Host(host))) => Found::Ticket(RoomTicket::asking(host)),
                (Some(open), Some(Door::Through(friend))) => {
                    Found::Fetch(Box::pin(open.lobby.fetch_seen(&friend)))
                }
                (Some(_), None) if !self.0.seen.borrow().is_empty() => Found::Gone,
                _ => Found::Asked,
            }
        };
        let ticket = match found {
            Found::Ticket(ticket) => ticket,
            Found::Fetch(code) => code.await.and_then(RoomTicket::of_member_code),
            Found::Gone => None,
            Found::Asked => {
                let asked = self.now().asked.clone();
                return asked.filter(|(room, _)| room == key).map(|a| a.1);
            }
        }?;
        // Signed out while the friend answered: the ticket is nobody's now.
        self.link()?;
        self.now().asked = Some((key.to_owned(), ticket.clone()));
        Some(ticket)
    }

    /// This device, once its key has loaded, which every link needs.
    fn me(&self) -> Option<PeerId> {
        self.now().me
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds a link exactly while the stored pass checks out for this device.
    async fn relink(&self, held: &mut Held) {
        let wanted = match self.0.world.pass() {
            Some(pass) => self.device(held).await.and_then(|device| {
                let now_ms = self.0.world.now_ms();
                pass.verify(&self.0.keys, &device, now_ms).ok()?;
                Some((pass, device))
            }),
            None => None,
        };
        if held.linked.as_ref().map(|l| l.pass) == wanted.map(|(pass, _)| pass) {
            return;
        }
        self.unlink(held).await;
        let Some((pass, device)) = wanted else { return };
        let Ok(link) = FriendLink::new(self.0.keys.clone(), pass, device) else {
            return;
        };
        {
            let now = self.now();
            link.set_walk_in_open(now.walk_in);
            now.link.send_replace(Some(link.clone()));
        }
        let learning = spawn(learn(Arc::downgrade(&self.0), link.learned()));
        held.linked = Some(Linked {
            pass,
            link,
            book: FriendBook::default(),
            learning,
            #[cfg(test)]
            books_handed: 0,
        });
    }

    async fn unlink(&self, held: &mut Held) {
        // Before the wait for the lobby to close: a signed-out app answers nobody and shows
        // no rail from this moment.
        {
            let mut now = self.now();
            now.link.send_if_modified(|link| link.take().is_some());
            // A ticket asked with under this account is not the next one's to use.
            now.asked = None;
        }
        if let Some(linked) = held.linked.take() {
            linked.link.revoke();
            linked.learning.abort();
            // Before the rail goes off, so nothing shows this link's friends after it has.
            if let Some(open) = &mut held.lobby {
                open.stop_showing().await;
            }
            self.0.seen.send_replace(Vec::new());
            self.0.show(FriendsView::Off);
        }
        close_lobby(held).await;
    }

    async fn device(&self, held: &mut Held) -> Option<PeerId> {
        if held.device.is_none() {
            let shared = self.0.clone();
            held.device = spawn_blocking(move || shared.world.device())
                .await
                .ok()
                .flatten();
        }
        let key = held.device.as_ref()?;
        let me = PeerId(*key.public().as_bytes());
        self.now().me = Some(me);
        Some(me)
    }

    /// Gives the link the friends list when it says something new: a new book starts a round of
    /// asks. Nothing here is saved, so a list that did not load forgets nobody.
    fn hand_book(&self, held: &mut Held) {
        let Some(linked) = &mut held.linked else {
            return;
        };
        let friends = self.0.world.friends().unwrap_or_default();
        let book = book_of(&friends, &*self.0.world);
        if linked.book != book {
            linked.link.set_book(book.clone());
            linked.book = book;
            #[cfg(test)]
            {
                linked.books_handed += 1;
            }
        }
        self.0
            .friends
            .send_if_modified(|held| replace(held, friends));
    }

    /// Keeps the lobby open exactly while there is a link and no room.
    async fn place_lobby(&self, held: &mut Held) {
        let open = held.linked.is_some() && self.0.holds.load(SeqCst) == 0;
        if !open {
            close_lobby(held).await;
        } else if held.lobby.is_none() {
            self.open_lobby(held).await;
        }
        if held.linked.is_none() {
            self.0.show(FriendsView::Off);
        }
    }

    async fn open_lobby(&self, held: &mut Held) {
        let (Some(linked), Some(key)) = (&held.linked, &held.device) else {
            return;
        };
        match Lobby::open(linked.link.clone(), key.clone(), self.0.relays).await {
            Ok(lobby) => {
                self.0.seen.send_replace(Vec::new());
                let showing = spawn(show_lobby(Arc::downgrade(&self.0), lobby.seen()));
                held.lobby = Some(Open {
                    lobby,
                    showing: Some(showing),
                });
            }
            // The error can name an address. The next reconcile tries again.
            Err(_) => eprintln!("friends: the lobby did not open"),
        }
    }
}

/// Stops the lobby and closes its endpoint, as [`Lobby::close`] does.
async fn close_lobby(held: &mut Held) {
    let Some(mut open) = held.lobby.take() else {
        return;
    };
    open.stop_showing().await;
    open.lobby.close().await;
}

impl Shared {
    fn show(&self, view: FriendsView) {
        let _telling = self.telling.lock().unwrap_or_else(PoisonError::into_inner);
        if self
            .view
            .send_if_modified(|held| replace(held, view.clone()))
        {
            self.world.show(&view);
        }
    }
}

fn replace<T: PartialEq>(held: &mut T, new: T) -> bool {
    let changed = *held != new;
    if changed {
        *held = new;
    }
    changed
}

/// The book for `friends`: every friend, at each device kept for them, in the order of
/// [`FriendBook::note_friend`], so a full book keeps the vouched over the listed and the heard.
fn book_of(friends: &Friends, world: &dyn World) -> FriendBook {
    let mut book = FriendBook::default();
    for friend in friends.iter() {
        book.note_friend(friend, |device| world.hint(device));
    }
    book
}

/// Keeps each device the link learns from a friend's ask. It hands the link no new book, so a
/// friend cannot make this app ask faster.
async fn learn(rail: Weak<Shared>, mut learned: broadcast::Receiver<(DiscordId, PeerId)>) {
    loop {
        let (discord, device) = match learned.recv().await {
            Ok(one) => one,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let Some(rail) = rail.upgrade() else { return };
        // With the state held, so no reconcile reads the list between the save and the book.
        let mut held = rail.state.lock().await;
        let mut friends = rail.world.friends().unwrap_or_default();
        rail.world.note_heard(discord, device);
        if let Some(linked) = &mut held.linked {
            // A book handed over since the link learned the device may lack it.
            linked.link.keep(discord, device, rail.world.hint(device));
            // The remembered book becomes what the list reads as with the device in it, so the
            // device alone starts no round of asks. A change not yet handed over still differs.
            if linked.book == book_of(&friends, &*rail.world) {
                friends.note_heard(discord, device);
                linked.book = book_of(&friends, &*rail.world);
            }
        }
    }
}

/// Shows what an open lobby sees, and loads each face's picture, one at a time. A picture is
/// asked for once while the lobby is open.
async fn show_lobby(rail: Weak<Shared>, mut seen: watch::Receiver<Vec<Seen>>) {
    let Some(mut friends) = rail.upgrade().map(|r| r.friends.subscribe()) else {
        return;
    };
    let mut pictures: HashMap<DiscordId, String> = HashMap::new();
    let mut asked: HashSet<DiscordId> = HashSet::new();
    let mut loading: Option<(DiscordId, BoxFuture<Option<String>>)> = None;
    loop {
        {
            let Some(rail) = rail.upgrade() else { return };
            let now = seen.borrow_and_update().clone();
            let list = friends.borrow_and_update().clone();
            if loading.is_none() {
                let next = now.iter().find_map(|s| {
                    let friend = list.get(s.discord)?;
                    let due = !asked.contains(&s.discord) && friend.avatar.is_some();
                    due.then_some((s.discord, friend.id))
                });
                loading = next.map(|(discord, id)| (discord, rail.world.picture(id)));
                asked.extend(next.map(|(discord, _)| discord));
            }
            rail.seen.send_replace(now.clone());
            rail.show(view::view(&now, &list, &pictures));
        }
        tokio::select! {
            changed = seen.changed() => if changed.is_err() { return },
            changed = friends.changed() => if changed.is_err() { return },
            picture = async { loading.as_mut()?.1.as_mut().await }, if loading.is_some() => {
                if let Some((id, _)) = loading.take()
                    && let Some(url) = picture
                {
                    pictures.insert(id, url);
                }
            }
        }
    }
}

/// Keeps the lobby shut: a room binds this device's key. Drop it once the room has closed.
pub struct RoomHold {
    rail: Rail,
    /// The room's endpoint, once there is one. The lobby waits until it has closed.
    closed: Option<BoxFuture<()>>,
}

impl RoomHold {
    /// Holds on, after the drop, until `closed` says the room's endpoint has closed.
    pub fn until(&mut self, closed: impl Future<Output = ()> + Send + 'static) {
        self.closed = Some(Box::pin(closed));
    }
}

impl Drop for RoomHold {
    fn drop(&mut self) {
        let rail = self.rail.clone();
        let closed = self.closed.take();
        spawn(async move {
            if let Some(closed) = closed {
                let _ = tokio::time::timeout(CLOSE_WAIT, closed).await;
            }
            rail.0.holds.fetch_sub(1, SeqCst);
            rail.reconcile().await;
        });
    }
}

#[tauri::command]
pub fn friends_view(rail: State<'_, Rail>) -> FriendsView {
    rail.view()
}

//! Discord Rich Presence: a member's Discord profile shows that they are moshing with friends, as
//! host or listener, live or queue, and how full the room is. Opt-in, off by default. A host can
//! also let people on Discord ask to join (`offer`), and share that offer with its members, whose
//! profiles then show it too.
//!
//! One task talks to Discord, off the audio threads and the commands. It reconnects when Discord
//! starts or restarts, keeps updates to one per [`Timing::gap`], and gives up silently while
//! Discord is not running. Nothing here can block, slow or fail the room.

mod activity;
mod ipc;
pub mod offer;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::sync::Arc;

use mosh_core::ids::MemberIdx;
use mosh_core::room::RoomState;
use mosh_engine::{Room, RoomTicket, Session};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};

use activity::{Activity, InRoom, JoinCode};
use ipc::{Conn, Event, Failure};
use offer::{Offers, Step};

use crate::discord::DiscordStore;
use crate::settings::SettingsStore;

/// The AudioMosh application id from the Discord Developer Portal. It is a public client id, not
/// a secret. A build whose id is not a snowflake hides the setting and never starts presence.
/// `docs/discord.md` says how to get the id.
pub const DISCORD_APP_ID: &str = "1579251998383939636";

/// Whether this build can show presence at all.
pub fn available() -> bool {
    activity::is_app_id(DISCORD_APP_ID)
}

/// How often the task may act.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// The least time between two activity updates. Discord allows 5 per 20 s.
    pub gap: Duration,
    /// How long to wait after Discord could not be reached before trying again.
    pub retry: Duration,
    /// How long one connection attempt or one command may take.
    pub op: Duration,
    /// How long to wait for Discord's join code after Discord opened the app to join a friend.
    pub listen: Duration,
}

pub const TIMING: Timing = Timing {
    gap: Duration::from_secs(15),
    retry: Duration::from_secs(20),
    op: Duration::from_secs(5),
    listen: Duration::from_secs(60),
};

/// How often a host's Discord invite is replaced, and how long to wait after the room would not
/// make one (as when the host already has the most live links), on the follower's clock.
#[derive(Clone, Copy, Debug)]
pub struct Offering {
    pub rotate_ms: u64,
    pub retry_ms: u64,
}

pub const OFFERING: Offering = Offering {
    rotate_ms: offer::ROTATE_MS,
    retry_ms: 30_000,
};

#[derive(Clone, Debug, Default)]
struct Inputs {
    enabled: bool,
    /// Whether this member's profile gets the Join button.
    ask: bool,
    /// Whether this member, while it hosts, shares its join code with its members.
    members: bool,
    room: Option<InRoom>,
    /// When Discord last opened the app to join a friend. The task waits for the join code for
    /// [`Timing::listen`] from then.
    listen: Option<Instant>,
    /// Grows each time the offer of a join code turns on, so a follower that missed a quick off
    /// and on still starts afresh.
    offer_gen: u64,
    closing: bool,
}

impl Inputs {
    /// Whether a host offers people on Discord a join code: both settings are on.
    fn offering(&self) -> bool {
        self.enabled && self.ask
    }

    /// Applies `change`, and counts the offer turning on. True when anything changed.
    fn set(&mut self, change: impl FnOnce(&mut Self) -> bool) -> bool {
        let before = self.offering();
        let changed = change(self);
        if !before && self.offering() {
            self.offer_gen = self.offer_gen.wrapping_add(1);
        }
        changed
    }
}

/// Join codes Discord handed over, kept while the app is busy. More are dropped.
const MAX_JOINS: usize = 4;

/// The app's handle on the presence task, kept in Tauri's state.
pub struct Presence {
    tx: watch::Sender<Inputs>,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Join codes from Discord, each a friend's room the user chose to join.
    joins: Mutex<Option<mpsc::Receiver<RoomTicket>>>,
    join_refused: watch::Receiver<bool>,
    /// Held by [`sync`], so an older read never lands after a newer one.
    syncing: Mutex<()>,
}

impl Presence {
    /// Starts the task, unless this build has no application id.
    pub fn start() -> Self {
        let app_id = available().then(|| DISCORD_APP_ID.to_owned());
        Self::start_with(app_id, ipc::discord_addrs, TIMING)
    }

    fn start_with(
        app_id: Option<String>,
        addrs: impl Fn() -> Vec<PathBuf> + Send + 'static,
        timing: Timing,
    ) -> Self {
        let (tx, rx) = watch::channel(Inputs::default());
        let (join_tx, joins) = mpsc::channel(MAX_JOINS);
        let (refused_tx, join_refused) = watch::channel(false);
        let task = app_id
            .map(|id| tauri::async_runtime::spawn(run(id, addrs, rx, timing, join_tx, refused_tx)));
        Self {
            tx,
            task: Mutex::new(task),
            joins: Mutex::new(Some(joins)),
            join_refused,
            syncing: Mutex::new(()),
        }
    }

    /// The user's setting, "Show AudioMosh on my Discord profile".
    pub fn set_enabled(&self, on: bool) {
        self.tx
            .send_if_modified(|i| i.set(|i| std::mem::replace(&mut i.enabled, on) != on));
    }

    /// Whether this member's profile gets the Join button (`Settings::join_button`).
    pub fn set_ask(&self, on: bool) {
        self.tx
            .send_if_modified(|i| i.set(|i| std::mem::replace(&mut i.ask, on) != on));
    }

    /// Whether this member, while it hosts, shares its join code with its members
    /// (`Settings::join_members`).
    pub fn set_members(&self, on: bool) {
        self.tx
            .send_if_modified(|i| std::mem::replace(&mut i.members, on) != on);
    }

    /// Discord opened the app to join a friend's room. The task connects, even outside a room
    /// and with presence off, and waits for the friend's join code for [`Timing::listen`].
    pub fn listen(&self) {
        self.tx.send_modify(|i| i.listen = Some(Instant::now()));
    }

    /// The join codes Discord hands over, once: the app forwards them to its invite inbox.
    pub fn joins(&self) -> Option<mpsc::Receiver<RoomTicket>> {
        self.joins.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Whether Discord refused the Join button: true from the refusal until Discord takes a join
    /// code, the offer stops or the room ends.
    pub fn join_refused(&self) -> watch::Receiver<bool> {
        self.join_refused.clone()
    }

    /// This member entered a room. The presence follows it until the guard drops.
    pub fn enter(&self, me: MemberIdx, room: &RoomState) -> RoomGuard {
        // Random per room session, so it says nothing about the room or its ticket.
        let party: u128 = rand::random();
        let joined_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let room = InRoom::new(party, joined_ms, me, room);
        self.tx.send_modify(|i| i.room = Some(room));
        RoomGuard {
            tx: self.tx.clone(),
            party,
        }
    }

    /// Clears the presence and stops the task, for the app's exit. Discord also clears it when
    /// the app's connection closes, so a caller may stop waiting at any time.
    pub async fn close(&self) {
        self.tx.send_modify(|i| i.closing = true);
        let task = self.task.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}

/// Ties the presence to one room session. Dropping it, as leaving or losing the room does,
/// clears the room from the presence, unless a newer room has replaced it.
pub struct RoomGuard {
    tx: watch::Sender<Inputs>,
    party: u128,
}

impl RoomGuard {
    /// Takes the role, the head count and the mode from a new snapshot of this room, where this
    /// member is `me`.
    pub fn follow(&self, me: MemberIdx, room: &RoomState) {
        self.tx.send_if_modified(|i| match &mut i.room {
            Some(r) if r.party() == self.party => r.follow(me, room),
            _ => false,
        });
    }

    /// Sets the join code this member shows while it hosts, or takes it away with `None`.
    pub fn set_join(&self, code: Option<String>) {
        self.tx.send_if_modified(|i| match &mut i.room {
            Some(r) if r.party() == self.party => r.set_join(code),
            _ => false,
        });
    }

    /// Sets the join code the host shares, which this member shows while it is a guest, or takes
    /// it away with `None`.
    pub fn set_host_join(&self, code: Option<String>) {
        self.tx.send_if_modified(|i| match &mut i.room {
            Some(r) if r.party() == self.party => r.set_host_join(code),
            _ => false,
        });
    }
}

impl Drop for RoomGuard {
    fn drop(&mut self) {
        self.tx.send_if_modified(|i| {
            let mine = i.room.as_ref().is_some_and(|r| r.party() == self.party);
            if mine {
                i.room = None;
            }
            mine
        });
    }
}

/// Follows one room session: its head count and mode reach the presence until the room ends,
/// and so does a join code: the one of its own Discord invite while this member hosts with the Join
/// button on, and its host's while it is a guest. As host it sends its members the code while it
/// shares it, and replaces the code at once when it stops sharing or kicks a member. Leaving
/// aborts this task, and the guard it holds clears the room, and with it the code, from the
/// presence.
pub fn follow(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    tauri::async_runtime::spawn(async move {
        let Some(presence) = app.try_state::<Presence>() else {
            return;
        };
        follow_room(session.room(), &presence, OFFERING).await;
    })
}

async fn follow_room(room: &Room, presence: &Presence, offering: Offering) {
    let mut state = room.state();
    let guard = presence.enter(room.me(), &state.borrow_and_update());
    let mut inputs = presence.tx.subscribe();
    let mut gate = room.gate_watch();
    let mut host_code = room.profile_join();
    let start = Instant::now();
    let now_ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut offers = Offers::default();
    let mut seen_gen = inputs.borrow().offer_gen;
    let mut retry_at: Option<Instant> = None;
    // The code of the invite `offers` shows, as members get it.
    let mut own_code: Option<String> = None;
    let mut was_sharing = false;
    let mut seen_kicks = gate.borrow().kicks;
    loop {
        let hosts_code = host_code.borrow_and_update().clone();
        guard.set_host_join(hosts_code.map(|c| c.as_str().to_owned()));
        let (offering_on, members, generation) = {
            let i = inputs.borrow_and_update();
            (i.offering(), i.members, i.offer_gen)
        };
        let (invites, knocks, kicks, hosting) = {
            let g = gate.borrow_and_update();
            (g.invites.clone(), g.knocks.clone(), g.kicks, g.hosting)
        };
        // The state names a new host before the room takes its host commands, and the gate shows
        // `hosting` only after. An invite asked for in between fails, and waits for the retry.
        let want = offering_on && hosting && room.is_host();
        let sharing = want && members;
        // Members hold the code, and taking it back does not end it. Neither a member that was
        // kicked nor any member after the host stops sharing may keep one that works. A code
        // that was never shared stays.
        if was_sharing && (!sharing || kicks > seen_kicks) {
            offers.rotate_now();
            retry_at = None;
        }
        was_sharing = sharing;
        seen_kicks = kicks;
        // Before the steps, so a code is out of the members' hands before the next is made. The
        // room sends on only a change. A guest has none to share, and the room says so.
        let shared = own_code
            .clone()
            .filter(|_| sharing && offers.live(&invites));
        let _ = room.set_profile_join(shared);
        let now = now_ms();
        let mut steps = Vec::with_capacity(2);
        // The offer went off and on again since the last look: end the old one first.
        if generation != seen_gen {
            seen_gen = generation;
            retry_at = None;
            steps.push(offers.step(false, &invites, &knocks, now, offering.rotate_ms));
        }
        // After a failed invite, wait before the next try. Stopping never waits.
        if !want || retry_at.is_none_or(|t| Instant::now() >= t) {
            retry_at = None;
            steps.push(offers.step(want, &invites, &knocks, now, offering.rotate_ms));
        }
        let mut wake = None;
        for step in steps {
            match step {
                Step::Withdraw(ids) => {
                    own_code = None;
                    guard.set_join(None);
                    for id in ids {
                        // Only fails once this member no longer hosts, and the invite died then.
                        let _ = room.revoke_invite(id);
                    }
                }
                Step::Retire(ids) => {
                    // Not revoked: the friends let in through an old code still get back in.
                    for id in ids {
                        let _ = room.retire_invite(id);
                    }
                }
                Step::Mint => {
                    match room
                        .invite(offer::POLICY, Some(offer::DISCORD_LABEL.into()))
                        .await
                    {
                        Ok((id, ticket)) => {
                            offers.minted(id, now);
                            own_code = Some(ticket.join_code());
                            guard.set_join(own_code.clone());
                            // The host answers before it publishes the gate. Until the gate lists
                            // the new invite, the rules would think it gone and make another.
                            let listed = gate.wait_for(|g| g.invites.iter().any(|i| i.id == id));
                            let _ = timeout(Duration::from_secs(2), listed).await;
                            wake = Some(Instant::now());
                        }
                        // A code already shown keeps working until its invite expires, and goes
                        // once it does. One that had to go now goes now, and the place it leaves
                        // in the gate may be the one a fresh invite needs, so that one is asked
                        // for as soon as the gate shows it gone.
                        Err(_) => match offers.mint_failed() {
                            Some(id) => {
                                guard.set_join(None);
                                let _ = room.retire_invite(id);
                            }
                            None => {
                                if !offers.live(&invites) {
                                    guard.set_join(None);
                                }
                                retry_at =
                                    Some(Instant::now() + Duration::from_millis(offering.retry_ms))
                            }
                        },
                    }
                }
                Step::Wait(at) => {
                    let at = at.map(|ms| start + Duration::from_millis(ms));
                    wake = wake.or(at);
                }
            }
        }
        tokio::select! {
            changed = state.changed() => match changed {
                // The room stores a new index before the snapshot that names it.
                Ok(()) => guard.follow(room.me(), &state.borrow_and_update()),
                Err(_) => break,
            },
            changed = inputs.changed() => if changed.is_err() { break },
            changed = gate.changed() => if changed.is_err() { break },
            changed = host_code.changed() => if changed.is_err() { break },
            () = sleep_until_some(wake.or(retry_at)) => {}
        }
    }
}

/// Hands presence "Show AudioMosh on my Discord profile", whether to offer the Join button
/// ([`Settings::join_button`]) and whether to share it with the members of a room this member
/// hosts ([`Settings::join_members`]). Call it at start, on every save and whenever the account may
/// have changed.
pub fn sync(app: &AppHandle) {
    let (Some(p), Some(settings)) = (
        app.try_state::<Presence>(),
        app.try_state::<SettingsStore>(),
    ) else {
        return;
    };
    let _one = p.syncing.lock().unwrap_or_else(|e| e.into_inner());
    let signed_in = app
        .try_state::<DiscordStore>()
        .is_some_and(|store| store.signed_in());
    let s = settings.get();
    p.set_enabled(s.discord_presence);
    p.set_ask(s.join_button(signed_in));
    p.set_members(s.join_members(signed_in));
}

/// Tells the page each time [`Presence::join_refused`] changes.
pub fn setup(app: &AppHandle) {
    let mut refused = app.state::<Presence>().join_refused();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while refused.changed().await.is_ok() {
            let now = *refused.borrow_and_update();
            let _ = app.emit("discord-join-refused", now);
        }
    });
}

#[tauri::command]
pub fn discord_join_refused(presence: State<'_, Presence>) -> bool {
    *presence.join_refused.borrow()
}

/// Prints why Discord did not take an update, in debug builds only. Nothing printed here comes
/// from the room.
macro_rules! debug_note {
    ($($arg:tt)*) => {
        if cfg!(debug_assertions) {
            eprintln!("discord presence: {}", format_args!($($arg)*));
        }
    };
}

/// What this side knows about its link to Discord.
struct Discord<A> {
    app_id: String,
    addrs: A,
    t: Timing,
    conn: Option<Conn>,
    /// What Discord shows from the current connection, as far as this side knows.
    shown: Option<Activity>,
    /// The join code Discord last refused, until it takes another or there is none to offer.
    refused: Option<JoinCode>,
    /// Whether the current connection asked for friends' join requests.
    requests: bool,
    /// When the last activity went out, for Discord's rate limit.
    last_set: Option<Instant>,
    /// No connection attempt before this.
    next_try: Instant,
}

impl<A: Fn() -> Vec<PathBuf>> Discord<A> {
    fn lost(&mut self, why: &str) {
        debug_note!("{why}");
        self.conn = None;
        self.shown = None;
        self.next_try = Instant::now() + self.t.retry;
    }

    /// Runs one command on the connection, within [`Timing::op`]. A refusal leaves the connection
    /// up; anything else drops it.
    async fn call<F>(&mut self, what: &str, f: F) -> Result<(), ()>
    where
        F: AsyncFnOnce(&mut Conn) -> Result<(), Failure>,
    {
        let Some(conn) = self.conn.as_mut() else {
            return Err(());
        };
        match timeout(self.t.op, f(conn)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(Failure::Refused(why))) => {
                debug_note!("Discord refused {what}: {why}");
                Err(())
            }
            Ok(Err(Failure::Lost(why))) => {
                self.lost(&why);
                Err(())
            }
            Err(_) => {
                self.lost("Discord did not answer in time");
                Err(())
            }
        }
    }

    /// Moves Discord one step toward `want`: at most one connection attempt and one update.
    /// A join code Discord refused is left out. `listen` keeps a connection up even with nothing
    /// to show, to hear a join code. Returns when to take the next step, if one is waiting for
    /// time to pass.
    async fn step(&mut self, want: Option<&Activity>, listen: bool) -> Option<Instant> {
        let code = want.and_then(Activity::join);
        if code.is_none() {
            self.refused = None;
        }
        let plain = want
            .filter(|_| code.is_some() && code == self.refused.as_ref())
            .map(Activity::without_join);
        let want = plain.as_ref().or(want);
        if want.is_none() && !listen {
            self.clear().await;
            return None;
        }
        if self.conn.is_none() {
            if Instant::now() < self.next_try {
                return Some(self.next_try);
            }
            match ipc::connect(&(self.addrs)(), &self.app_id, self.t.op).await {
                Ok(c) => {
                    self.conn = Some(c);
                    self.requests = false;
                    // First, so a Join clicked while the app runs reaches it.
                    let joins = self.call("the join subscription", async |c: &mut Conn| {
                        c.subscribe(ipc::ACTIVITY_JOIN).await
                    });
                    if joins.await.is_err() && self.conn.is_none() {
                        return Some(self.next_try);
                    }
                }
                // No Discord is the usual case. Stay quiet and try again later.
                Err(_) => {
                    self.next_try = Instant::now() + self.t.retry;
                    return Some(self.next_try);
                }
            }
        }
        let Some(want) = want else {
            // Listening only: show nothing, at once.
            if self.shown.take().is_some() {
                let _ = self
                    .call("the clear", async |c: &mut Conn| c.set_activity(None).await)
                    .await;
            }
            return self.conn.is_none().then_some(self.next_try);
        };
        if self.shown.as_ref() == Some(want) {
            return None;
        }
        let now = Instant::now();
        if let Some(due) = self.last_set.map(|t| t + self.t.gap).filter(|d| *d > now) {
            // A join code taken away or replaced cannot wait out the gap: the old one admits no
            // one new, so Discord would hand friends a dead code. Hanging up clears the profile
            // at once, and the next connection shows the rest once the gap has passed.
            let old = self.shown.as_ref().and_then(|s| s.join());
            if old.is_some() && want.join() != old {
                debug_note!("hanging up to take the join code away");
                self.conn = None;
                self.shown = None;
                self.next_try = now;
                return Some(now);
            }
            return Some(due);
        }
        self.last_set = Some(now);
        let sent = self
            .call("the activity", async |c: &mut Conn| {
                c.set_activity(Some(want)).await
            })
            .await;
        if self.conn.is_none() {
            return Some(self.next_try);
        }
        if sent.is_err() {
            let old = self.shown.as_ref().and_then(|s| s.join());
            match want.join() {
                // Discord took this code before and still shows it: the refusal is not the
                // code's doing, so the Join button stays.
                Some(code) if old == Some(code) => {}
                // Discord still shows what it did before. The next step goes without the code.
                Some(code) => {
                    self.refused = Some(code.clone());
                    return Some(now);
                }
                // Discord still shows the old code, which admits no one new. Keep it as shown, so
                // the next step hangs up to take it away, as for a change inside the gap.
                None if old.is_some() => return Some(now),
                None => {}
            }
        }
        // Without a code, sending a refused activity again would be refused again. The next
        // change tries anew.
        self.shown = Some(want.clone());
        if sent.is_ok() && want.join().is_some() {
            self.refused = None;
            if !self.requests {
                self.requests = self
                    .call("the join request subscription", async |c: &mut Conn| {
                        c.subscribe(ipc::ACTIVITY_JOIN_REQUEST).await
                    })
                    .await
                    .is_ok();
            }
        }
        self.conn.is_none().then_some(self.next_try)
    }

    /// Clears what Discord shows and hangs up. Discord would also clear it on the hang-up alone.
    async fn clear(&mut self) {
        if let Some(mut c) = self.conn.take()
            && self.shown.take().is_some()
        {
            let _ = timeout(self.t.op, c.set_activity(None)).await;
        }
    }

    /// The next frame from Discord, or never while there is no connection.
    async fn next_frame(&mut self) -> Result<ipc::Frame, Failure> {
        match &mut self.conn {
            Some(c) => c.next_frame().await,
            None => std::future::pending().await,
        }
    }

    async fn on_frame(&mut self, f: Result<ipc::Frame, Failure>) {
        let Some(c) = &mut self.conn else { return };
        let answered = match f {
            Ok(f) => timeout(self.t.op, c.idle(f)).await.unwrap_or_else(|_| {
                Err(Failure::Lost("Discord did not take a reply in time".into()))
            }),
            Err(e) => Err(e),
        };
        if let Err(Failure::Lost(why) | Failure::Refused(why)) = answered {
            // Discord quit or restarted. Show the activity again once it is back.
            self.lost(&why);
        }
    }

    /// Handles the events Discord sent: a join code goes to the app's inbox, and a friend who
    /// asks to join is let through to the host's door while Discord shows a join code, else
    /// turned away. True when a join code arrived.
    async fn on_events(&mut self, joins: &mpsc::Sender<RoomTicket>) -> bool {
        let mut joined = false;
        while let Some(e) = self.conn.as_mut().and_then(Conn::take_event) {
            match e {
                Event::Join(ticket) => {
                    // A full queue drops it: the user clicked Join more often than the app reads.
                    let _ = joins.try_send(ticket);
                    joined = true;
                }
                Event::JoinRequest(user) => {
                    let yes = self.shown.as_ref().is_some_and(|a| a.join().is_some());
                    let _ = self
                        .call("the answer", async |c: &mut Conn| {
                            c.answer(&user, yes).await
                        })
                        .await;
                }
            }
        }
        joined
    }
}

async fn sleep_until_some(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// The presence task. It ends when [`Presence::close`] asks, or when the handle is gone.
async fn run(
    app_id: String,
    addrs: impl Fn() -> Vec<PathBuf>,
    mut rx: watch::Receiver<Inputs>,
    t: Timing,
    joins: mpsc::Sender<RoomTicket>,
    join_refused: watch::Sender<bool>,
) {
    let mut d = Discord {
        app_id,
        addrs,
        t,
        conn: None,
        shown: None,
        refused: None,
        requests: false,
        last_set: None,
        next_try: Instant::now(),
    };
    // The listen request that a join code already answered.
    let mut heard: Option<Instant> = None;
    loop {
        let (want, asked, closing) = {
            let i = rx.borrow_and_update();
            let want = activity::activity(i.enabled, i.ask, i.room.as_ref());
            (want, i.listen, i.closing)
        };
        if closing {
            break;
        }
        let until = asked
            .filter(|at| Some(*at) != heard)
            .map(|at| at + t.listen)
            .filter(|end| Instant::now() < *end);
        let mut wake = d.step(want.as_ref(), until.is_some()).await;
        join_refused.send_if_modified(|was| {
            let now = d.refused.is_some();
            std::mem::replace(was, now) != now
        });
        if d.on_events(&joins).await {
            heard = asked;
            wake = Some(Instant::now());
        }
        let wake = match (wake, until) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { break },
            f = d.next_frame() => {
                d.on_frame(f).await;
                if d.on_events(&joins).await {
                    heard = asked;
                }
            }
            () = sleep_until_some(wake) => {}
        }
    }
    d.clear().await;
}

#[cfg(test)]
mod tests {
    use super::ipc::fake::{Peer, Server, addr};
    use super::*;
    use mosh_core::ids::{PeerAddr, PeerId};
    use mosh_core::room::{Intent, ModeKind, apply, join};

    /// The first member to join hosts.
    const HOST: MemberIdx = MemberIdx(0);
    use serde_json::Value;

    const APP: &str = "1234567890123456789";
    /// Short enough for tests. The gap is long enough that a stalled runner still makes the
    /// three snapshot changes in the debounce test inside one gap.
    const FAST: Timing = Timing {
        gap: Duration::from_secs(1),
        retry: Duration::from_millis(50),
        op: Duration::from_secs(5),
        listen: Duration::from_secs(3),
    };
    /// For a Discord that stops answering.
    const IMPATIENT: Timing = Timing {
        op: Duration::from_millis(300),
        ..FAST
    };

    fn start(at: PathBuf, timing: Timing) -> Presence {
        Presence::start_with(Some(APP.into()), move || vec![at.clone()], timing)
    }

    fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(
                &mut s,
                PeerId([i + 1; 32]),
                format!("member{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        s
    }

    /// A connection that finished the handshake and the subscription to join codes, which
    /// every connection makes first.
    async fn connected(server: &mut Server) -> Peer {
        let mut p = server.accept().await;
        p.handshake().await;
        let sub = p.command().await;
        assert_eq!(sub["cmd"], "SUBSCRIBE");
        assert_eq!(sub["evt"], ipc::ACTIVITY_JOIN);
        p
    }

    /// A join code for a made-up host.
    fn code(n: u8) -> (String, RoomTicket) {
        let ticket = RoomTicket {
            addr: mosh_engine::SecretKey::from_bytes(&[n; 32]).public().into(),
            invite: mosh_core::invite::InviteToken([n; 16]),
        };
        (ticket.join_code(), ticket)
    }

    /// Closes as the app's exit does, and checks that Discord saw the activity cleared.
    async fn close_with(p: &Presence, peer: &mut Peer) {
        let ((), cleared) = tokio::join!(p.close(), peer.activity());
        assert_eq!(cleared, Value::Null);
        assert!(p.task.lock().unwrap().is_none());
        assert_eq!(peer.read().await, None);
    }

    fn size(a: &Value) -> Value {
        a["party"]["size"].clone()
    }

    #[tokio::test]
    async fn it_shows_the_room_follows_it_and_clears_when_turned_off() {
        let mut server = Server::bind(addr("follow"));
        let p = start(server.addr(), FAST);
        p.set_enabled(true);
        let guard = p.enter(HOST, &room(2));
        let mut peer = connected(&mut server).await;
        let first = peer.activity().await;
        let first_at = Instant::now();
        assert_eq!(size(&first), serde_json::json!([2, 16]));
        assert_eq!(first["state"], "Hosting · Live");
        // Three changes inside one gap go out as one update, the newest.
        guard.follow(HOST, &room(3));
        guard.follow(HOST, &room(4));
        let mut queue = room(4);
        apply(&mut queue, HOST, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        guard.follow(HOST, &queue);
        let next = peer.activity().await;
        // Without the gap it would come within milliseconds.
        assert!(
            first_at.elapsed() >= FAST.gap / 2,
            "{:?}",
            first_at.elapsed()
        );
        assert_eq!(size(&next), serde_json::json!([4, 16]));
        assert_eq!(next["state"], "Hosting · Queue");
        assert_eq!(next["timestamps"], first["timestamps"]);
        assert_eq!(next["party"]["id"], first["party"]["id"]);
        // Off clears at once, without waiting out the gap, and hangs up.
        p.set_enabled(false);
        assert_eq!(peer.activity().await, Value::Null);
        assert_eq!(peer.read().await, None);
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn leaving_the_room_clears_it() {
        let mut server = Server::bind(addr("leave"));
        let p = start(server.addr(), FAST);
        p.set_enabled(true);
        let guard = p.enter(MemberIdx(1), &room(2));
        let mut peer = connected(&mut server).await;
        assert_eq!(peer.activity().await["state"], "Listening · Live");
        drop(guard);
        assert_eq!(peer.activity().await, Value::Null);
        assert_eq!(peer.read().await, None);
        p.close().await;
    }

    #[tokio::test]
    async fn an_old_rooms_guard_does_not_clear_a_new_room() {
        let mut server = Server::bind(addr("rooms"));
        let p = start(server.addr(), FAST);
        // The setting goes on last, so the task never sees the old room.
        let old = p.enter(HOST, &room(2));
        let new = p.enter(HOST, &room(5));
        drop(old);
        assert!(p.tx.borrow().room.is_some(), "the new room was cleared");
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        assert_eq!(size(&peer.activity().await), serde_json::json!([5, 16]));
        drop(new);
        assert_eq!(peer.activity().await, Value::Null);
        p.close().await;
    }

    #[tokio::test]
    async fn it_shows_the_activity_again_after_discord_restarts() {
        let mut server = Server::bind(addr("restart"));
        let p = start(server.addr(), FAST);
        p.set_enabled(true);
        let _guard = p.enter(HOST, &room(3));
        let mut peer = connected(&mut server).await;
        let before = peer.activity().await;
        drop(peer);
        let mut again = connected(&mut server).await;
        assert_eq!(again.activity().await, before);
        close_with(&p, &mut again).await;
    }

    #[tokio::test]
    async fn it_waits_for_discord_to_start() {
        let at = addr("late");
        let p = start(at.clone(), FAST);
        p.set_enabled(true);
        let _guard = p.enter(HOST, &room(2));
        // A few failed tries pass first, and nothing breaks.
        tokio::time::sleep(FAST.retry * 4).await;
        let mut server = Server::bind(at);
        let mut peer = connected(&mut server).await;
        assert_eq!(size(&peer.activity().await), serde_json::json!([2, 16]));
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn nothing_connects_while_the_setting_is_off() {
        let mut server = Server::bind(addr("off"));
        let p = start(server.addr(), FAST);
        let _guard = p.enter(HOST, &room(2));
        assert!(server.try_accept(FAST.gap).await.is_none());
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        assert_eq!(size(&peer.activity().await), serde_json::json!([2, 16]));
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn closing_clears_and_ends_the_task() {
        let mut server = Server::bind(addr("close"));
        let p = start(server.addr(), FAST);
        p.set_enabled(true);
        let _guard = p.enter(HOST, &room(2));
        let mut peer = connected(&mut server).await;
        peer.activity().await;
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn a_refused_activity_is_not_sent_again_until_it_changes() {
        let mut server = Server::bind(addr("refuse"));
        let p = start(server.addr(), FAST);
        p.set_enabled(true);
        let guard = p.enter(HOST, &room(2));
        let mut peer = connected(&mut server).await;
        peer.refuse().await;
        // Not again on its own, even after the gap has passed.
        assert!(peer.try_read(FAST.gap * 2).await.is_none());
        guard.follow(HOST, &room(3));
        assert_eq!(size(&peer.activity().await), serde_json::json!([3, 16]));
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn a_discord_that_stops_answering_is_dropped_and_tried_again() {
        let mut server = Server::bind(addr("hung"));
        let p = start(server.addr(), IMPATIENT);
        p.set_enabled(true);
        let _guard = p.enter(HOST, &room(2));
        let mut hung = connected(&mut server).await;
        // The activity arrives and is never answered, so the client gives up and hangs up.
        assert!(matches!(hung.read().await, Some((1, _))));
        assert_eq!(hung.read().await, None);
        let mut peer = connected(&mut server).await;
        assert_eq!(size(&peer.activity().await), serde_json::json!([2, 16]));
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn closing_waits_for_a_hung_discord_no_longer_than_one_call() {
        let mut server = Server::bind(addr("hungclose"));
        let p = start(server.addr(), IMPATIENT);
        p.set_enabled(true);
        let _guard = p.enter(HOST, &room(2));
        let mut peer = connected(&mut server).await;
        peer.activity().await;
        // The clear is read and never answered.
        let started = Instant::now();
        let ((), clear) = tokio::join!(p.close(), peer.read());
        assert!(matches!(clear, Some((1, _))));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert!(p.task.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_host_that_lets_friends_ask_shows_its_code_and_lets_each_friend_knock() {
        let mut server = Server::bind(addr("ask"));
        let p = start(server.addr(), FAST);
        // The setting goes on last, so the first activity already carries the code.
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        let (code, _) = code(3);
        guard.set_join(Some(code.clone()));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        let shown = peer.activity().await;
        assert_eq!(shown["secrets"]["join"], code.as_str());
        assert!(shown.get("buttons").is_none());
        let sub = peer.command().await;
        assert_eq!(sub["evt"], ipc::ACTIVITY_JOIN_REQUEST);
        // A friend asks: Discord hands them the code, and they knock on the host's door.
        peer.dispatch(
            ipc::ACTIVITY_JOIN_REQUEST,
            serde_json::json!({ "user": { "id": "99" } }),
        )
        .await;
        let yes = peer.command().await;
        assert_eq!(yes["cmd"], "SEND_ACTIVITY_JOIN_INVITE");
        assert_eq!(yes["args"]["user_id"], "99");
        // Off takes the code away at once: the gap has not passed, so the app hangs up, which
        // clears the profile, and shows the room again without a code once the gap has passed.
        let off = Instant::now();
        p.set_ask(false);
        assert_eq!(peer.read().await, None);
        assert!(off.elapsed() < FAST.gap / 2, "{:?}", off.elapsed());
        let mut again = connected(&mut server).await;
        let plain = again.activity().await;
        assert!(plain.get("secrets").is_none(), "{plain}");
        assert_eq!(plain["buttons"][0]["label"], activity::BUTTON_LABEL);
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn a_fresh_code_inside_the_gap_takes_the_old_one_away_at_once() {
        let mut server = Server::bind(addr("fresh-code"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        let (old, _) = code(5);
        guard.set_join(Some(old.clone()));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        assert_eq!(peer.activity().await["secrets"]["join"], old.as_str());
        peer.command().await;
        // The old code is retired as soon as the fresh one is made, so it cannot stay shown
        // until the gap has passed: the app hangs up at once.
        let (fresh, _) = code(6);
        let changed = Instant::now();
        guard.set_join(Some(fresh.clone()));
        assert_eq!(peer.read().await, None);
        assert!(changed.elapsed() < FAST.gap / 2, "{:?}", changed.elapsed());
        let mut again = connected(&mut server).await;
        assert_eq!(again.activity().await["secrets"]["join"], fresh.as_str());
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn a_fresh_code_that_discord_refuses_takes_the_old_one_away() {
        let mut server = Server::bind(addr("refused-code"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        let (old, _) = code(7);
        guard.set_join(Some(old.clone()));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        assert_eq!(peer.activity().await["secrets"]["join"], old.as_str());
        peer.command().await;
        // Past the gap, the fresh code goes out on the same connection, and Discord refuses it.
        // The old code would stay on the profile, so the app hangs up to clear it.
        tokio::time::sleep(FAST.gap).await;
        let (fresh, _) = code(8);
        guard.set_join(Some(fresh));
        peer.refuse().await;
        assert_eq!(peer.read().await, None);
        // The next connection shows the room without a code, and does not hang up again.
        let mut again = connected(&mut server).await;
        let plain = again.activity().await;
        assert!(plain.get("secrets").is_none(), "{plain}");
        assert_eq!(plain["buttons"][0]["label"], activity::BUTTON_LABEL);
        assert!(*p.join_refused.borrow());
        assert!(again.try_read(FAST.gap * 2).await.is_none());
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn a_refused_code_leaves_the_room_and_the_get_button_on_the_profile() {
        let mut server = Server::bind(addr("refused-first"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        guard.set_join(Some(code(9).0));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        peer.refuse().await;
        let refused_at = Instant::now();
        until("the page hears of it", || *p.join_refused.borrow()).await;
        let plain = peer.activity().await;
        assert!(
            refused_at.elapsed() >= FAST.gap / 2,
            "{:?}",
            refused_at.elapsed()
        );
        assert!(plain.get("secrets").is_none(), "{plain}");
        assert_eq!(plain["buttons"][0]["label"], activity::BUTTON_LABEL);
        assert_eq!(size(&plain), serde_json::json!([2, 16]));
        assert!(*p.join_refused.borrow(), "the button is still missing");
        // The room goes on changing, and the refused code never goes out again.
        guard.follow(HOST, &room(3));
        let next = peer.activity().await;
        assert!(next.get("secrets").is_none(), "{next}");
        assert_eq!(size(&next), serde_json::json!([3, 16]));
        drop(guard);
        until("the room ended", || !*p.join_refused.borrow()).await;
        p.close().await;
    }

    #[tokio::test]
    async fn a_refused_update_keeps_a_code_discord_already_took() {
        let mut server = Server::bind(addr("refused-same"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        let (taken, _) = code(14);
        guard.set_join(Some(taken.clone()));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        assert_eq!(peer.activity().await["secrets"]["join"], taken.as_str());
        assert_eq!(peer.command().await["evt"], ipc::ACTIVITY_JOIN_REQUEST);
        // A third member joins, and Discord refuses the new head count.
        guard.follow(HOST, &room(3));
        peer.refuse().await;
        // No hang-up and nothing sent in its place: the code Discord shows still works.
        assert!(peer.try_read(FAST.gap * 2).await.is_none());
        assert!(!*p.join_refused.borrow());
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn each_fresh_code_is_tried_once_until_discord_takes_one() {
        let mut server = Server::bind(addr("refused-rotate"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        // The room shows before its first code is made.
        assert!(peer.activity().await.get("secrets").is_none());
        guard.set_join(Some(code(10).0));
        peer.refuse().await;
        until("the page hears of it", || *p.join_refused.borrow()).await;
        // Discord still shows the room without a code, so there is nothing to send, and a friend
        // who asks is turned away.
        assert!(peer.try_read(FAST.gap * 2).await.is_none());
        peer.dispatch(
            ipc::ACTIVITY_JOIN_REQUEST,
            serde_json::json!({ "user": { "id": "5" } }),
        )
        .await;
        assert_eq!(peer.command().await["cmd"], "CLOSE_ACTIVITY_JOIN_REQUEST");
        guard.set_join(Some(code(11).0));
        peer.refuse().await;
        assert!(peer.try_read(FAST.gap * 2).await.is_none());
        assert!(*p.join_refused.borrow());
        let (taken, _) = code(12);
        guard.set_join(Some(taken.clone()));
        assert_eq!(peer.activity().await["secrets"]["join"], taken.as_str());
        assert_eq!(peer.command().await["evt"], ipc::ACTIVITY_JOIN_REQUEST);
        until("the button is back", || !*p.join_refused.borrow()).await;
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn turning_the_offer_off_forgets_the_refusal() {
        let mut server = Server::bind(addr("refused-off"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        guard.set_join(Some(code(13).0));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        peer.refuse().await;
        until("the page hears of it", || *p.join_refused.borrow()).await;
        p.set_ask(false);
        until("the offer stopped", || !*p.join_refused.borrow()).await;
        assert!(peer.activity().await.get("secrets").is_none());
        drop(guard);
        p.close().await;
    }

    #[tokio::test]
    async fn a_friend_who_asks_once_the_code_is_gone_is_turned_away() {
        let mut server = Server::bind(addr("late-ask"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(HOST, &room(2));
        guard.set_join(Some(code(4).0));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        peer.activity().await;
        peer.command().await;
        // Past the gap, a code taken away is replaced in place, on the same connection.
        tokio::time::sleep(FAST.gap).await;
        guard.set_join(None);
        assert!(peer.activity().await.get("secrets").is_none());
        peer.dispatch(
            ipc::ACTIVITY_JOIN_REQUEST,
            serde_json::json!({ "user": { "id": "5" } }),
        )
        .await;
        let no = peer.command().await;
        assert_eq!(no["cmd"], "CLOSE_ACTIVITY_JOIN_REQUEST");
        assert_eq!(no["args"]["user_id"], "5");
        close_with(&p, &mut peer).await;
    }

    #[tokio::test]
    async fn discord_opening_the_app_to_join_hands_the_code_to_the_inbox_and_shows_nothing() {
        let mut server = Server::bind(addr("join"));
        let p = start(server.addr(), FAST);
        let mut joins = p.joins().unwrap();
        assert!(p.joins().is_none(), "taken once");
        // No room, and presence is off.
        p.listen();
        let mut peer = connected(&mut server).await;
        let (good, ticket) = code(6);
        peer.dispatch(ipc::ACTIVITY_JOIN, serde_json::json!({ "secret": good }))
            .await;
        let got = timeout(FAST.op, joins.recv()).await.unwrap().unwrap();
        assert_eq!((got.addr.id, got.invite), (ticket.addr.id, ticket.invite));
        // With the code delivered and nothing to show, it hangs up, having set no activity.
        assert_eq!(peer.read().await, None);
        p.close().await;
    }

    #[tokio::test]
    async fn a_code_that_does_not_parse_or_never_comes_reaches_nothing() {
        let mut server = Server::bind(addr("nojoin"));
        let short = Timing {
            listen: Duration::from_millis(400),
            ..FAST
        };
        let p = start(server.addr(), short);
        let mut joins = p.joins().unwrap();
        p.listen();
        let mut peer = connected(&mut server).await;
        let full = ipc::tests::full_ticket(&code(7).1);
        peer.dispatch(ipc::ACTIVITY_JOIN, serde_json::json!({ "secret": full }))
            .await;
        // The window ends and the app hangs up, with nothing for the inbox.
        assert_eq!(peer.read().await, None);
        assert!(joins.try_recv().is_err());
        p.close().await;
    }

    async fn ep() -> mosh_engine::Endpoint {
        mosh_engine::bind(
            mosh_engine::SecretKey::generate(),
            mosh_engine::Relays::Disabled,
        )
        .await
        .unwrap()
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let wait = async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(20), wait)
            .await
            .unwrap_or_else(|_| panic!("never: {what}"));
    }

    fn shown_code(p: &Presence) -> Option<String> {
        p.tx.borrow()
            .room
            .as_ref()
            .and_then(|r| r.join().map(str::to_owned))
    }

    fn discord_invites(room: &Room) -> Vec<mosh_core::invite::InviteInfo> {
        let g = room.gate_watch();
        let v = g.borrow();
        v.invites
            .iter()
            .filter(|i| offer::is_discord(i))
            .cloned()
            .collect()
    }

    #[tokio::test]
    async fn a_host_offers_an_ask_first_discord_invite_rotates_it_and_turns_it_off() {
        use mosh_core::invite::InviteStatus;
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let p = Presence::start_with(None, Vec::new, FAST);
        let fast = Offering {
            rotate_ms: 300,
            retry_ms: 30_000,
        };
        let test = async {
            p.set_enabled(true);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(discord_invites(&host).is_empty(), "the setting is off");
            p.set_ask(true);
            until("a code", || shown_code(&p).is_some()).await;
            let first = shown_code(&p).unwrap();
            let t = mosh_engine::parse_join_code(&first).unwrap();
            assert_eq!(PeerId(*t.addr.id.as_bytes()), host.peer());
            let made = discord_invites(&host);
            assert_eq!(made.len(), 1);
            let i = &made[0];
            assert!(i.approval, "every friend knocks");
            assert_eq!((i.max_uses, i.status), (None, InviteStatus::Live));
            assert_eq!(i.expires_ms, Some(i.created_ms + offer::TTL_MS));
            until("a fresh code", || {
                shown_code(&p).is_some_and(|c| c != first)
            })
            .await;
            // Once the gate lists the fresh one, the old one expires at once.
            until("one live code", || {
                let live = discord_invites(&host)
                    .into_iter()
                    .filter(|i| i.status == InviteStatus::Live)
                    .count();
                live == 1
            })
            .await;
            let two = discord_invites(&host);
            assert!(two.len() >= 2);
            assert!(two.iter().any(|i| i.status == InviteStatus::Expired));
            // Off takes the code away and turns every Discord invite off.
            p.set_ask(false);
            until("no code", || shown_code(&p).is_none()).await;
            until("all off", || {
                discord_invites(&host)
                    .iter()
                    .all(|i| i.status != InviteStatus::Live)
            })
            .await;
            // Presence off does the same.
            p.set_ask(true);
            until("a code again", || shown_code(&p).is_some()).await;
            p.set_enabled(false);
            until("no code", || shown_code(&p).is_none()).await;
            until("all off", || {
                discord_invites(&host)
                    .iter()
                    .all(|i| i.status != InviteStatus::Live)
            })
            .await;
            // The host turning every link off ends the offer until the setting goes off and on.
            p.set_enabled(true);
            until("a code again", || shown_code(&p).is_some()).await;
            host.revoke_all_invites().unwrap();
            until("no code", || shown_code(&p).is_none()).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
            assert!(shown_code(&p).is_none(), "not even to rotate");
            p.set_ask(false);
            p.set_ask(true);
            until("a code again", || shown_code(&p).is_some()).await;
        };
        tokio::select! {
            () = follow_room(&host, &p, fast) => panic!("the follower stopped"),
            () = test => {}
        }
        // The follower ends with the room: its guard takes the room, and the code, away.
        assert!(p.tx.borrow().room.is_none());
    }

    /// A rotation retires the old code without forgetting whom it let in: a friend who left
    /// comes back on its key, as after an update. A follower that starts afresh mints a code and
    /// retires the one already live, which is a rotation with no timing to race.
    #[tokio::test]
    async fn a_friend_let_in_through_an_old_code_still_gets_back_in() {
        use mosh_core::invite::InviteStatus;
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let (_, plain) = host
            .invite(mosh_core::invite::InvitePolicy::OPEN, None)
            .await
            .unwrap();
        let p = Presence::start_with(None, Vec::new, FAST);
        let key = mosh_engine::SecretKey::generate();
        let friend_ep = || mosh_engine::bind(key.clone(), mosh_engine::Relays::Disabled);
        let friend = PeerId(*key.public().as_bytes());
        let live = |id| {
            discord_invites(&host)
                .iter()
                .any(|i| i.id == id && i.status == InviteStatus::Live)
        };
        // The friend knocks through the first code, is let in, and leaves.
        let let_in = async {
            p.set_enabled(true);
            p.set_ask(true);
            until("a code", || shown_code(&p).is_some()).await;
            let first = discord_invites(&host)[0].id;
            let code = mosh_engine::parse_join_code(&shown_code(&p).unwrap()).unwrap();
            let ticket = RoomTicket {
                addr: plain.addr.clone(),
                invite: code.invite,
            };
            let ep = friend_ep().await.unwrap();
            let join =
                tokio::spawn(
                    async move { Room::join_knocking(ep, &ticket, "ann".into(), None).await },
                );
            until("the friend knocks", || {
                host.gate_watch()
                    .borrow()
                    .knocks
                    .iter()
                    .any(|k| k.peer == friend)
            })
            .await;
            let knock = host.gate_watch().borrow().knocks[0].id;
            host.admit(knock).unwrap();
            let ann = join.await.unwrap().unwrap();
            let state = ann.state().borrow().clone();
            ann.leave().await;
            until("the friend left", || {
                host.state().borrow().members.len() == 1
            })
            .await;
            (first, state)
        };
        let (first, state) = tokio::select! {
            () = follow_room(&host, &p, OFFERING) => panic!("the follower stopped"),
            done = let_in => done,
        };
        assert!(live(first));
        // The next follower replaces the code, and the friend comes back on its key.
        let come_back = async {
            until("the old code retired", || !live(first)).await;
            let contacts = mosh_engine::Contact::of_room(&state);
            let back = Room::rejoin(
                friend_ep().await.unwrap(),
                state.id,
                &contacts,
                "ann".into(),
            )
            .await;
            assert!(back.is_ok(), "{:?}", back.err());
        };
        tokio::select! {
            () = follow_room(&host, &p, OFFERING) => panic!("the follower stopped"),
            () = come_back => {}
        }
    }

    #[tokio::test]
    async fn a_known_device_still_knocks_through_the_discord_code() {
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let guest_ep = ep().await;
        let guest = PeerId(*guest_ep.id().as_bytes());
        host.set_known(vec![guest]).await.unwrap();
        // The address the code leaves out, from a plain invite.
        let (_, plain) = host
            .invite(mosh_core::invite::InvitePolicy::OPEN, None)
            .await
            .unwrap();
        let p = Presence::start_with(None, Vec::new, FAST);
        let test = async {
            p.set_enabled(true);
            p.set_ask(true);
            until("a code", || shown_code(&p).is_some()).await;
            let code = mosh_engine::parse_join_code(&shown_code(&p).unwrap()).unwrap();
            let ticket = RoomTicket {
                addr: plain.addr.clone(),
                invite: code.invite,
            };
            let join = tokio::spawn(async move {
                Room::join_knocking(guest_ep, &ticket, "bo".into(), None).await
            });
            until("the known device knocks", || {
                host.gate_watch()
                    .borrow()
                    .knocks
                    .iter()
                    .any(|k| k.peer == guest)
            })
            .await;
            assert_eq!(
                host.state().borrow().members.len(),
                1,
                "not in without Admit"
            );
            join.abort();
        };
        tokio::select! {
            () = follow_room(&host, &p, OFFERING) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_code_discord_refuses_leaves_a_guest_with_the_get_button_until_the_next() {
        let mut server = Server::bind(addr("guest-refused"));
        let p = start(server.addr(), FAST);
        p.set_ask(true);
        let guard = p.enter(MemberIdx(1), &room(2));
        guard.set_host_join(Some(code(20).0));
        p.set_enabled(true);
        let mut peer = connected(&mut server).await;
        peer.refuse().await;
        until("the page hears of it", || *p.join_refused.borrow()).await;
        let plain = peer.activity().await;
        assert_eq!(plain["state"], "Listening · Live");
        assert_eq!(plain["buttons"][0]["label"], activity::BUTTON_LABEL);
        // The host rotates, and Discord takes the next one.
        let (next, _) = code(21);
        guard.set_host_join(Some(next.clone()));
        let shown = peer.activity().await;
        assert_eq!(shown["secrets"]["join"], next.as_str());
        assert_eq!(peer.command().await["evt"], ipc::ACTIVITY_JOIN_REQUEST);
        until("the button is back", || !*p.join_refused.borrow()).await;
        drop(guard);
        p.close().await;
    }

    /// A presence with every box ticked, on no Discord.
    fn ticked() -> Presence {
        let p = Presence::start_with(None, Vec::new, FAST);
        p.set_enabled(true);
        p.set_ask(true);
        p.set_members(true);
        p
    }

    async fn host_and_ticket() -> (Room, RoomTicket) {
        let h = Room::host(ep().await, "host".into()).await.unwrap();
        let open = mosh_core::invite::InvitePolicy::OPEN;
        let (_, t) = h.invite(open, None).await.unwrap();
        (h, t)
    }

    fn statuses(room: &Room) -> Vec<mosh_core::invite::InviteStatus> {
        discord_invites(room).iter().map(|i| i.status).collect()
    }

    /// Waits until `p` shows a code that is not `old`.
    async fn next_code(what: &str, p: &Presence, old: &str) -> String {
        until(what, || shown_code(p).is_some_and(|c| c != old)).await;
        shown_code(p).unwrap()
    }

    #[tokio::test]
    async fn a_guest_shows_its_hosts_code_until_the_host_stops_sharing_and_the_code_goes() {
        use mosh_core::invite::InviteStatus::{Expired, Live};
        let (h, t) = host_and_ticket().await;
        let g = Room::join(ep().await, &t, "ann".into()).await.unwrap();
        let (hp, gp) = (ticked(), ticked());
        let test = async {
            until("the guest's profile", || shown_code(&gp).is_some()).await;
            let first = shown_code(&hp).unwrap();
            assert_eq!(shown_code(&gp).as_deref(), Some(first.as_str()));
            assert!(discord_invites(&g).is_empty(), "a guest makes no invite");
            let party = |p: &Presence| p.tx.borrow().room.as_ref().unwrap().party();
            assert_ne!(party(&hp), party(&gp));
            // The host unticks the members' box: its own profile goes on with a fresh code, and
            // the one its members held is retired, not revoked.
            hp.set_members(false);
            until("the guest's is gone", || shown_code(&gp).is_none()).await;
            let second = next_code("a fresh one of its own", &hp, &first).await;
            until("one live", || statuses(&h) == [Expired, Live]).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(shown_code(&gp).is_none());
            assert_eq!(shown_code(&hp).as_deref(), Some(second.as_str()), "once");
            // Ticked again, the members get the code there is.
            hp.set_members(true);
            until("shared again", || shown_code(&gp) == Some(second.clone())).await;
            assert_eq!(statuses(&h), [Expired, Live]);
            // The host's own Join going off ends it for everyone.
            hp.set_ask(false);
            until("nobody shows one", || {
                shown_code(&gp).is_none() && shown_code(&hp).is_none()
            })
            .await;
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the host's follower stopped"),
            () = follow_room(&g, &gp, OFFERING) => panic!("the guest's follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn turning_off_all_links_takes_the_code_off_the_members_profiles() {
        let (h, t) = host_and_ticket().await;
        let g = Room::join(ep().await, &t, "ann".into()).await.unwrap();
        let (hp, gp) = (ticked(), ticked());
        let test = async {
            until("the guest's profile", || shown_code(&gp).is_some()).await;
            h.revoke_all_invites().unwrap();
            until("gone", || shown_code(&gp).is_none()).await;
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the host's follower stopped"),
            () = follow_room(&g, &gp, OFFERING) => panic!("the guest's follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_kick_replaces_the_code_and_a_leave_does_not() {
        use mosh_core::invite::InviteStatus::{Expired, Live};
        let (h, t) = host_and_ticket().await;
        let stays = Room::join(ep().await, &t, "ann".into()).await.unwrap();
        let leaves = Room::join(ep().await, &t, "bo".into()).await.unwrap();
        let kicked = Room::join(ep().await, &t, "cy".into()).await.unwrap();
        let (hp, gp) = (ticked(), ticked());
        let members = |n| h.state().borrow().members.len() == n;
        let test = async {
            until("the guest's profile", || shown_code(&gp).is_some()).await;
            let first = shown_code(&gp).unwrap();
            leaves.leave().await;
            until("one left", || members(3)).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(statuses(&h), [Live], "a leave changes nothing");
            assert_eq!(shown_code(&gp).as_deref(), Some(first.as_str()));
            h.kick(kicked.me()).unwrap();
            let fresh = next_code("a fresh code", &gp, &first).await;
            assert_eq!(shown_code(&hp), Some(fresh));
            until("the old one retired", || statuses(&h) == [Expired, Live]).await;
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the host's follower stopped"),
            () = follow_room(&stays, &gp, OFFERING) => panic!("the guest's follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_kick_retires_the_code_even_when_the_room_has_no_place_for_a_fresh_one() {
        use mosh_core::invite::InviteStatus::Live;
        let (h, t) = host_and_ticket().await;
        let kicked = Room::join(ep().await, &t, "cy".into()).await.unwrap();
        for _ in 1..mosh_core::invite::MAX_LIVE_SHARED {
            let label = Some("Raid".into());
            h.invite(offer::POLICY, label).await.unwrap();
        }
        let hp = ticked();
        let test = async {
            until("a code", || shown_code(&hp).is_some()).await;
            let first = shown_code(&hp).unwrap();
            let old = discord_invites(&h)[0].id;
            h.kick(kicked.me()).unwrap();
            // Its own retired invite makes the place, so there is no wait for the retry.
            next_code("a fresh code", &hp, &first).await;
            let old = discord_invites(&h).into_iter().find(|i| i.id == old);
            assert_ne!(old.unwrap().status, Live);
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_host_that_gives_the_room_away_shows_the_new_hosts_code() {
        let (h, t) = host_and_ticket().await;
        let g = Room::join(ep().await, &t, "ann".into()).await.unwrap();
        let (hp, gp) = (ticked(), ticked());
        let test = async {
            until("the guest's profile", || shown_code(&gp).is_some()).await;
            let first = shown_code(&gp).unwrap();
            h.transfer(g.me()).await.unwrap();
            let second = next_code("the new host's own code", &gp, &first).await;
            let named = mosh_engine::parse_join_code(&second).unwrap();
            assert_eq!(PeerId(*named.addr.id.as_bytes()), g.peer());
            // The old host withdrew its own code by now, which leaves the one it was sent.
            until("the old host shows it", || {
                shown_code(&hp) == Some(second.clone())
            })
            .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(shown_code(&hp), Some(second));
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the old host's follower stopped"),
            () = follow_room(&g, &gp, OFFERING) => panic!("the new host's follower stopped"),
            () = test => {}
        }
    }

    /// A new host's room state names it before its link takes host commands. The app's runtime has
    /// many threads, so its follower can look in between. Here it always does: the engine shows
    /// the songs right after that state, and waits there while this test reads them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_new_host_offers_a_code_in_a_moment_however_early_it_hears_it_hosts() {
        let (h, t) = host_and_ticket().await;
        let g = Room::join(ep().await, &t, "ann".into()).await.unwrap();
        let (hp, gp) = (ticked(), ticked());
        let songs = g.playing();
        let test = async {
            until("the guest's profile", || shown_code(&gp).is_some()).await;
            let first = shown_code(&gp).unwrap();
            // On a thread of its own, with no tokio timer: the worker the engine waits on may
            // be the one that runs the runtime's timers, and then none would ever fire.
            let (held, holding) = tokio::sync::oneshot::channel();
            let (state, gate, me) = (g.state(), g.gate_watch(), g.me());
            let reader = std::thread::spawn(move || {
                let reading = songs.borrow();
                held.send(()).unwrap();
                let start = std::time::Instant::now();
                while state.borrow().host != me {
                    assert!(start.elapsed() < Duration::from_secs(20), "never named");
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(300));
                assert!(!gate.borrow().hosting, "not hosting yet");
                drop(reading);
            });
            holding.await.unwrap();
            let moved = h.transfer(g.me()).await;
            reader.join().unwrap();
            moved.unwrap();
            // Far inside the 30 s wait after a room that would not make an invite.
            let second = timeout(Duration::from_secs(5), async {
                let second = next_code("the new host's own code", &gp, &first).await;
                until("its member shows it", || {
                    shown_code(&hp) == Some(second.clone())
                })
                .await;
                second
            })
            .await
            .expect("a code from the new host within a moment");
            let named = mosh_engine::parse_join_code(&second).unwrap();
            assert_eq!(PeerId(*named.addr.id.as_bytes()), g.peer());
        };
        tokio::select! {
            () = follow_room(&h, &hp, OFFERING) => panic!("the old host's follower stopped"),
            () = follow_room(&g, &gp, OFFERING) => panic!("the new host's follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_member_that_takes_over_starts_offering() {
        let h = Room::host(ep().await, "host".into()).await.unwrap();
        let (_, t) = h
            .invite(mosh_core::invite::InvitePolicy::OPEN, None)
            .await
            .unwrap();
        let a = Room::join(ep().await, &t, "a".into()).await.unwrap();
        let p = Presence::start_with(None, Vec::new, FAST);
        let test = async {
            p.set_enabled(true);
            p.set_ask(true);
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(shown_code(&p).is_none(), "its host shares no code");
            assert!(discord_invites(&h).is_empty());
            h.leave().await;
            until("a code from the new host", || shown_code(&p).is_some()).await;
            let code = mosh_engine::parse_join_code(&shown_code(&p).unwrap()).unwrap();
            assert_eq!(PeerId(*code.addr.id.as_bytes()), a.peer());
            assert_eq!(discord_invites(&a).len(), 1);
        };
        tokio::select! {
            () = follow_room(&a, &p, OFFERING) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_room_that_will_not_make_the_invite_is_asked_again_only_after_the_retry() {
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        // The host's own links never block Discord's: only other invites that share knocks do.
        let mut links = Vec::new();
        for _ in 0..mosh_core::invite::MAX_LIVE_INVITES {
            let policy = mosh_core::invite::InvitePolicy::OPEN;
            host.invite(policy, Some("Mine".into())).await.unwrap();
        }
        for _ in 0..mosh_core::invite::MAX_LIVE_SHARED {
            links.push(
                host.invite(offer::POLICY, Some("Raid".into()))
                    .await
                    .unwrap()
                    .0,
            );
        }
        let p = Presence::start_with(None, Vec::new, FAST);
        let slow = Offering {
            rotate_ms: 60_000,
            retry_ms: 800,
        };
        let test = async {
            p.set_enabled(true);
            let asked = Instant::now();
            p.set_ask(true);
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(shown_code(&p).is_none(), "the room has no room for it");
            host.revoke_invite(links[0]).unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(shown_code(&p).is_none(), "not before the retry");
            until("a code after the retry", || shown_code(&p).is_some()).await;
            assert!(
                asked.elapsed() >= Duration::from_millis(700),
                "{:?}",
                asked.elapsed()
            );
            assert_eq!(discord_invites(&host).len(), 1);
        };
        tokio::select! {
            () = follow_room(&host, &p, slow) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[test]
    fn the_real_timing_stays_under_discords_limit() {
        // Discord takes 5 activity updates per 20 s. Updates are a gap apart. A clear needs an
        // update before it, so a window holds at most one clear more than it holds updates.
        let window = Duration::from_secs(20);
        let updates = window.div_duration_f64(TIMING.gap).floor() as u32 + 1;
        assert!(updates + (updates + 1) <= 5, "{updates} updates per window");
        assert!(TIMING.op < TIMING.retry);
    }

    #[tokio::test]
    async fn a_build_without_an_app_id_never_starts_the_task() {
        let p = Presence::start_with(None, Vec::new, FAST);
        assert!(p.task.lock().unwrap().is_none());
        p.set_enabled(true);
        drop(p.enter(HOST, &room(2)));
        p.close().await;
    }
}

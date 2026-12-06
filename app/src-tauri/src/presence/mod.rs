//! Discord Rich Presence: a member's Discord profile shows that they are moshing with friends, as
//! host or listener, live or queue, and how full the room is. Opt-in, off by default.
//!
//! One task talks to Discord, off the audio threads and the commands. It reconnects when Discord
//! starts or restarts, keeps updates to one per [`Timing::gap`], and gives up silently while
//! Discord is not running. Nothing here can block, slow or fail the room.

mod activity;
mod ipc;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::sync::Arc;

use mosh_core::ids::MemberIdx;
use mosh_core::room::RoomState;
use mosh_engine::Session;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout};

use activity::{Activity, InRoom};
use ipc::{Conn, Failure};

/// The AudioMosh application id from the Discord Developer Portal. It is a public client id, not
/// a secret. While it is this placeholder, presence is off and the setting is hidden.
/// `docs/discord.md` says how to get the id.
pub const DISCORD_APP_ID: &str = "PASTE_DISCORD_APPLICATION_ID";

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
}

pub const TIMING: Timing = Timing {
    gap: Duration::from_secs(15),
    retry: Duration::from_secs(20),
    op: Duration::from_secs(5),
};

#[derive(Clone, Debug, Default)]
struct Inputs {
    enabled: bool,
    room: Option<InRoom>,
    closing: bool,
}

/// The app's handle on the presence task, kept in Tauri's state.
pub struct Presence {
    tx: watch::Sender<Inputs>,
    task: Mutex<Option<JoinHandle<()>>>,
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
        let task = app_id.map(|id| tauri::async_runtime::spawn(run(id, addrs, rx, timing)));
        Self {
            tx,
            task: Mutex::new(task),
        }
    }

    /// The user's setting, "Show AudioMosh on my Discord profile".
    pub fn set_enabled(&self, on: bool) {
        self.tx
            .send_if_modified(|i| std::mem::replace(&mut i.enabled, on) != on);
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
    /// Takes the head count and the mode from a new snapshot of this room.
    pub fn follow(&self, room: &RoomState) {
        self.tx.send_if_modified(|i| match &mut i.room {
            Some(r) if r.party() == self.party => r.follow(room),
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

/// Follows one room session: its head count and mode reach the presence until the room ends.
/// Leaving aborts this task, and the guard it holds clears the room from the presence.
pub fn follow(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    tauri::async_runtime::spawn(async move {
        let Some(presence) = app.try_state::<Presence>() else {
            return;
        };
        let mut rx = session.room().state();
        let guard = presence.enter(session.room().me(), &rx.borrow_and_update());
        while rx.changed().await.is_ok() {
            guard.follow(&rx.borrow_and_update());
        }
    })
}

/// "Show AudioMosh on my Discord profile", from the settings file: at start and on every save.
pub fn show(app: &AppHandle, enabled: bool) {
    if let Some(p) = app.try_state::<Presence>() {
        p.set_enabled(enabled);
    }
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

    /// Moves Discord one step toward `want`: at most one connection attempt and one update.
    /// Returns when to take the next step, if one is waiting for time to pass.
    async fn step(&mut self, want: Option<&Activity>) -> Option<Instant> {
        let Some(want) = want else {
            self.clear().await;
            return None;
        };
        if self.conn.is_none() {
            if Instant::now() < self.next_try {
                return Some(self.next_try);
            }
            match ipc::connect(&(self.addrs)(), &self.app_id, self.t.op).await {
                Ok(c) => self.conn = Some(c),
                // No Discord is the usual case. Stay quiet and try again later.
                Err(_) => {
                    self.next_try = Instant::now() + self.t.retry;
                    return Some(self.next_try);
                }
            }
        }
        if self.shown.as_ref() == Some(want) {
            return None;
        }
        let now = Instant::now();
        if let Some(due) = self.last_set.map(|t| t + self.t.gap).filter(|d| *d > now) {
            return Some(due);
        }
        self.last_set = Some(now);
        let conn = self.conn.as_mut()?;
        match timeout(self.t.op, conn.set_activity(Some(want))).await {
            Ok(Ok(())) => self.shown = Some(want.clone()),
            // Sending it again would be refused again. The next change tries anew.
            Ok(Err(Failure::Refused(why))) => {
                debug_note!("Discord refused the activity: {why}");
                self.shown = Some(want.clone());
            }
            Ok(Err(Failure::Lost(why))) => self.lost(&why),
            Err(_) => self.lost("Discord did not answer in time"),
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
) {
    let mut d = Discord {
        app_id,
        addrs,
        t,
        conn: None,
        shown: None,
        last_set: None,
        next_try: Instant::now(),
    };
    loop {
        let (want, closing) = {
            let i = rx.borrow_and_update();
            (activity::activity(i.enabled, i.room.as_ref()), i.closing)
        };
        if closing {
            break;
        }
        let wake = d.step(want.as_ref()).await;
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { break },
            f = d.next_frame() => d.on_frame(f).await,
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
                format!("member{i}"),
                PeerAddr::default(),
            )
            .unwrap();
        }
        s
    }

    async fn connected(server: &mut Server) -> Peer {
        let mut p = server.accept().await;
        p.handshake().await;
        p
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
        guard.follow(&room(3));
        guard.follow(&room(4));
        let mut queue = room(4);
        apply(&mut queue, HOST, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        guard.follow(&queue);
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
        guard.follow(&room(3));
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
        assert!(!available(), "the placeholder must keep presence off");
    }
}

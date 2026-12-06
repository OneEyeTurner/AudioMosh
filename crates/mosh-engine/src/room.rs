//! The `Room` handle and the driver task behind it.
//!
//! One driver task per room owns the endpoint and runs the room as host or as guest. Its role can
//! change while the room lives: a guest whose host hands off either becomes the host or moves to
//! the new one. See `docs/design/host-migration.md`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bytes::Bytes;
use iroh::Endpoint;
use iroh::endpoint::Connection;
use mosh_core::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use mosh_core::migrate::accepts;
use mosh_core::room::{Intent, Reject, RoomState, SourceInfo, join, promote};
use mosh_core::wire::{AudioHeader, GuestMsg, MAX_SUBSCRIPTIONS, RoomSecret, encode_datagram};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::guest::{Connected, GuestEnd};
use crate::host::{Actor, HostCmd, LOCAL_SESSION};
use crate::router::{DropStats, Out, Router, Sink};
use crate::{RoomTicket, addr, guest};

const AUDIO_QUEUE: usize = 256;
const EVENT_QUEUE: usize = 16;
const CMD_QUEUE: usize = 256;
const HOME_RELAY_WAIT: Duration = Duration::from_secs(5);
/// How long a promoted host keeps the members that have not reconnected yet.
const AWAY_GRACE: Duration = Duration::from_secs(20);
/// How long a guest keeps dialing the member its host handed the room to. Fail-over will search
/// after a shorter wait instead.
const MOVE_DIAL: Duration = Duration::from_secs(15);
/// One dial to the new host. It refuses connections until it has switched, so most tries fail
/// fast.
const MOVE_ATTEMPT: Duration = Duration::from_secs(4);
const MOVE_RETRY: Duration = Duration::from_millis(250);
/// How a guest that could not follow the room is told.
const LOST: &str = "Lost the connection to the room.";

/// One audio packet as the host stamped it.
#[derive(Debug, Clone)]
pub struct AudioIn {
    pub stream: StreamKey,
    pub seq: u32,
    pub payload: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomEvent {
    /// The host refused one of our intents.
    Rejected(Reject),
    Kicked,
    Disconnected(String),
    /// The host named `from` left and handed the room on. The state names the new host, which
    /// may be us.
    HostChanged {
        from: String,
    },
}

/// Where the handle sends intents, subscriptions and audio right now.
pub(crate) enum Link {
    Host {
        cmd: mpsc::UnboundedSender<HostCmd>,
        router: Arc<Router>,
    },
    Guest {
        cmd: mpsc::Sender<GuestMsg>,
        conn: Connection,
    },
    /// Between hosts. Intents and audio are dropped; subscriptions and sources are replayed to
    /// the next host.
    Down,
}

/// What every new host hears again from this member.
#[derive(Default)]
struct Replay {
    /// The last subscription set the session asked for.
    subs: Vec<StreamKey>,
    /// The sources this member published, as it asked for them. A member is the authority on
    /// its own sources, so it restates them to every new host.
    sources: BTreeMap<SourceId, SourceInfo>,
}

impl Replay {
    fn note(&mut self, intent: &Intent) {
        match intent {
            Intent::Publish(id, info) => {
                self.sources.insert(*id, info.clone());
            }
            Intent::Unpublish(id) => {
                self.sources.remove(id);
            }
            _ => {}
        }
    }

    /// The intents that make `state` list `me`'s sources as the member published them.
    fn restate(&self, me: MemberIdx, state: &RoomState) -> Vec<Intent> {
        let listed = state.members.get(&me).map(|m| &m.sources);
        let mine = &self.sources;
        let mut out: Vec<Intent> = mine
            .iter()
            .filter(|(id, info)| listed.and_then(|l| l.get(id)) != Some(info))
            .map(|(id, info)| Intent::Publish(*id, info.clone()))
            .collect();
        if let Some(listed) = listed {
            out.extend(
                listed
                    .keys()
                    .filter(|id| !mine.contains_key(id))
                    .map(|id| Intent::Unpublish(*id)),
            );
        }
        out
    }
}

/// What the handle and the driver share.
pub(crate) struct Shared {
    me: AtomicU8,
    end_on_leave: AtomicBool,
    link: RwLock<Link>,
    /// Lock order: `replay`, then `link`. The handle records and sends under `replay`, and the
    /// driver puts a link up and replays under it, so nothing slips between the two.
    replay: Mutex<Replay>,
}

impl Shared {
    fn new(me: MemberIdx) -> Self {
        Self {
            me: AtomicU8::new(me.0),
            end_on_leave: AtomicBool::new(false),
            link: RwLock::new(Link::Down),
            replay: Mutex::default(),
        }
    }

    fn replay(&self) -> std::sync::MutexGuard<'_, Replay> {
        self.replay.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn me(&self) -> MemberIdx {
        MemberIdx(self.me.load(Relaxed))
    }

    pub(crate) fn ends_on_leave(&self) -> bool {
        self.end_on_leave.load(Relaxed)
    }

    fn set_link(&self, link: Link) {
        *self.link.write().unwrap_or_else(|e| e.into_inner()) = link;
    }
}

pub struct Room {
    shared: Arc<Shared>,
    endpoint: Endpoint,
    secret: RoomSecret,
    state: watch::Receiver<RoomState>,
    // Async mutexes so one task can receive through `&Room` while other threads call `send_audio`.
    audio: tokio::sync::Mutex<mpsc::Receiver<AudioIn>>,
    events: tokio::sync::Mutex<mpsc::Receiver<RoomEvent>>,
    /// Firing or dropping this ends the room for this member: it hands off when it hosts.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Room {
    pub async fn host(endpoint: Endpoint, name: String) -> Result<(Room, RoomTicket)> {
        let mut state = RoomState::default();
        let host = PeerId(*endpoint.id().as_bytes());
        // A ticket without a relay only works on a LAN, so give the home relay a moment to connect.
        // A loopback-only endpoint (`Relays::Disabled`) has no relay to wait for.
        if !addr::relay_less(&endpoint) {
            let _ = tokio::time::timeout(HOME_RELAY_WAIT, endpoint.online()).await;
        }
        let me = join(&mut state, host, name.clone(), addr::own_hint(&endpoint))?;
        let secret = RoomSecret(rand::random());
        let ticket = RoomTicket {
            addr: endpoint.addr(),
            secret,
        };
        let first = Next::Host {
            state: state.clone(),
            started: Instant::now(),
        };
        let room = Room::start(endpoint, secret, name, me, state, first);
        Ok((room, ticket))
    }

    pub async fn join(endpoint: Endpoint, ticket: &RoomTicket, name: String) -> Result<Room> {
        let c = guest::connect(&endpoint, ticket, name.clone()).await?;
        let (me, state) = (c.me, c.state.clone());
        let first = Next::Guest(c);
        Ok(Room::start(endpoint, ticket.secret, name, me, state, first))
    }

    fn start(
        endpoint: Endpoint,
        secret: RoomSecret,
        name: String,
        me: MemberIdx,
        state: RoomState,
        first: Next,
    ) -> Room {
        let (state_tx, state_rx) = watch::channel(state);
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        let (events_tx, events) = mpsc::channel(EVENT_QUEUE);
        let (stop, stop_rx) = oneshot::channel();
        let shared = Arc::new(Shared::new(me));
        let driver = Driver {
            endpoint: endpoint.clone(),
            secret,
            name,
            peer: PeerId(*endpoint.id().as_bytes()),
            shared: shared.clone(),
            state_tx,
            audio_tx,
            events: events_tx,
        };
        // The link is up before the handle is returned, so its first intent is not dropped.
        let first = driver.ready(first);
        Room {
            shared,
            endpoint,
            secret,
            state: state_rx,
            audio: audio.into(),
            events: events.into(),
            stop: Some(stop),
            task: tokio::spawn(driver.run(first, stop_rx)),
        }
    }

    pub fn me(&self) -> MemberIdx {
        self.shared.me()
    }

    pub fn state(&self) -> watch::Receiver<RoomState> {
        self.state.clone()
    }

    /// Whether this member hosts the room right now.
    pub fn is_host(&self) -> bool {
        self.state.borrow().host == self.me()
    }

    /// An invite to the room as it is now: the current host's address and the room secret. Another
    /// host's address is only what its relay hint says, if this endpoint knows that relay, so a
    /// joiner finds it by key.
    pub fn ticket(&self) -> RoomTicket {
        let s = self.state.borrow();
        let addr = if s.host == self.me() {
            Some(self.endpoint.addr())
        } else {
            s.members
                .get(&s.host)
                .and_then(|m| addr::dial_addr(&self.endpoint, m.peer, &m.addr))
        };
        RoomTicket {
            addr: addr.unwrap_or_else(|| self.endpoint.addr()),
            secret: self.secret,
        }
    }

    /// Fire and forget. A guest drops the intent when its command queue is full, and the host drops
    /// a guest's intents over their rate limit, both silently. A refusal arrives as
    /// [`RoomEvent::Rejected`]. Between hosts the intent is dropped, but this member's sources are
    /// restated to the next host.
    pub fn intent(&self, intent: Intent) {
        let mut replay = self.shared.replay();
        replay.note(&intent);
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Intent {
                    who: me,
                    session: LOCAL_SESSION,
                    intent,
                });
            }
            Link::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Intent(intent));
            }
            Link::Down => {}
        }
    }

    /// Replaces the set of streams the host forwards to us. Extra keys beyond the protocol limit are cut.
    /// Returns false, with nothing queued, when the command queue is full or the room has closed.
    /// Every new host gets the last set.
    pub fn subscribe(&self, mut keys: Vec<StreamKey>) -> bool {
        keys.truncate(MAX_SUBSCRIPTIONS);
        let mut replay = self.shared.replay();
        let link = self.shared.link.read().unwrap_or_else(|e| e.into_inner());
        let sent = match &*link {
            Link::Host { cmd, .. } => cmd
                .send(HostCmd::Subscribe {
                    who: self.me(),
                    session: LOCAL_SESSION,
                    keys: keys.clone(),
                })
                .is_ok(),
            Link::Guest { cmd, .. } => cmd.try_send(GuestMsg::Subscribe(keys.clone())).is_ok(),
            Link::Down => !self.task.is_finished(),
        };
        if sent {
            replay.subs = keys;
        }
        sent
    }

    /// Never blocks. Drops the packet when the link or the host router refuses it, or between
    /// hosts. Called from source threads, never from an audio callback: the link sits behind a
    /// read lock that only a host change writes, for as long as a pointer swap.
    pub fn send_audio(&self, source: SourceId, seq: u32, payload: &[u8]) {
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { router, .. } => router.forward(me, LOCAL_SESSION, source, seq, payload),
            Link::Guest { conn, .. } => {
                // The host overwrites `member` with our real index, so any value works here.
                let header = AudioHeader {
                    member: me,
                    source,
                    seq,
                };
                let mut buf =
                    Vec::with_capacity(payload.len() + mosh_core::wire::DATAGRAM_HEADER_LEN);
                if encode_datagram(&header, payload, &mut buf).is_ok() {
                    let _ = conn.send_datagram(buf.into());
                }
            }
            Link::Down => {}
        }
    }

    /// One receiver at a time: a second concurrent call waits for the first.
    pub async fn recv_audio(&self) -> Option<AudioIn> {
        self.audio.lock().await.recv().await
    }

    pub async fn next_event(&self) -> Option<RoomEvent> {
        self.events.lock().await.recv().await
    }

    /// Host only: remove a member and close its connection.
    pub fn kick(&self, who: MemberIdx) -> Result<()> {
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } if who != self.me() => {
                cmd.send(HostCmd::Kick(who))?;
                Ok(())
            }
            Link::Host { .. } => bail!("the host cannot kick itself"),
            _ => bail!("only the host can kick"),
        }
    }

    /// Packets and intents the host dropped. All zero on a guest.
    pub fn drops(&self) -> DropStats {
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { router, .. } => router.drops(),
            _ => DropStats::default(),
        }
    }

    /// When set, leaving as host ends the room for everyone instead of handing it on.
    pub fn end_on_leave(&self, end: bool) {
        self.shared.end_on_leave.store(end, Relaxed);
    }

    /// Leaves the room. A host hands it to the next member in line, or ends it when
    /// [`Room::end_on_leave`] is set or nobody can take over. Waits for the hand-off and for the
    /// connection and endpoint to close.
    pub async fn leave(mut self) {
        drop(self.stop.take());
        let _ = tokio::time::timeout(Duration::from_secs(5), &mut self.task).await;
    }

    /// Ends the room for everyone when this member hosts, else leaves it.
    pub async fn end(self) {
        self.end_on_leave(true);
        self.leave().await;
    }
}

/// What the driver runs next.
enum Next {
    Host { state: RoomState, started: Instant },
    Guest(Connected),
    Done,
}

/// A role whose link is already up.
enum Ready {
    Host(Box<Actor>),
    Guest(Box<Connected>, mpsc::Receiver<GuestMsg>),
    Done,
}

struct Driver {
    endpoint: Endpoint,
    secret: RoomSecret,
    name: String,
    peer: PeerId,
    shared: Arc<Shared>,
    state_tx: watch::Sender<RoomState>,
    audio_tx: mpsc::Sender<AudioIn>,
    events: mpsc::Sender<RoomEvent>,
}

impl Driver {
    async fn run(self, first: Ready, mut stop: oneshot::Receiver<()>) {
        let mut ready = first;
        loop {
            let next = match ready {
                Ready::Host(actor) => {
                    actor.run(&mut stop).await;
                    Next::Done
                }
                Ready::Guest(c, cmd_rx) => self.guest(*c, cmd_rx, &mut stop).await,
                Ready::Done => break,
            };
            self.shared.set_link(Link::Down);
            ready = self.ready(next);
        }
        self.endpoint.close().await;
    }

    /// Puts the link up for the next role.
    fn ready(&self, next: Next) -> Ready {
        match next {
            Next::Host { state, started } => Ready::Host(Box::new(self.host(state, started))),
            Next::Guest(c) => {
                let replay = self.shared.replay();
                let (cmd, cmd_rx) = mpsc::channel(CMD_QUEUE);
                let _ = cmd.try_send(GuestMsg::Subscribe(replay.subs.clone()));
                for intent in replay.restate(self.shared.me(), &c.state) {
                    let _ = cmd.try_send(GuestMsg::Intent(intent));
                }
                tokio::spawn(guest::datagram_reader(
                    c.conn.clone(),
                    self.audio_tx.clone(),
                ));
                self.shared.set_link(Link::Guest {
                    cmd,
                    conn: c.conn.clone(),
                });
                Ready::Guest(Box::new(c), cmd_rx)
            }
            Next::Done => Ready::Done,
        }
    }

    fn host(&self, state: RoomState, started: Instant) -> Actor {
        let me = self.shared.me();
        let replay = self.shared.replay();
        let router = Arc::new(Router::new(self.state_tx.clone()));
        router.sinks.write().unwrap().insert(
            me,
            Sink {
                out: Out::Local(self.audio_tx.clone()),
                ctrl: None,
                subs: replay.subs.iter().copied().collect(),
                session: LOCAL_SESSION,
            },
        );
        let (cmd_tx, cmd_rx) = mpsc::channel(CMD_QUEUE);
        let (local_tx, local_rx) = mpsc::unbounded_channel();
        for intent in replay.restate(me, &state) {
            let _ = local_tx.send(HostCmd::Intent {
                who: me,
                session: LOCAL_SESSION,
                intent,
            });
        }
        self.shared.set_link(Link::Host {
            cmd: local_tx,
            router: router.clone(),
        });
        drop(replay);
        let actor = Actor {
            endpoint: self.endpoint.clone(),
            router,
            secret: self.secret,
            host: self.peer,
            me,
            state,
            cmd_tx,
            cmd_rx,
            local_rx,
            events: self.events.clone(),
            shared: self.shared.clone(),
            started,
            next_session: LOCAL_SESSION,
            intent_buckets: Default::default(),
        };
        actor.publish();
        actor
    }

    async fn guest(
        &self,
        c: Connected,
        cmd_rx: mpsc::Receiver<GuestMsg>,
        stop: &mut oneshot::Receiver<()>,
    ) -> Next {
        let task = guest::Task {
            c,
            endpoint: &self.endpoint,
            state_tx: &self.state_tx,
            cmd_rx,
            events: &self.events,
        };
        let end = task.run(stop).await;
        self.shared.set_link(Link::Down);
        match end {
            GuestEnd::Done => Next::Done,
            GuestEnd::Moved { trusted, to, from } => self.follow(trusted, to, from, stop).await,
        }
    }

    /// The host handed the room to `to`: take it over, or dial it until it answers.
    async fn follow(
        &self,
        mut trusted: RoomState,
        to: MemberIdx,
        from: String,
        stop: &mut oneshot::Receiver<()>,
    ) -> Next {
        let me = self.shared.me();
        if to == me {
            let started = Instant::now();
            if promote(&mut trusted, me, 0, AWAY_GRACE.as_millis() as u64).is_err() {
                return self.lost().await;
            }
            let _ = self.events.try_send(RoomEvent::HostChanged { from });
            return Next::Host {
                state: trusted,
                started,
            };
        }
        let Some((peer, addr)) = trusted
            .members
            .get(&to)
            .and_then(|m| Some((m.peer, addr::dial_addr(&self.endpoint, m.peer, &m.addr)?)))
        else {
            return self.lost().await;
        };
        let deadline = tokio::time::Instant::now() + MOVE_DIAL;
        loop {
            let attempt = guest::dial(
                &self.endpoint,
                addr.clone(),
                self.secret,
                self.name.clone(),
                MOVE_ATTEMPT,
            );
            let dialed = tokio::select! {
                _ = &mut *stop => return Next::Done,
                r = tokio::time::timeout_at(deadline, attempt) => r,
            };
            match dialed {
                Ok(Ok(c)) if accepts(&trusted, peer, self.peer, c.me, &c.state) => {
                    self.shared.me.store(c.me.0, Relaxed);
                    self.state_tx.send_replace(c.state.clone());
                    let _ = self.events.try_send(RoomEvent::HostChanged { from });
                    return Next::Guest(c);
                }
                Ok(Ok(c)) => c.conn.close(0u32.into(), b"not the room"),
                Ok(Err(_)) => {}
                Err(_) => return self.lost().await,
            }
            tokio::select! {
                _ = &mut *stop => return Next::Done,
                _ = tokio::time::sleep(MOVE_RETRY) => {}
            }
            if tokio::time::Instant::now() >= deadline {
                return self.lost().await;
            }
        }
    }

    async fn lost(&self) -> Next {
        let _ = self.events.send(RoomEvent::Disconnected(LOST.into())).await;
        Next::Done
    }
}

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
use mosh_core::invite::{Gate, InviteId, InvitePolicy, InviteToken, KnockId};
use mosh_core::migrate::accepts;
use mosh_core::playing::{self, Playing, Shown};
use mosh_core::room::{Intent, Reject, RoomState, SourceInfo, join, promote};
use mosh_core::wire::{AudioHeader, GuestMsg, MAX_SUBSCRIPTIONS, encode_datagram};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::guest::{Connected, GuestEnd};
use crate::host::{Actor, Clock, GateView, HostCmd, LOCAL_SESSION, wall_clock};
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
/// The token a member brings when it follows the room to a new host. The new host lets the
/// members it knows in on their keys, whatever token they bring, so no invite is needed.
const ON_KEY: InviteToken = InviteToken([0; 16]);

/// Closes an endpoint in the background when a join fails or is dropped. An endpoint that is
/// only dropped never sends its close, so the host would hold the guest's knock, or a member it
/// had just admitted, until the connection timed out.
struct CloseOnDrop(Option<Endpoint>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(endpoint) = self.0.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move { endpoint.close().await });
        }
    }
}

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
    /// Host only: the host admitted a knock, but the room could not take the guest, for
    /// example because it filled up or someone took the name meanwhile. The guest got `reason`.
    AdmitFailed {
        name: String,
        reason: Reject,
    },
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
    /// What each of those sources plays, restated after them.
    playing: BTreeMap<SourceId, Playing>,
}

impl Replay {
    fn note(&mut self, intent: &Intent) {
        match intent {
            Intent::Publish(id, info) => {
                self.sources.insert(*id, info.clone());
            }
            Intent::Unpublish(id) => {
                self.sources.remove(id);
                self.playing.remove(id);
            }
            _ => {}
        }
    }

    /// What each published source plays, for a new host. It shows nothing until told.
    fn songs(&self) -> impl Iterator<Item = (SourceId, Playing)> + '_ {
        self.playing
            .iter()
            .filter(|(id, _)| self.sources.contains_key(id))
            .map(|(id, p)| (*id, p.clone()))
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
    pub(crate) fn new(me: MemberIdx) -> Self {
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
    state: watch::Receiver<RoomState>,
    /// What each share plays, as the host shows it to the room.
    playing: watch::Receiver<Shown>,
    /// The invites and knocks while this member hosts. Empty otherwise.
    gate: watch::Receiver<GateView>,
    // Async mutexes so one task can receive through `&Room` while other threads call `send_audio`.
    audio: tokio::sync::Mutex<mpsc::Receiver<AudioIn>>,
    events: tokio::sync::Mutex<mpsc::Receiver<RoomEvent>>,
    /// Firing or dropping this ends the room for this member: it hands off when it hosts.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Room {
    /// Opens a room on `endpoint`, with no invite. Make one with [`Room::invite`].
    pub async fn host(endpoint: Endpoint, name: String) -> Result<Room> {
        Room::start_host(endpoint, name, [], wall_clock()).await
    }

    /// [`Room::host`] on the gate's `clock`, with the `vouched` devices let in on their keys
    /// alone, as a host that took over a room lets in its members.
    pub(crate) async fn start_host(
        endpoint: Endpoint,
        name: String,
        vouched: impl IntoIterator<Item = PeerId>,
        clock: Clock,
    ) -> Result<Room> {
        let mut state = RoomState::default();
        let host = PeerId(*endpoint.id().as_bytes());
        // An invite without a relay only works on a LAN, so give the home relay a moment to
        // connect. A loopback-only endpoint (`Relays::Disabled`) has no relay to wait for.
        if !addr::relay_less(&endpoint) {
            let _ = tokio::time::timeout(HOME_RELAY_WAIT, endpoint.online()).await;
        }
        let me = join(&mut state, host, name.clone(), addr::own_hint(&endpoint))?;
        let first = Next::Host {
            state: state.clone(),
            started: Instant::now(),
            vouched: vouched.into_iter().collect(),
            from: None,
        };
        Ok(Room::start(endpoint, name, me, state, first, clock))
    }

    pub async fn join(endpoint: Endpoint, ticket: &RoomTicket, name: String) -> Result<Room> {
        Room::join_knocking(endpoint, ticket, name, None).await
    }

    /// [`Room::join`], telling `knocking` when the host puts us in its waiting list. The join
    /// then waits up to 2 minutes and 10 seconds for the host. Dropping the future cancels it
    /// and closes the endpoint, so the host drops the knock at once.
    pub async fn join_knocking(
        endpoint: Endpoint,
        ticket: &RoomTicket,
        name: String,
        knocking: Option<oneshot::Sender<()>>,
    ) -> Result<Room> {
        let mut closer = CloseOnDrop(Some(endpoint.clone()));
        let c = guest::connect(&endpoint, ticket, name.clone(), knocking).await?;
        closer.0 = None;
        let (me, state) = (c.me, c.state.clone());
        let first = Next::Guest(c);
        Ok(Room::start(endpoint, name, me, state, first, wall_clock()))
    }

    fn start(
        endpoint: Endpoint,
        name: String,
        me: MemberIdx,
        state: RoomState,
        first: Next,
        clock: Clock,
    ) -> Room {
        let (state_tx, state_rx) = watch::channel(state);
        let (playing_tx, playing_rx) = watch::channel(Shown::new());
        let (gate_view, gate) = watch::channel(GateView::default());
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        let (events_tx, events) = mpsc::channel(EVENT_QUEUE);
        let (stop, stop_rx) = oneshot::channel();
        let shared = Arc::new(Shared::new(me));
        let driver = Driver {
            endpoint: endpoint.clone(),
            name,
            peer: PeerId(*endpoint.id().as_bytes()),
            shared: shared.clone(),
            state_tx,
            playing_tx,
            gate_view,
            clock,
            audio_tx,
            events: events_tx,
        };
        // The link is up before the handle is returned, so its first intent is not dropped.
        let first = driver.ready(first);
        Room {
            shared,
            state: state_rx,
            playing: playing_rx,
            gate,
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

    /// What each share in the room plays, as the host shows it: only shares the state lists,
    /// and each changes at most every 2 s. Empty for a moment after a host change, until each
    /// member restates its own.
    pub fn playing(&self) -> watch::Receiver<Shown> {
        self.playing.clone()
    }

    /// Says what one of this member's live shares plays now, or `None` to show nothing. The host
    /// shows a change at most every 2 s per share, the last one always, and drops it for a source
    /// the room does not list. Every new host hears it again. Refuses a song outside the wire's
    /// limits, which the host would take for a protocol error, and the queue source. Errs too when
    /// a guest's command queue is full: the host has not heard it then, so the caller says it
    /// again later.
    pub fn set_playing(&self, source: SourceId, song: Option<Playing>) -> Result<(), &'static str> {
        if !playing::may_carry(source) {
            return Err("the queue source carries no song");
        }
        if let Some(p) = &song {
            playing::check(p)?;
        }
        let mut replay = self.shared.replay();
        match &song {
            Some(p) => replay.playing.insert(source, p.clone()),
            None => replay.playing.remove(&source),
        };
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Playing {
                    who: me,
                    session: LOCAL_SESSION,
                    source,
                    playing: song,
                });
            }
            Link::Guest { cmd, .. } => {
                if cmd.try_send(GuestMsg::Playing(source, song)).is_err() {
                    return Err("the room is busy");
                }
            }
            Link::Down => {}
        }
        Ok(())
    }

    /// Whether this member hosts the room right now.
    pub fn is_host(&self) -> bool {
        self.state.borrow().host == self.me()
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

    /// Host only: remove a member and close its connection. The device must knock to come
    /// back, even through an invite without approval.
    pub fn kick(&self, who: MemberIdx) -> Result<()> {
        if who == self.me() {
            bail!("the host cannot kick itself");
        }
        self.host_cmd(HostCmd::Kick(who))
    }

    /// Host only: makes an invite and returns its ticket, built with the endpoint's current
    /// address. Invites die with the host that made them: after a host change, the new host
    /// makes new ones.
    pub async fn invite(
        &self,
        policy: InvitePolicy,
        label: Option<String>,
    ) -> Result<(InviteId, RoomTicket)> {
        let (reply, answer) = oneshot::channel();
        self.host_cmd(HostCmd::Invite {
            policy,
            label,
            reply,
        })?;
        Ok(answer.await??)
    }

    /// Host only: a fresh ticket for a live invite, with the endpoint's current address.
    /// `None` once the invite no longer admits anyone.
    pub async fn invite_link(&self, id: InviteId) -> Result<Option<RoomTicket>> {
        let (reply, answer) = oneshot::channel();
        self.host_cmd(HostCmd::InviteLink { id, reply })?;
        Ok(answer.await?)
    }

    /// Host only: the invite admits no one new, and its guests still waiting are refused.
    /// Members stay.
    pub fn revoke_invite(&self, id: InviteId) -> Result<()> {
        self.host_cmd(HostCmd::Revoke(id))
    }

    /// Host only: [`Room::revoke_invite`] for every invite.
    pub fn revoke_all_invites(&self) -> Result<()> {
        self.host_cmd(HostCmd::RevokeAll)
    }

    /// Host only: turns approval on or off for an invite already made.
    pub fn set_invite_approval(&self, id: InviteId, approval: bool) -> Result<()> {
        self.host_cmd(HostCmd::SetApproval { id, approval })
    }

    /// Host only: lets a waiting guest in, and remembers its device as known.
    pub fn admit(&self, knock: KnockId) -> Result<()> {
        self.host_cmd(HostCmd::Admit(knock))
    }

    /// Host only: turns a waiting guest away. Its device cannot knock for 10 minutes.
    pub fn deny(&self, knock: KnockId) -> Result<()> {
        self.host_cmd(HostCmd::Deny(knock))
    }

    /// Host only: the devices the host admitted by hand in earlier rooms, as the app saved
    /// them. They skip the knock through a live invite.
    pub fn set_known(&self, devices: Vec<PeerId>) -> Result<()> {
        self.host_cmd(HostCmd::SetKnown(devices))
    }

    /// Host only: the invites, the guests waiting and the known devices. `None` on a guest. A
    /// member that takes over the room starts with an empty view.
    pub fn gate(&self) -> Option<watch::Receiver<GateView>> {
        self.is_host().then(|| self.gate.clone())
    }

    fn host_cmd(&self, cmd: HostCmd) -> Result<()> {
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd: tx, .. } => tx
                .send(cmd)
                .map_err(|_| anyhow::anyhow!("the room has closed")),
            _ => bail!("only the host can do that"),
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
    /// `vouched` get in on their keys alone: the members of the room a promoted host took over.
    /// `from` names the host it took over from.
    Host {
        state: RoomState,
        started: Instant,
        vouched: Vec<PeerId>,
        from: Option<String>,
    },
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
    name: String,
    peer: PeerId,
    shared: Arc<Shared>,
    state_tx: watch::Sender<RoomState>,
    playing_tx: watch::Sender<Shown>,
    gate_view: watch::Sender<GateView>,
    /// The gate's clock, for every term this member hosts.
    clock: Clock,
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
            Next::Host {
                state,
                started,
                vouched,
                from,
            } => Ready::Host(Box::new(self.host(state, started, vouched, from))),
            Next::Guest(c) => {
                // Each host shows its own board, which starts empty. Cleared before `replay` is
                // taken, so a caller that holds a borrow of `playing` while it calls in cannot
                // deadlock with this.
                self.playing_tx.send_replace(Shown::new());
                let replay = self.shared.replay();
                let (cmd, cmd_rx) = mpsc::channel(CMD_QUEUE);
                let _ = cmd.try_send(GuestMsg::Subscribe(replay.subs.clone()));
                for intent in replay.restate(self.shared.me(), &c.state) {
                    let _ = cmd.try_send(GuestMsg::Intent(intent));
                }
                for (source, song) in replay.songs() {
                    let _ = cmd.try_send(GuestMsg::Playing(source, Some(song)));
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

    fn host(
        &self,
        state: RoomState,
        started: Instant,
        vouched: Vec<PeerId>,
        from: Option<String>,
    ) -> Actor {
        let me = self.shared.me();
        let mut gate = Gate::default();
        gate.vouch(vouched.into_iter().filter(|p| *p != self.peer));
        let replay = self.shared.replay();
        let router = Arc::new(Router::new(self.state_tx.clone(), self.playing_tx.clone()));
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
        for (source, song) in replay.songs() {
            let _ = local_tx.send(HostCmd::Playing {
                who: me,
                session: LOCAL_SESSION,
                source,
                playing: Some(song),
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
            gate,
            clock: self.clock.clone(),
            waiting: Default::default(),
            door: watch::channel(Default::default()).0,
            gate_view: self.gate_view.clone(),
            gate_dirty: true,
            door_members: Vec::new(),
            board: Default::default(),
        };
        actor.publish();
        actor.publish_playing();
        // Told once the link is up and the state names this member, so the handle can invite.
        if let Some(from) = from {
            let _ = self.events.try_send(RoomEvent::HostChanged { from });
        }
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
            playing_tx: &self.playing_tx,
            cmd_rx,
            events: &self.events,
        };
        let end = task.run(stop).await;
        self.shared.set_link(Link::Down);
        match end {
            GuestEnd::Done => Next::Done,
            GuestEnd::Moved {
                trusted,
                to,
                from,
                old_host,
            } => self.follow(trusted, to, from, old_host, stop).await,
        }
    }

    /// The host handed the room to `to`: take it over, or dial it until it answers.
    async fn follow(
        &self,
        mut trusted: RoomState,
        to: MemberIdx,
        from: String,
        old_host: Option<PeerId>,
        stop: &mut oneshot::Receiver<()>,
    ) -> Next {
        let me = self.shared.me();
        if to == me {
            let started = Instant::now();
            // The old host and every member get back in on their keys, before any invite
            // exists. Invites die with the host that made them.
            let vouched = trusted.members.values().map(|m| m.peer).chain(old_host);
            let vouched = vouched.collect();
            if promote(&mut trusted, me, 0, AWAY_GRACE.as_millis() as u64).is_err() {
                return self.lost().await;
            }
            return Next::Host {
                state: trusted,
                started,
                vouched,
                from: Some(from),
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
                ON_KEY,
                self.name.clone(),
                MOVE_ATTEMPT,
                None,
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

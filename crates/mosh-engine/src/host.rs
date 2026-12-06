//! Host side: accept loop, handshake, and the actor that owns the room state.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use iroh::Endpoint;
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, StreamKey};
use mosh_core::room::{
    Intent, Reject, RoomState, apply, join, leave, move_host, move_target, tick,
};
use mosh_core::wire::{FrameDecoder, GuestMsg, HostMsg, MAX_QUEUE, RoomSecret, parse_datagram};
use tokio::sync::{mpsc, oneshot, watch};

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::room::Shared;
use crate::router::{Bucket, Out, Router, Sink};
use crate::{RoomEvent, now_ms_since};

/// A new connection must deliver its `Hello` within this time.
const HELLO_DEADLINE: Duration = Duration::from_secs(4);
/// Connections still owing a `Hello`. One more evicts the oldest, so a flood cannot lock out a
/// guest that arrives in between.
const MAX_PENDING: usize = 64;
/// How long a removed member's writer gets to deliver `Kicked` before the host closes the
/// connection itself.
const CLOSE_GRACE: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(250);
const CLOSE_BAD_SECRET: u32 = 1;
const CLOSE_PROTOCOL: u32 = 2;
pub(crate) const CLOSE_KICKED: u32 = 3;
const CLOSE_ROOM_ENDED: u32 = 4;
const CLOSE_REPLACED: u32 = 5;
/// The host handed the room to another member. The reason bytes hold that member's index.
pub const CLOSE_MOVED: u32 = 6;
/// How long a leaving host waits for its guests to read the hand-off and close.
const MOVE_WAIT: Duration = Duration::from_secs(2);
// The burst holds more than a guest's largest share of the queue, MAX_QUEUE / 2, which the app
// enqueues back to back. 20 a second outpaces clicks and queue playback.
const INTENT_RATE: f64 = 20.0;
const INTENT_BURST: f64 = MAX_QUEUE as f64 + 50.0;

/// The host's own member always uses session 0. Guests start at 1.
pub(crate) const LOCAL_SESSION: u64 = 0;

pub(crate) struct JoinReq {
    peer: PeerId,
    name: String,
    addr: PeerAddr,
    conn: Connection,
    ctrl: mpsc::Sender<HostMsg>,
    reply: oneshot::Sender<Result<(MemberIdx, u64), Reject>>,
}

pub(crate) enum HostCmd {
    Join(JoinReq),
    Intent {
        who: MemberIdx,
        session: u64,
        intent: Intent,
    },
    Subscribe {
        who: MemberIdx,
        session: u64,
        keys: Vec<StreamKey>,
    },
    Leave {
        who: MemberIdx,
        session: u64,
    },
    Kick(MemberIdx),
}

struct Ctx {
    secret: RoomSecret,
    host: PeerId,
    router: Arc<Router>,
    cmd: mpsc::Sender<HostCmd>,
}

pub(crate) struct Actor {
    pub endpoint: Endpoint,
    pub router: Arc<Router>,
    pub secret: RoomSecret,
    pub host: PeerId,
    pub me: MemberIdx,
    pub state: RoomState,
    /// Guest commands. Bounded, so a flooding guest waits instead of growing it.
    pub cmd_tx: mpsc::Sender<HostCmd>,
    pub cmd_rx: mpsc::Receiver<HostCmd>,
    /// The host's own commands, kept apart so that guests cannot fill their queue.
    pub local_rx: mpsc::UnboundedReceiver<HostCmd>,
    pub events: mpsc::Sender<RoomEvent>,
    pub shared: Arc<Shared>,
    pub started: Instant,
    pub next_session: u64,
    /// Guests' intent limits, by index and the peer that holds it. See `take_intent_token`.
    pub intent_buckets: HashMap<MemberIdx, (PeerId, Bucket)>,
}

impl Actor {
    /// Runs until `stop` fires or its sender goes. Then the host hands the room to the next member
    /// in line, or ends it for everyone when the handle asked for that or nobody can take over.
    pub async fn run(mut self, stop: &mut oneshot::Receiver<()>) {
        let ctx = Arc::new(Ctx {
            secret: self.secret,
            host: self.host,
            router: self.router.clone(),
            cmd: self.cmd_tx.clone(),
        });
        // Dropping a sender cancels its handshake. A handshake past `Hello` drops the receiver.
        let mut pending: VecDeque<oneshot::Sender<()>> = VecDeque::new();
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let now_ms = now_ms_since(self.started);
            tokio::select! {
                _ = &mut *stop => break,
                _ = ticker.tick() => { tick(&mut self.state, now_ms); }
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { break };
                    let Ok(accepting) = incoming.accept() else { continue };
                    pending.retain(|p| !p.is_closed());
                    if pending.len() >= MAX_PENDING {
                        pending.pop_front();
                    }
                    let (evict, evicted) = oneshot::channel();
                    pending.push_back(evict);
                    tokio::spawn(handshake(accepting, ctx.clone(), evicted));
                }
                cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    self.handle(cmd, now_ms);
                }
                cmd = self.local_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    self.handle(cmd, now_ms);
                }
            }
            self.publish();
        }
        let moved = match self.shared.ends_on_leave() {
            true => None,
            false => self.hand_off().await,
        };
        for sink in self.router.sinks.write().unwrap().drain().map(|(_, s)| s) {
            if let Out::Conn(c) = sink.out
                && moved.is_none()
            {
                c.close(CLOSE_ROOM_ENDED.into(), b"room ended");
            }
        }
        // A joiner still waiting for its Welcome has no state to follow, so it stops. The close
        // code tells it why.
        self.cmd_rx.close();
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            if let HostCmd::Join(req) = cmd {
                match moved {
                    Some(to) => req.conn.close(CLOSE_MOVED.into(), &[to.0]),
                    None => req.conn.close(CLOSE_ROOM_ENDED.into(), b"room ended"),
                }
            }
        }
    }

    /// Hands the room to the first connected member of the line. Every guest gets the snapshot
    /// that names the new host and closes once it has read it, since a close from this side could
    /// discard a snapshot the guest has not read yet. A guest that has not closed after
    /// `MOVE_WAIT` is closed with `CLOSE_MOVED` and the new host's index. Returns the new host, or
    /// `None` when nobody can take over.
    async fn hand_off(&mut self) -> Option<MemberIdx> {
        let to = move_target(&self.state)?;
        move_host(&mut self.state, to).ok()?;
        let conns: Vec<Connection> = self
            .router
            .sinks
            .read()
            .unwrap()
            .values()
            .filter_map(|s| match &s.out {
                Out::Conn(c) => Some(c.clone()),
                Out::Local(_) => None,
            })
            .collect();
        self.publish();
        let deadline = tokio::time::Instant::now() + MOVE_WAIT;
        for c in &conns {
            let _ = tokio::time::timeout_at(deadline, c.closed()).await;
        }
        for c in &conns {
            if c.close_reason().is_none() {
                c.close(CLOSE_MOVED.into(), &[to.0]);
            }
        }
        Some(to)
    }

    /// States are ordered by (term, epoch): a new host's epoch can be lower than its last host's.
    pub(crate) fn publish(&self) {
        self.router.state.send_if_modified(|s| {
            let changed = (s.term, s.epoch) != (self.state.term, self.state.epoch);
            if changed {
                *s = self.state.clone();
            }
            changed
        });
    }

    fn handle(&mut self, cmd: HostCmd, now_ms: u64) {
        match cmd {
            HostCmd::Join(req) => self.handle_join(req),
            HostCmd::Intent {
                who,
                session,
                intent,
            } => {
                if !self.is_current(who, session) {
                    return;
                }
                if who != self.me && !self.take_intent_token(who) {
                    self.router.count_intent_limited();
                    return;
                }
                if let Err(reject) = apply(&mut self.state, who, intent, now_ms) {
                    self.reject(who, reject);
                }
            }
            HostCmd::Subscribe { who, session, keys } => {
                if let Some(s) = self.router.sinks.write().unwrap().get_mut(&who)
                    && s.session == session
                {
                    s.subs = keys.into_iter().collect();
                }
            }
            HostCmd::Leave { who, session } => {
                if self.is_current(who, session) {
                    self.remove(who, CLOSE_ROOM_ENDED, b"left the room");
                }
            }
            HostCmd::Kick(who) => {
                if who == self.me {
                    return;
                }
                let ctrl = self
                    .router
                    .sinks
                    .read()
                    .unwrap()
                    .get(&who)
                    .and_then(|s| s.ctrl.clone());
                if let Some(ctrl) = ctrl {
                    let _ = ctrl.try_send(HostMsg::Kicked);
                    self.remove(who, CLOSE_KICKED, b"kicked");
                }
            }
        }
    }

    /// A bucket outlives its member, so the same peer leaving and rejoining at an index cannot
    /// refill its burst. Another peer who gets the index starts with a full bucket instead of the
    /// one its last holder drained.
    fn take_intent_token(&mut self, who: MemberIdx) -> bool {
        let Some(peer) = self.state.members.get(&who).map(|m| m.peer) else {
            return true; // `apply` refuses a sender that is not in the room
        };
        let now = Instant::now();
        let fresh = || (peer, Bucket::new(INTENT_RATE, INTENT_BURST, now));
        let held = self.intent_buckets.entry(who).or_insert_with(fresh);
        if held.0 != peer {
            *held = fresh();
        }
        held.1.take(now)
    }

    fn is_current(&self, who: MemberIdx, session: u64) -> bool {
        self.router
            .sinks
            .read()
            .unwrap()
            .get(&who)
            .is_some_and(|s| s.session == session)
    }

    /// Drops `who` from the room. A guest's connection closes after `CLOSE_GRACE` even when its
    /// writer is stuck behind flow control, and the close ends every task that serves it.
    fn remove(&mut self, who: MemberIdx, code: u32, reason: &'static [u8]) {
        leave(&mut self.state, who);
        let sink = self.router.sinks.write().unwrap().remove(&who);
        self.router.forget_member(who);
        if let Some(Sink {
            out: Out::Conn(conn),
            ..
        }) = sink
        {
            tokio::spawn(async move {
                tokio::time::sleep(CLOSE_GRACE).await;
                conn.close(code.into(), reason);
            });
        }
    }

    fn reject(&self, who: MemberIdx, reject: Reject) {
        if who == self.me {
            let _ = self.events.try_send(RoomEvent::Rejected(reject));
        } else if let Some(ctrl) = self
            .router
            .sinks
            .read()
            .unwrap()
            .get(&who)
            .and_then(|s| s.ctrl.as_ref())
        {
            let _ = ctrl.try_send(HostMsg::Rejected(reject));
        }
    }

    fn handle_join(&mut self, req: JoinReq) {
        let result = join(&mut self.state, req.peer, req.name, req.addr).map(|idx| {
            let mut sinks = self.router.sinks.write().unwrap();
            self.next_session += 1;
            let session = self.next_session;
            let old = sinks.insert(
                idx,
                Sink {
                    out: Out::Conn(req.conn.clone()),
                    ctrl: Some(req.ctrl),
                    subs: Default::default(),
                    session,
                },
            );
            if let Some(Sink {
                out: Out::Conn(c), ..
            }) = old
            {
                c.close(CLOSE_REPLACED.into(), b"replaced by a newer connection");
            }
            (idx, session)
        });
        // The Welcome is built from the watch, so it must already list the new member.
        self.publish();
        let _ = req.reply.send(result);
    }
}

struct Greeted {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<GuestMsg>,
    peer: PeerId,
    name: String,
    addr: PeerAddr,
}

/// Only the `Hello` runs under the deadline and can be evicted. Once `Join` is queued the task
/// always waits for the answer, so the actor never adds a member that has no reader or writer.
async fn handshake(accepting: Accepting, ctx: Arc<Ctx>, evicted: oneshot::Receiver<()>) {
    let greeted = tokio::select! {
        _ = evicted => return,
        hello = tokio::time::timeout(HELLO_DEADLINE, hello(accepting, &ctx)) => hello,
    };
    let Ok(Ok(Greeted {
        conn,
        mut send,
        recv,
        dec,
        peer,
        name,
        addr,
    })) = greeted
    else {
        return;
    };
    let (ctrl, ctrl_rx) = mpsc::channel(8);
    let (reply, reply_rx) = oneshot::channel();
    let join = JoinReq {
        peer,
        name,
        addr,
        conn: conn.clone(),
        ctrl,
        reply,
    };
    if ctx.cmd.send(HostCmd::Join(join)).await.is_err() {
        return;
    }
    let (idx, session) = match reply_rx.await {
        Ok(Ok(joined)) => joined,
        Ok(Err(reject)) => {
            // Bounded, so a guest that withholds stream credit cannot keep this task alive.
            let _ = tokio::time::timeout(CLOSE_GRACE, async {
                let _ = write_msg(&mut send, &HostMsg::Rejected(reject)).await;
                finish_flush(&mut send).await;
            })
            .await;
            conn.close(CLOSE_PROTOCOL.into(), b"join refused");
            return;
        }
        Err(_) => return,
    };
    tokio::spawn(control_reader(recv, dec, idx, session, ctx.cmd.clone()));
    tokio::spawn(datagram_reader(
        conn.clone(),
        idx,
        session,
        ctx.router.clone(),
    ));
    control_writer(conn, &mut send, idx, ctx.router.state.subscribe(), ctrl_rx).await;
}

async fn hello(accepting: Accepting, ctx: &Ctx) -> Result<Greeted> {
    let conn = accepting.await?;
    let peer = PeerId(*conn.remote_id().as_bytes());
    let (send, mut recv) = conn.accept_bi().await?;
    let mut dec = FrameDecoder::<GuestMsg>::new();
    let Some(GuestMsg::Hello { secret, name, addr }) = read_msg(&mut recv, &mut dec).await? else {
        conn.close(CLOSE_PROTOCOL.into(), b"expected hello");
        bail!("first message was not Hello");
    };
    if !secret.ct_eq(&ctx.secret) || peer == ctx.host {
        conn.close(CLOSE_BAD_SECRET.into(), b"bad secret");
        bail!("bad secret");
    }
    Ok(Greeted {
        conn,
        send,
        recv,
        dec,
        peer,
        name,
        addr,
    })
}

async fn control_reader(
    mut recv: RecvStream,
    mut dec: FrameDecoder<GuestMsg>,
    who: MemberIdx,
    session: u64,
    cmd: mpsc::Sender<HostCmd>,
) {
    loop {
        let msg = match read_msg(&mut recv, &mut dec).await {
            Ok(Some(GuestMsg::Intent(intent))) => HostCmd::Intent {
                who,
                session,
                intent,
            },
            Ok(Some(GuestMsg::Subscribe(keys))) => HostCmd::Subscribe { who, session, keys },
            // Bye, a repeated Hello, a decode error or a closed stream all end the session.
            _ => break,
        };
        if cmd.send(msg).await.is_err() {
            return;
        }
    }
    let _ = cmd.send(HostCmd::Leave { who, session }).await;
}

async fn datagram_reader(conn: Connection, who: MemberIdx, session: u64, router: Arc<Router>) {
    while let Ok(dg) = conn.read_datagram().await {
        match parse_datagram(&dg) {
            // The header's member byte is ignored: `who` comes from the connection.
            Ok((h, payload)) => router.forward(who, session, h.source, h.seq, payload),
            Err(_) => router.count_malformed(),
        }
    }
}

/// Writes the welcome, then the latest snapshot after each change. A slow guest skips snapshots
/// instead of queueing them.
async fn control_writer(
    conn: Connection,
    send: &mut SendStream,
    you: MemberIdx,
    mut state_rx: watch::Receiver<RoomState>,
    mut ctrl_rx: mpsc::Receiver<HostMsg>,
) {
    let welcome = HostMsg::Welcome {
        you,
        state: state_rx.borrow_and_update().clone(),
    };
    if write_msg(send, &welcome).await.is_err() {
        return;
    }
    loop {
        let msg = tokio::select! {
            changed = state_rx.changed() => {
                if changed.is_err() { break }
                HostMsg::State(state_rx.borrow_and_update().clone())
            }
            m = ctrl_rx.recv() => match m {
                Some(m) => m,
                // The sink was removed. Whoever removed it closes the connection with the right
                // code: `Actor::remove` after its grace period, or the replacing join at once.
                None => return,
            },
            _ = conn.closed() => return,
        };
        let kicked = msg == HostMsg::Kicked;
        if write_msg(send, &msg).await.is_err() {
            return;
        }
        if kicked {
            finish_flush(send).await;
            conn.close(CLOSE_KICKED.into(), b"kicked");
            return;
        }
    }
    conn.close(CLOSE_ROOM_ENDED.into(), b"left the room");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Relays, bind};
    use iroh::SecretKey;
    use mosh_core::wire::ALPN;

    /// The actor may answer a queued join late. The handshake must still be waiting for the
    /// answer, or the actor would add a member that has no reader or writer.
    #[tokio::test]
    async fn a_join_answered_after_the_hello_deadline_still_completes() {
        let host_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let guest_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let secret = RoomSecret([1; 16]);
        let (cmd, mut cmd_rx) = mpsc::channel(1);
        let host = PeerId(*host_ep.id().as_bytes());
        // A Welcome only parses when its state names a host that is in the room.
        let mut state = RoomState::default();
        join(&mut state, host, "host".into(), PeerAddr::default()).unwrap();
        let ctx = Arc::new(Ctx {
            secret,
            host,
            router: Arc::new(Router::new(watch::channel(state).0)),
            cmd,
        });
        let addr = host_ep.addr();
        tokio::spawn(async move {
            let accepting = host_ep.accept().await.unwrap().accept().unwrap();
            let (_evict, evicted) = oneshot::channel();
            handshake(accepting, ctx, evicted).await;
            drop(host_ep);
        });
        let conn = guest_ep.connect(addr, ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let hello = GuestMsg::Hello {
            secret,
            name: "ann".into(),
            addr: PeerAddr::default(),
        };
        write_msg(&mut send, &hello).await.unwrap();
        let Some(HostCmd::Join(req)) = cmd_rx.recv().await else {
            panic!("expected a join");
        };
        tokio::time::sleep(HELLO_DEADLINE + Duration::from_millis(500)).await;
        let answered = req.reply.send(Ok((MemberIdx(1), 1)));
        assert!(answered.is_ok(), "the handshake gave up on a queued join");
        let mut dec = FrameDecoder::<HostMsg>::new();
        let welcome = tokio::time::timeout(Duration::from_secs(2), read_msg(&mut recv, &mut dec))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            welcome,
            Some(HostMsg::Welcome {
                you: MemberIdx(1),
                ..
            })
        ));
    }
}

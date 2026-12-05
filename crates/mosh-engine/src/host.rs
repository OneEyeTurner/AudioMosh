//! Host side: accept loop, handshake, and the actor that owns the room state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use iroh::Endpoint;
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream};
use mosh_core::ids::{MemberIdx, PeerId, StreamKey};
use mosh_core::room::{Intent, Reject, RoomState, apply, join, leave, tick};
use mosh_core::wire::{FrameDecoder, GuestMsg, HostMsg, RoomSecret, parse_datagram};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::router::{Out, Router, Sink};
use crate::{RoomEvent, now_ms_since};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HANDSHAKES: usize = 16;
const TICK: Duration = Duration::from_millis(250);
const CLOSE_BAD_SECRET: u32 = 1;
const CLOSE_PROTOCOL: u32 = 2;
const CLOSE_KICKED: u32 = 3;
const CLOSE_ROOM_ENDED: u32 = 4;
const CLOSE_REPLACED: u32 = 5;

/// The host's own member always uses session 0. Guests start at 1.
pub(crate) const LOCAL_SESSION: u64 = 0;

pub(crate) struct JoinReq {
    peer: PeerId,
    name: String,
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
    pub cmd_tx: mpsc::Sender<HostCmd>,
    pub cmd_rx: mpsc::Receiver<HostCmd>,
    pub events: mpsc::Sender<RoomEvent>,
    pub started: Instant,
    pub next_session: u64,
}

impl Actor {
    pub async fn run(mut self, mut stop: oneshot::Receiver<()>) {
        let ctx = Arc::new(Ctx {
            secret: self.secret,
            host: self.host,
            router: self.router.clone(),
            cmd: self.cmd_tx.clone(),
        });
        let handshakes = Arc::new(Semaphore::new(MAX_HANDSHAKES));
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let now_ms = now_ms_since(self.started);
            tokio::select! {
                _ = &mut stop => break,
                _ = ticker.tick() => { tick(&mut self.state, now_ms); }
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { break };
                    let Ok(permit) = handshakes.clone().try_acquire_owned() else {
                        incoming.refuse();
                        continue;
                    };
                    let Ok(accepting) = incoming.accept() else { continue };
                    let ctx = ctx.clone();
                    tokio::spawn(async move { handshake(accepting, ctx, permit).await });
                }
                cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    self.handle(cmd, now_ms);
                }
            }
            self.publish();
        }
        for sink in self.router.sinks.write().unwrap().drain().map(|(_, s)| s) {
            if let Out::Conn(c) = sink.out {
                c.close(CLOSE_ROOM_ENDED.into(), b"room ended");
            }
        }
        self.endpoint.close().await;
    }

    fn publish(&self) {
        self.router.state.send_if_modified(|s| {
            let changed = s.epoch != self.state.epoch;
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
                    self.remove(who);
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
                    // The writer flushes `Kicked` and closes. If its queue is full, closing the
                    // sink below drops the sender and the writer closes the connection anyway.
                    let _ = ctrl.try_send(HostMsg::Kicked);
                    self.remove(who);
                }
            }
        }
    }

    fn is_current(&self, who: MemberIdx, session: u64) -> bool {
        self.router
            .sinks
            .read()
            .unwrap()
            .get(&who)
            .is_some_and(|s| s.session == session)
    }

    fn remove(&mut self, who: MemberIdx) {
        leave(&mut self.state, who);
        self.router.sinks.write().unwrap().remove(&who);
        self.router.forget_member(who);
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
        let result = join(&mut self.state, req.peer, req.name).map(|idx| {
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
        if result.is_err() {
            req.conn.close(CLOSE_PROTOCOL.into(), b"join refused");
        }
        // The Welcome is built from the watch, so it must already list the new member.
        self.publish();
        let _ = req.reply.send(result);
    }
}

struct Joined {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<GuestMsg>,
    idx: MemberIdx,
    session: u64,
    ctrl_rx: mpsc::Receiver<HostMsg>,
}

async fn handshake(accepting: Accepting, ctx: Arc<Ctx>, permit: OwnedSemaphorePermit) {
    let joined = tokio::time::timeout(HELLO_TIMEOUT, hello(accepting, &ctx)).await;
    drop(permit);
    let Ok(Ok(j)) = joined else { return };
    let Joined {
        conn,
        mut send,
        recv,
        dec,
        idx,
        session,
        ctrl_rx,
    } = j;
    tokio::spawn(control_reader(recv, dec, idx, session, ctx.cmd.clone()));
    tokio::spawn(datagram_reader(
        conn.clone(),
        idx,
        session,
        ctx.router.clone(),
    ));
    control_writer(conn, &mut send, idx, ctx.router.state.subscribe(), ctrl_rx).await;
}

async fn hello(accepting: Accepting, ctx: &Ctx) -> Result<Joined> {
    let conn = accepting.await?;
    let peer = PeerId(*conn.remote_id().as_bytes());
    let (mut send, mut recv) = conn.accept_bi().await?;
    let mut dec = FrameDecoder::<GuestMsg>::new();
    let Some(GuestMsg::Hello { secret, name }) = read_msg(&mut recv, &mut dec).await? else {
        conn.close(CLOSE_PROTOCOL.into(), b"expected hello");
        bail!("first message was not Hello");
    };
    if !secret.ct_eq(&ctx.secret) || peer == ctx.host {
        conn.close(CLOSE_BAD_SECRET.into(), b"bad secret");
        bail!("bad secret");
    }
    let (ctrl, ctrl_rx) = mpsc::channel(8);
    let (reply, reply_rx) = oneshot::channel();
    ctx.cmd
        .send(HostCmd::Join(JoinReq {
            peer,
            name,
            conn: conn.clone(),
            ctrl,
            reply,
        }))
        .await?;
    match reply_rx.await? {
        Ok((idx, session)) => Ok(Joined {
            conn,
            send,
            recv,
            dec,
            idx,
            session,
            ctrl_rx,
        }),
        Err(reject) => {
            let _ = write_msg(&mut send, &HostMsg::Rejected(reject.clone())).await;
            finish_flush(&mut send).await;
            conn.close(CLOSE_PROTOCOL.into(), b"join refused");
            bail!("join refused: {reject}")
        }
    }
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
                None => break,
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

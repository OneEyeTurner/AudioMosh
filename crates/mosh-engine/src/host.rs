//! Host side: accept loop, handshake, and the actor that owns the room state.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use iroh::Endpoint;
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::invite::{
    Door, DoorList, Gate, InviteError, InviteId, InviteInfo, InvitePolicy, InviteToken, Knock,
    KnockId, Refusal,
};
use mosh_core::playing::{self, Board, Playing, Shown};
use mosh_core::room::{
    Intent, Reject, RoomState, apply, join, leave, move_host, move_target, tick,
};
use mosh_core::wire::{
    FrameDecoder, GuestMsg, HostMsg, MAX_QUEUE, MAX_SOURCES_PER_MEMBER, parse_datagram,
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::room::Shared;
use crate::router::{Bucket, Out, Router, Sink};
use crate::{RoomEvent, RoomTicket, now_ms_since};

/// A new connection must deliver its `Hello` within this time.
const HELLO_DEADLINE: Duration = Duration::from_secs(4);
/// Connections still owing a `Hello`. One more evicts the oldest, so a flood cannot lock out a
/// guest that arrives in between.
const MAX_PENDING: usize = 64;
/// How long a removed member's writer gets to deliver `Kicked` before the host closes the
/// connection itself.
const CLOSE_GRACE: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(250);
/// The token matches no invite, or the key is the host's own. No message comes with it.
pub(crate) const CLOSE_UNKNOWN_INVITE: u32 = 1;
const CLOSE_PROTOCOL: u32 = 2;
pub(crate) const CLOSE_KICKED: u32 = 3;
pub(crate) const CLOSE_ROOM_ENDED: u32 = 4;
pub(crate) const CLOSE_REPLACED: u32 = 5;
/// The host handed the room to another member. The reason bytes hold that member's index. A
/// guest that is still joining or knocking has no state to follow, so it ends its join.
pub const CLOSE_MOVED: u32 = 6;
/// How long a leaving host waits for its guests to read the hand-off and close.
const MOVE_WAIT: Duration = Duration::from_secs(2);
// The burst holds more than a guest's largest share of the queue, MAX_QUEUE / 2, which the app
// enqueues back to back. 20 a second outpaces clicks and queue playback.
const INTENT_RATE: f64 = 20.0;
const INTENT_BURST: f64 = MAX_QUEUE as f64 + 50.0;
// A member's watcher sends a song at most every 2 s for each of its shares, and all of them at
// once to a new host. Faster songs wait at the reader, so none is lost and no guest can fill the
// command queue with art or multiply the board's limit with fresh shares.
const SONG_RATE: f64 = MAX_SOURCES_PER_MEMBER as f64 / 2.0;
const SONG_BURST: f64 = 2.0 * MAX_SOURCES_PER_MEMBER as f64;

/// The host's own member always uses session 0. Guests start at 1.
pub(crate) const LOCAL_SESSION: u64 = 0;

/// The clock the gate runs on: Unix milliseconds that never jump. See [`wall_clock`].
pub(crate) type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The wall time when the room started plus the monotonic time since, so a change to the
/// system clock while the room is open moves no invite's expiry. The gate never lets its clock
/// run backwards, so a jump forward would expire every invite for good.
pub(crate) fn wall_clock() -> Clock {
    let start = Instant::now();
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    Arc::new(move || unix + start.elapsed().as_millis() as u64)
}

/// What the host's UI shows of its door: no tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateView {
    /// Every invite record, oldest first.
    pub invites: Vec<InviteInfo>,
    /// The guests waiting, oldest first.
    pub knocks: Vec<Knock>,
    /// The devices the host admitted by hand, in this room or an earlier one, for the app to
    /// save.
    pub known: Vec<PeerId>,
}

/// A connection whose `Hello` passed the door list, handed to the actor.
pub(crate) struct Arrival {
    peer: PeerId,
    name: String,
    addr: PeerAddr,
    invite: InviteToken,
    conn: Connection,
    ctrl: mpsc::Sender<HostMsg>,
    reply: oneshot::Sender<Answer>,
}

/// The actor's answer to an [`Arrival`], and to a knock.
pub(crate) enum Answer {
    Joined(MemberIdx, u64),
    Rejected(Reject),
    /// No invite matches: close without a word.
    Unknown,
    /// Tell the guest it is knocking and wait for the final answer, which is never another
    /// `Knocking`.
    Knocking(KnockId, oneshot::Receiver<Answer>),
    /// The same device knocked again, or joined another way.
    Replaced,
}

impl From<Refusal> for Answer {
    fn from(r: Refusal) -> Answer {
        r.reject().map_or(Answer::Unknown, Answer::Rejected)
    }
}

/// A knock's connection while the host decides.
pub(crate) struct Waiting {
    addr: PeerAddr,
    conn: Connection,
    ctrl: mpsc::Sender<HostMsg>,
    reply: oneshot::Sender<Answer>,
}

pub(crate) enum HostCmd {
    Arrive(Arrival),
    /// The handshake task of a knock gave up: its guest left or its connection closed.
    CancelKnock(KnockId),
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
    Playing {
        who: MemberIdx,
        session: u64,
        source: SourceId,
        playing: Option<Playing>,
    },
    Leave {
        who: MemberIdx,
        session: u64,
    },
    Kick(MemberIdx),
    Invite {
        policy: InvitePolicy,
        label: Option<String>,
        reply: oneshot::Sender<Result<(InviteId, RoomTicket), InviteError>>,
    },
    InviteLink {
        id: InviteId,
        reply: oneshot::Sender<Option<RoomTicket>>,
    },
    Revoke(InviteId),
    RevokeAll,
    SetApproval {
        id: InviteId,
        approval: bool,
    },
    Admit(KnockId),
    Deny(KnockId),
    SetKnown(Vec<PeerId>),
}

struct Ctx {
    door: watch::Receiver<DoorList>,
    clock: Clock,
    host: PeerId,
    router: Arc<Router>,
    cmd: mpsc::Sender<HostCmd>,
}

pub(crate) struct Actor {
    pub endpoint: Endpoint,
    pub router: Arc<Router>,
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
    pub gate: Gate,
    pub clock: Clock,
    pub waiting: HashMap<KnockId, Waiting>,
    /// What the handshake checks before it hands a connection over.
    pub door: watch::Sender<DoorList>,
    pub gate_view: watch::Sender<GateView>,
    /// The gate changed, or its clock moved, since the door list and view were published. Each
    /// tick sets it, so expiry shows within a tick, and the publish skips unchanged values.
    pub gate_dirty: bool,
    /// The members' keys in the last door list.
    pub door_members: Vec<PeerId>,
    /// What each share plays, at most one change per share every 2 s.
    pub board: Board,
}

impl Actor {
    /// Runs until `stop` fires or its sender goes. Then the host hands the room to the next member
    /// in line, or ends it for everyone when the handle asked for that or nobody can take over.
    pub async fn run(mut self, stop: &mut oneshot::Receiver<()>) {
        self.publish_gate();
        let ctx = Arc::new(Ctx {
            door: self.door.subscribe(),
            clock: self.clock.clone(),
            host: self.host,
            router: self.router.clone(),
            cmd: self.cmd_tx.clone(),
        });
        // Dropping a sender cancels its handshake. A handshake past `Hello` drops the receiver.
        let mut pending: VecDeque<oneshot::Sender<()>> = VecDeque::new();
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            // Each arm reads the clock once it wakes: a wait can last a whole tick.
            tokio::select! {
                _ = &mut *stop => break,
                _ = ticker.tick() => {
                    let now_ms = now_ms_since(self.started);
                    tick(&mut self.state, now_ms);
                    self.tick_gate();
                    self.board.tick(now_ms);
                }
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
                    self.handle(cmd, now_ms_since(self.started));
                }
                cmd = self.local_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    self.handle(cmd, now_ms_since(self.started));
                }
            }
            self.board.retain(&self.state);
            self.publish();
            self.publish_playing();
            self.publish_gate();
        }
        let moved = match self.shared.ends_on_leave() {
            true => None,
            false => self.hand_off().await,
        };
        // A guest that is knocking or still waiting for its Welcome has no state to follow, so
        // it stops. The close code tells it why.
        let close = |c: &Connection| match moved {
            Some(to) => c.close(CLOSE_MOVED.into(), &[to.0]),
            None => c.close(CLOSE_ROOM_ENDED.into(), b"room ended"),
        };
        for (_, w) in self.waiting.drain() {
            close(&w.conn);
        }
        for sink in self.router.sinks.write().unwrap().drain().map(|(_, s)| s) {
            if let Out::Conn(c) = sink.out
                && moved.is_none()
            {
                c.close(CLOSE_ROOM_ENDED.into(), b"room ended");
            }
        }
        self.cmd_rx.close();
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            if let HostCmd::Arrive(a) = cmd {
                close(&a.conn);
            }
        }
        // This member no longer hosts, so it has no invites or knocks to show.
        self.gate_view.send_replace(GateView::default());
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

    /// After `publish`, so a writer that sees a share's entry can already see the state that
    /// lists it.
    pub(crate) fn publish_playing(&self) {
        self.router
            .playing
            .send_if_modified(|s| replace_if_changed(s, self.board.shown().clone()));
    }

    /// Publishes the door list and the gate's view when they may have changed.
    fn publish_gate(&mut self) {
        let members = self.member_keys();
        if !self.gate_dirty && members == self.door_members {
            return;
        }
        let list = self.gate.door_list(&members);
        self.door.send_if_modified(|d| replace_if_changed(d, list));
        let view = GateView {
            invites: self.gate.invites((self.clock)()),
            knocks: self.gate.knocks().to_vec(),
            known: self.gate.known(),
        };
        self.gate_view
            .send_if_modified(|v| replace_if_changed(v, view));
        self.door_members = members;
        self.gate_dirty = false;
    }

    fn member_keys(&self) -> Vec<PeerId> {
        self.state.members.values().map(|m| m.peer).collect()
    }

    /// Times out knocks, and drops those whose handshake task is gone.
    fn tick_gate(&mut self) {
        for k in self.gate.tick((self.clock)()) {
            self.answer_knock(k.id, Answer::Rejected(Reject::KnockTimeout));
        }
        let gone: Vec<KnockId> = self
            .waiting
            .iter()
            .filter(|(_, w)| w.reply.is_closed())
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.gate.cancel(id);
            self.waiting.remove(&id);
        }
        self.gate_dirty = true;
    }

    /// Sends a knock its final answer and forgets its connection.
    fn answer_knock(&mut self, id: KnockId, answer: Answer) {
        if let Some(w) = self.waiting.remove(&id) {
            let _ = w.reply.send(answer);
        }
    }

    fn handle(&mut self, cmd: HostCmd, now_ms: u64) {
        match cmd {
            HostCmd::Arrive(a) => self.arrive(a),
            HostCmd::CancelKnock(id) => {
                self.gate.cancel(id);
                self.waiting.remove(&id);
                self.gate_dirty = true;
            }
            HostCmd::Invite {
                policy,
                label,
                reply,
            } => {
                // Followers dial a new host with the all-zero token, so no invite ever has it.
                let token = loop {
                    let t: [u8; 16] = rand::random();
                    if t != [0; 16] {
                        break InviteToken(t);
                    }
                };
                let made = self
                    .gate
                    .create(token, policy, label, (self.clock)())
                    .map(|id| (id, RoomTicket::for_host(&self.endpoint.addr(), token)));
                self.gate_dirty = true;
                let _ = reply.send(made);
            }
            HostCmd::InviteLink { id, reply } => {
                let ticket = self
                    .gate
                    .token(id, (self.clock)())
                    .map(|token| RoomTicket::for_host(&self.endpoint.addr(), token));
                let _ = reply.send(ticket);
            }
            HostCmd::Revoke(id) => {
                let members = self.member_keys();
                for k in self.gate.revoke(id, &members) {
                    self.answer_knock(k.id, Answer::Rejected(Reject::InviteRevoked));
                }
                self.gate_dirty = true;
            }
            HostCmd::RevokeAll => {
                let members = self.member_keys();
                for k in self.gate.revoke_all(&members) {
                    self.answer_knock(k.id, Answer::Rejected(Reject::InviteRevoked));
                }
                self.gate_dirty = true;
            }
            HostCmd::SetApproval { id, approval } => {
                let members = self.member_keys();
                self.gate.set_approval(id, approval, &members);
                self.gate_dirty = true;
            }
            HostCmd::Admit(id) => self.admit(id),
            HostCmd::Deny(id) => {
                if let Some(k) = self.gate.deny(id, (self.clock)()) {
                    self.answer_knock(k.id, Answer::Rejected(Reject::NotAdmitted));
                }
                self.gate_dirty = true;
            }
            HostCmd::SetKnown(devices) => {
                self.gate.set_known(devices);
                self.gate_dirty = true;
            }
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
            HostCmd::Playing {
                who,
                session,
                source,
                playing,
            } => {
                let key = StreamKey {
                    member: who,
                    source,
                };
                // Only the share's owner, for a live share the room lists.
                if self.is_current(who, session)
                    && playing::may_carry(source)
                    && self.state.is_published(key)
                {
                    self.board.offer(key, playing, now_ms);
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
                // A member away after a host change has no sink yet. It goes too, and its device
                // loses the vouch that would let it back in.
                let Some(peer) = self.state.members.get(&who).map(|m| m.peer) else {
                    return;
                };
                self.gate.kicked(peer);
                self.gate_dirty = true;
                let ctrl = self
                    .router
                    .sinks
                    .read()
                    .unwrap()
                    .get(&who)
                    .and_then(|s| s.ctrl.clone());
                if let Some(ctrl) = ctrl {
                    let _ = ctrl.try_send(HostMsg::Kicked);
                }
                self.remove(who, CLOSE_KICKED, b"kicked");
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

    /// Asks the gate how a connection gets in, and answers its handshake task.
    fn arrive(&mut self, a: Arrival) {
        let Arrival {
            peer,
            name,
            addr,
            invite,
            conn,
            ctrl,
            reply,
        } = a;
        let now = (self.clock)();
        let members = self.member_keys();
        self.gate_dirty = true;
        // The handshake closes the host's own key first. If one got here, its join would take
        // over the host's own member.
        let answer = if peer == self.host {
            Answer::Unknown
        } else {
            match self.gate.enter(&invite, peer, &members, now) {
                Err(r) => r.into(),
                Ok(Door::Rejoin) => self.add(peer, name, addr, conn, ctrl, None),
                Ok(Door::Join(id)) => self.add(peer, name, addr, conn, ctrl, Some(id)),
                Ok(Door::Knock(id)) => match self.gate.knock(peer, name, id, now) {
                    Err(r) => r.into(),
                    Ok((knock, replaced)) => {
                        if let Some(old) = replaced {
                            self.answer_knock(old.id, Answer::Replaced);
                        }
                        let (tx, rx) = oneshot::channel();
                        self.waiting.insert(
                            knock,
                            Waiting {
                                addr,
                                conn,
                                ctrl,
                                reply: tx,
                            },
                        );
                        Answer::Knocking(knock, rx)
                    }
                },
            }
        };
        // The handshake task waits for this answer, so it is gone only if it panicked.
        if let Err(answer) = reply.send(answer) {
            self.undo(answer);
        }
    }

    fn admit(&mut self, id: KnockId) {
        // A knock whose guest has gone is dropped, not admitted.
        if self.waiting.get(&id).is_none_or(|w| w.reply.is_closed()) {
            self.gate.cancel(id);
            self.waiting.remove(&id);
            self.gate_dirty = true;
            return;
        }
        let (Some(knock), Some(w)) = (self.gate.admit(id), self.waiting.remove(&id)) else {
            return;
        };
        self.gate_dirty = true;
        let answer = self.add(
            knock.peer,
            knock.name.clone(),
            w.addr,
            w.conn,
            w.ctrl,
            Some(knock.invite),
        );
        if let Answer::Rejected(reason) = &answer {
            let _ = self.events.try_send(RoomEvent::AdmitFailed {
                name: knock.name,
                reason: reason.clone(),
            });
        }
        // The guest may have left in this moment: then its handshake task sends a `Leave` if
        // it saw the answer, and the member is removed here if it did not.
        if let Err(answer) = w.reply.send(answer) {
            self.undo(answer);
        }
    }

    /// Takes back an answer that never reached its handshake task.
    fn undo(&mut self, answer: Answer) {
        match answer {
            Answer::Joined(who, session) if self.is_current(who, session) => {
                self.remove(who, CLOSE_ROOM_ENDED, b"left the room");
            }
            Answer::Knocking(id, _) => {
                self.gate.cancel(id);
                self.waiting.remove(&id);
            }
            _ => {}
        }
    }

    /// Joins `peer` to the room as a member with a fresh session. `via` is the invite it came
    /// through, `None` for a device that rejoins.
    fn add(
        &mut self,
        peer: PeerId,
        name: String,
        addr: PeerAddr,
        conn: Connection,
        ctrl: mpsc::Sender<HostMsg>,
        via: Option<InviteId>,
    ) -> Answer {
        let idx = match join(&mut self.state, peer, name, addr) {
            Ok(idx) => idx,
            Err(reject) => return Answer::Rejected(reject),
        };
        for k in self.gate.joined(peer, via) {
            // The device's own knock through another invite, or a knock that this join left
            // with no use.
            let answer = if k.peer == peer {
                Answer::Replaced
            } else {
                Answer::Rejected(Reject::InviteUsedUp)
            };
            self.answer_knock(k.id, answer);
        }
        self.gate_dirty = true;
        self.next_session += 1;
        let session = self.next_session;
        let old = self.router.sinks.write().unwrap().insert(
            idx,
            Sink {
                out: Out::Conn(conn),
                ctrl: Some(ctrl),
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
        // The Welcome is built from the watch, so it must already list the new member.
        self.publish();
        Answer::Joined(idx, session)
    }
}

fn replace_if_changed<T: PartialEq>(slot: &mut T, new: T) -> bool {
    let changed = *slot != new;
    if changed {
        *slot = new;
    }
    changed
}

struct Greeted {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<GuestMsg>,
    peer: PeerId,
    name: String,
    addr: PeerAddr,
    invite: InviteToken,
}

/// Only the `Hello` and the door list run under the deadline and can be evicted. Once the
/// arrival is queued the task always waits for the answer, so the actor never adds a member
/// that has no reader or writer.
async fn handshake(accepting: Accepting, ctx: Arc<Ctx>, evicted: oneshot::Receiver<()>) {
    let greeted = tokio::select! {
        _ = evicted => return,
        hello = tokio::time::timeout(HELLO_DEADLINE, hello(accepting, &ctx)) => hello,
    };
    let Ok(Ok(Greeted {
        conn,
        mut send,
        mut recv,
        mut dec,
        peer,
        name,
        addr,
        invite,
    })) = greeted
    else {
        return;
    };
    let (ctrl, ctrl_rx) = mpsc::channel(8);
    let (reply, reply_rx) = oneshot::channel();
    let arrival = Arrival {
        peer,
        name,
        addr,
        invite,
        conn: conn.clone(),
        ctrl,
        reply,
    };
    if ctx.cmd.send(HostCmd::Arrive(arrival)).await.is_err() {
        return;
    }
    let answer = match reply_rx.await {
        Ok(Answer::Knocking(id, last)) => {
            match wait_for_host(&conn, &mut send, &mut recv, &mut dec, id, last, &ctx).await {
                Some(answer) => answer,
                None => return,
            }
        }
        Ok(answer) => answer,
        Err(_) => return,
    };
    let (idx, session) = match answer {
        Answer::Joined(idx, session) => (idx, session),
        Answer::Rejected(reject) => return refuse(&conn, &mut send, reject).await,
        Answer::Unknown => {
            conn.close(CLOSE_UNKNOWN_INVITE.into(), b"unknown invite");
            return;
        }
        Answer::Replaced => {
            conn.close(CLOSE_REPLACED.into(), b"replaced by a newer connection");
            return;
        }
        // The actor never answers a knock with another knock.
        Answer::Knocking(..) => {
            conn.close(CLOSE_PROTOCOL.into(), b"knocked twice");
            return;
        }
    };
    tokio::spawn(control_reader(recv, dec, idx, session, ctx.cmd.clone()));
    tokio::spawn(datagram_reader(
        conn.clone(),
        idx,
        session,
        ctx.router.clone(),
    ));
    let watches = Watches {
        state: ctx.router.state.subscribe(),
        playing: ctx.router.playing.subscribe(),
    };
    control_writer(conn, &mut send, idx, watches, ctrl_rx).await;
}

/// Tells the guest it is knocking, then waits for the host's answer while watching the guest:
/// anything it sends, `Bye` included, or its connection closing ends the knock. `None` means
/// the knock ended without an answer to deliver.
async fn wait_for_host(
    conn: &Connection,
    send: &mut SendStream,
    recv: &mut RecvStream,
    dec: &mut FrameDecoder<GuestMsg>,
    id: KnockId,
    mut last: oneshot::Receiver<Answer>,
    ctx: &Ctx,
) -> Option<Answer> {
    let told = tokio::time::timeout(CLOSE_GRACE, write_msg(send, &HostMsg::Knocking)).await;
    if matches!(told, Ok(Ok(()))) {
        tokio::select! {
            // A dropped sender means the room ended. The actor closes the connection then,
            // and the close below makes sure of it.
            answer = &mut last => if let Ok(answer) = answer {
                return Some(answer);
            },
            _ = read_msg(recv, dec) => {}
            _ = conn.closed() => {}
        }
    }
    // The host may have admitted the guest in this very moment. Closing the channel settles
    // it: either the admission is here to undo, or the actor's send fails and it undoes it.
    last.close();
    match last.try_recv() {
        Ok(Answer::Joined(who, session)) => {
            let _ = ctx.cmd.send(HostCmd::Leave { who, session }).await;
        }
        Ok(_) => {}
        Err(_) => {
            let _ = ctx.cmd.send(HostCmd::CancelKnock(id)).await;
        }
    }
    conn.close(CLOSE_PROTOCOL.into(), b"knock ended");
    None
}

/// Sends `reject` and closes. Bounded, so a guest that withholds stream credit cannot keep the
/// task alive.
async fn refuse(conn: &Connection, send: &mut SendStream, reject: Reject) {
    let _ = tokio::time::timeout(CLOSE_GRACE, async {
        let _ = write_msg(send, &HostMsg::Rejected(reject)).await;
        finish_flush(send).await;
    })
    .await;
    conn.close(CLOSE_PROTOCOL.into(), b"join refused");
}

/// Reads the `Hello` and checks it against the door list, so a made-up token is closed here,
/// still under the deadline and evictable, and never reaches the actor's queue.
async fn hello(accepting: Accepting, ctx: &Ctx) -> Result<Greeted> {
    let conn = accepting.await?;
    let peer = PeerId(*conn.remote_id().as_bytes());
    let (mut send, mut recv) = conn.accept_bi().await?;
    let mut dec = FrameDecoder::<GuestMsg>::new();
    let Some(GuestMsg::Hello { invite, name, addr }) = read_msg(&mut recv, &mut dec).await? else {
        conn.close(CLOSE_PROTOCOL.into(), b"expected hello");
        bail!("first message was not Hello");
    };
    let checked = if peer == ctx.host {
        Err(Refusal::Unknown)
    } else {
        let now = (ctx.clock)();
        ctx.door.borrow().check(&invite, &peer, now)
    };
    if let Err(refusal) = checked {
        match refusal.reject() {
            Some(reject) => refuse(&conn, &mut send, reject).await,
            None => conn.close(CLOSE_UNKNOWN_INVITE.into(), b"unknown invite"),
        }
        bail!("turned away at the door: {refusal}");
    }
    Ok(Greeted {
        conn,
        send,
        recv,
        dec,
        peer,
        name,
        addr,
        invite,
    })
}

async fn control_reader(
    mut recv: RecvStream,
    mut dec: FrameDecoder<GuestMsg>,
    who: MemberIdx,
    session: u64,
    cmd: mpsc::Sender<HostCmd>,
) {
    let mut songs = Bucket::new(SONG_RATE, SONG_BURST, Instant::now());
    loop {
        let msg = match read_msg(&mut recv, &mut dec).await {
            Ok(Some(GuestMsg::Intent(intent))) => HostCmd::Intent {
                who,
                session,
                intent,
            },
            Ok(Some(GuestMsg::Subscribe(keys))) => HostCmd::Subscribe { who, session, keys },
            Ok(Some(GuestMsg::Playing(source, playing))) => {
                while !songs.take(Instant::now()) {
                    tokio::time::sleep(Duration::from_secs_f64(1.0 / SONG_RATE)).await;
                }
                HostCmd::Playing {
                    who,
                    session,
                    source,
                    playing,
                }
            }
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

/// What a guest's writer follows.
struct Watches {
    state: watch::Receiver<RoomState>,
    playing: watch::Receiver<Shown>,
}

/// The `Playing` messages that bring a guest that was sent `sent` up to `now`, and `sent`
/// updated to match. Entries are told apart by their allocation: the board makes a new one for
/// every change.
fn playing_changes(sent: &mut HashMap<StreamKey, Arc<Playing>>, now: &Shown) -> Vec<HostMsg> {
    let mut out: Vec<HostMsg> = sent
        .keys()
        .filter(|k| !now.contains_key(k))
        .map(|k| HostMsg::Playing(*k, None))
        .collect();
    sent.retain(|k, _| now.contains_key(k));
    for (k, p) in now {
        if sent.get(k).is_none_or(|old| !Arc::ptr_eq(old, p)) {
            sent.insert(*k, p.clone());
            out.push(HostMsg::Playing(*k, Some((**p).clone())));
        }
    }
    out
}

/// Writes the welcome, then the latest snapshot after each change, and what each share plays
/// whenever that changes. A slow guest skips snapshots and songs instead of queueing them. A
/// snapshot always goes before a song, so a guest never hears of a song before the state that
/// lists its share.
async fn control_writer(
    conn: Connection,
    send: &mut SendStream,
    you: MemberIdx,
    w: Watches,
    mut ctrl_rx: mpsc::Receiver<HostMsg>,
) {
    let Watches {
        state: mut state_rx,
        playing: mut playing_rx,
    } = w;
    let welcome = HostMsg::Welcome {
        you,
        state: state_rx.borrow_and_update().clone(),
    };
    if write_msg(send, &welcome).await.is_err() {
        return;
    }
    // Every song that shows now follows the welcome.
    playing_rx.mark_changed();
    let mut sent = HashMap::new();
    loop {
        let msgs = tokio::select! {
            changed = state_rx.changed() => {
                if changed.is_err() { break }
                vec![HostMsg::State(state_rx.borrow_and_update().clone())]
            }
            m = ctrl_rx.recv() => match m {
                Some(m) => vec![m],
                // The sink was removed. Whoever removed it closes the connection with the right
                // code: `Actor::remove` after its grace period, or the replacing join at once.
                None => return,
            },
            changed = playing_rx.changed() => {
                if changed.is_err() { break }
                // The actor publishes a state before the songs it allows, so a state read after
                // the songs lists every share they name. It goes first when it is new.
                let now = playing_rx.borrow_and_update().clone();
                let mut msgs = Vec::new();
                if state_rx.has_changed().unwrap_or(false) {
                    msgs.push(HostMsg::State(state_rx.borrow_and_update().clone()));
                }
                msgs.extend(playing_changes(&mut sent, &now));
                msgs
            }
            _ = conn.closed() => return,
        };
        for msg in msgs {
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
    }
    conn.close(CLOSE_ROOM_ENDED.into(), b"left the room");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Relays, bind};
    use iroh::SecretKey;
    use mosh_core::wire::ALPN;

    /// A router whose state lists the host: a Welcome only parses when its state names a host
    /// that is in the room.
    fn router(host: PeerId) -> Arc<Router> {
        let mut state = RoomState::default();
        join(&mut state, host, "host".into(), PeerAddr::default()).unwrap();
        Arc::new(Router::new(
            watch::channel(state).0,
            watch::channel(Shown::new()).0,
        ))
    }

    #[test]
    fn a_writer_sends_only_the_songs_that_changed() {
        let song = |t: &str| {
            Arc::new(Playing {
                title: t.into(),
                artist: String::new(),
                art: None,
            })
        };
        let k = |s: u8| StreamKey {
            member: MemberIdx(1),
            source: SourceId(s),
        };
        let mut sent = HashMap::new();
        let one = song("one");
        let mut now = Shown::from([(k(0), one.clone())]);
        assert_eq!(
            playing_changes(&mut sent, &now),
            [HostMsg::Playing(k(0), Some((*one).clone()))]
        );
        assert_eq!(playing_changes(&mut sent, &now), [], "nothing changed");
        // An equal song in a new allocation is a change the board made, so it goes out again.
        now.insert(k(0), song("one"));
        now.insert(k(1), song("two"));
        assert_eq!(playing_changes(&mut sent, &now).len(), 2);
        now.remove(&k(0));
        assert_eq!(
            playing_changes(&mut sent, &now),
            [HostMsg::Playing(k(0), None)]
        );
        assert_eq!(sent.len(), 1);
    }

    /// The actor may answer a queued join late. The handshake must still be waiting for the
    /// answer, or the actor would add a member that has no reader or writer.
    #[tokio::test]
    async fn a_join_answered_after_the_hello_deadline_still_completes() {
        let host_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let guest_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let invite = InviteToken([1; 16]);
        let mut gate = Gate::default();
        gate.create(invite, InvitePolicy::OPEN, None, 0).unwrap();
        let (_door, door) = watch::channel(gate.door_list(&[]));
        let (cmd, mut cmd_rx) = mpsc::channel(1);
        let ctx = Arc::new(Ctx {
            door,
            clock: Arc::new(|| 0),
            host: PeerId(*host_ep.id().as_bytes()),
            router: router(PeerId(*host_ep.id().as_bytes())),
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
            invite,
            name: "ann".into(),
            addr: PeerAddr::default(),
        };
        write_msg(&mut send, &hello).await.unwrap();
        let Some(HostCmd::Arrive(arrival)) = cmd_rx.recv().await else {
            panic!("expected an arrival");
        };
        tokio::time::sleep(HELLO_DEADLINE + Duration::from_millis(500)).await;
        let answered = arrival.reply.send(Answer::Joined(MemberIdx(1), 1));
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

    /// Runs one handshake against a door list that knows one token, made at time 0 with
    /// `policy`, with the clock at `now`. Returns what the guest read before the close, its
    /// close code, and whether anything reached the actor's queue.
    async fn at_the_door(
        policy: InvitePolicy,
        now: u64,
        token: InviteToken,
    ) -> (Option<HostMsg>, Option<u32>, bool) {
        let host_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let guest_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let mut gate = Gate::default();
        gate.create(InviteToken([1; 16]), policy, None, 0).unwrap();
        let (_door, door) = watch::channel(gate.door_list(&[]));
        let (cmd, mut cmd_rx) = mpsc::channel(1);
        let ctx = Arc::new(Ctx {
            door,
            clock: Arc::new(move || now),
            host: PeerId(*host_ep.id().as_bytes()),
            router: router(PeerId(*host_ep.id().as_bytes())),
            cmd,
        });
        let addr = host_ep.addr();
        let served = tokio::spawn(async move {
            let accepting = host_ep.accept().await.unwrap().accept().unwrap();
            let (_evict, evicted) = oneshot::channel();
            handshake(accepting, ctx, evicted).await;
            host_ep
        });
        let conn = guest_ep.connect(addr, ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let hello = GuestMsg::Hello {
            invite: token,
            name: "eve".into(),
            addr: PeerAddr::default(),
        };
        write_msg(&mut send, &hello).await.unwrap();
        // An arrival that reaches the queue is dropped unanswered, which ends the handshake.
        let queued = tokio::time::timeout(Duration::from_secs(1), cmd_rx.recv())
            .await
            .ok()
            .flatten()
            .is_some();
        let mut dec = FrameDecoder::<HostMsg>::new();
        let read = tokio::time::timeout(Duration::from_secs(3), read_msg(&mut recv, &mut dec))
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten();
        let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        let code = match conn.close_reason() {
            Some(iroh::endpoint::ConnectionError::ApplicationClosed(c)) => {
                Some(c.error_code.into_inner() as u32)
            }
            _ => None,
        };
        let _host_ep = served.await.unwrap();
        (read, code, queued)
    }

    /// One handshake whose `Hello` passed the door, queued for a hand-held actor.
    struct Queued {
        _guest_ep: Endpoint,
        conn: Connection,
        _send: SendStream,
        recv: RecvStream,
        cmd_rx: mpsc::Receiver<HostCmd>,
        arrival: Arrival,
    }

    async fn queued() -> Queued {
        let host_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let guest_ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let invite = InviteToken([1; 16]);
        let mut gate = Gate::default();
        gate.create(invite, InvitePolicy::OPEN, None, 0).unwrap();
        let (_door, door) = watch::channel(gate.door_list(&[]));
        let (cmd, mut cmd_rx) = mpsc::channel(4);
        let ctx = Arc::new(Ctx {
            door,
            clock: Arc::new(|| 0),
            host: PeerId(*host_ep.id().as_bytes()),
            router: router(PeerId(*host_ep.id().as_bytes())),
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
        let (mut send, recv) = conn.open_bi().await.unwrap();
        let hello = GuestMsg::Hello {
            invite,
            name: "ann".into(),
            addr: PeerAddr::default(),
        };
        write_msg(&mut send, &hello).await.unwrap();
        let Some(HostCmd::Arrive(arrival)) = cmd_rx.recv().await else {
            panic!("expected an arrival");
        };
        Queued {
            _guest_ep: guest_ep,
            conn,
            _send: send,
            recv,
            cmd_rx,
            arrival,
        }
    }

    /// The guest leaves while it knocks, before the host clicks Admit: the knock is cancelled,
    /// and the actor's later admission cannot reach the handshake, so the actor undoes it.
    #[tokio::test]
    async fn a_knock_whose_guest_left_is_cancelled_and_a_later_admit_cannot_land() {
        let mut q = queued().await;
        let (tx, rx) = oneshot::channel();
        assert!(
            q.arrival
                .reply
                .send(Answer::Knocking(KnockId(7), rx))
                .is_ok()
        );
        let mut dec = FrameDecoder::<HostMsg>::new();
        let told = tokio::time::timeout(Duration::from_secs(2), read_msg(&mut q.recv, &mut dec))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(told, Some(HostMsg::Knocking));
        q.conn.close(0u32.into(), b"bye");
        let cmd = tokio::time::timeout(Duration::from_secs(3), q.cmd_rx.recv())
            .await
            .unwrap();
        assert!(matches!(cmd, Some(HostCmd::CancelKnock(KnockId(7)))));
        let admitted = tx.send(Answer::Joined(MemberIdx(1), 9));
        assert!(admitted.is_err(), "an admission reached a guest that left");
    }

    /// The host admits in the moment the guest leaves, so the admission is waiting when the
    /// knock ends: the handshake hands the member back with a `Leave`.
    #[tokio::test]
    async fn an_admission_that_meets_a_leaving_guest_becomes_a_leave() {
        let mut q = queued().await;
        q.conn.close(0u32.into(), b"bye");
        q.arrival.conn.closed().await;
        let (tx, rx) = oneshot::channel();
        assert!(tx.send(Answer::Joined(MemberIdx(1), 9)).is_ok());
        assert!(
            q.arrival
                .reply
                .send(Answer::Knocking(KnockId(7), rx))
                .is_ok()
        );
        let cmd = tokio::time::timeout(Duration::from_secs(3), q.cmd_rx.recv())
            .await
            .unwrap();
        assert!(
            matches!(
                cmd,
                Some(HostCmd::Leave {
                    who: MemberIdx(1),
                    session: 9
                })
            ),
            "the admitted member was not handed back"
        );
    }

    /// An actor with no task, for calling its handlers one at a time.
    async fn actor() -> Actor {
        let endpoint = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let host = PeerId(*endpoint.id().as_bytes());
        let mut state = RoomState::default();
        let me = join(&mut state, host, "host".into(), PeerAddr::default()).unwrap();
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (_, local_rx) = mpsc::unbounded_channel();
        let (events, _) = mpsc::channel(4);
        let (door, _) = watch::channel(DoorList::default());
        let (gate_view, _) = watch::channel(GateView::default());
        Actor {
            endpoint,
            router: Arc::new(Router::new(
                watch::channel(state.clone()).0,
                watch::channel(Shown::new()).0,
            )),
            host,
            me,
            state,
            cmd_tx,
            cmd_rx,
            local_rx,
            events,
            shared: Arc::new(Shared::new(me)),
            started: Instant::now(),
            next_session: 1,
            intent_buckets: Default::default(),
            gate: Gate::default(),
            clock: Arc::new(|| 0),
            waiting: Default::default(),
            door,
            gate_view,
            gate_dirty: true,
            door_members: Vec::new(),
            board: Board::default(),
        }
    }

    /// An arrival from `peer` over a real connection to the actor's endpoint, as the handshake
    /// would queue it, and the receiver for its answer.
    async fn arrival(
        actor: &Actor,
        guest: &Endpoint,
        invite: InviteToken,
    ) -> (Arrival, oneshot::Receiver<Answer>) {
        let host_ep = actor.endpoint.clone();
        let (conn, _) = tokio::join!(
            async {
                host_ep
                    .accept()
                    .await
                    .unwrap()
                    .accept()
                    .unwrap()
                    .await
                    .unwrap()
            },
            async { guest.connect(actor.endpoint.addr(), ALPN).await.unwrap() },
        );
        let (ctrl, _) = mpsc::channel(8);
        let (reply, answer) = oneshot::channel();
        let arrival = Arrival {
            peer: PeerId(*guest.id().as_bytes()),
            name: "ann".into(),
            addr: PeerAddr::default(),
            invite,
            conn,
            ctrl,
            reply,
        };
        (arrival, answer)
    }

    /// A handshake that is gone cannot serve a member, so the actor takes back what it gave.
    #[tokio::test]
    async fn an_answer_whose_handshake_is_gone_is_taken_back() {
        let mut actor = actor().await;
        let open = InviteToken([1; 16]);
        let ask = InviteToken([2; 16]);
        actor
            .gate
            .create(open, InvitePolicy::OPEN, None, 0)
            .unwrap();
        let policy = InvitePolicy {
            approval: true,
            ..InvitePolicy::OPEN
        };
        actor.gate.create(ask, policy, None, 0).unwrap();
        let guest = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();

        let (a, answer) = arrival(&actor, &guest, open).await;
        drop(answer);
        actor.arrive(a);
        assert_eq!(
            actor.state.members.len(),
            1,
            "a member with no handshake stayed"
        );
        assert_eq!(actor.router.sinks.read().unwrap().len(), 0);

        // Another device, since the first now rejoins on its key.
        let other = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let (a, answer) = arrival(&actor, &other, ask).await;
        drop(answer);
        actor.arrive(a);
        assert!(actor.waiting.is_empty(), "a knock with no handshake stayed");
        assert!(actor.gate.knocks().is_empty());
    }

    /// The handshake closes the host's own key at the door, and the actor refuses it too.
    #[tokio::test]
    async fn the_actor_refuses_the_hosts_own_key() {
        let mut actor = actor().await;
        let open = InviteToken([1; 16]);
        actor
            .gate
            .create(open, InvitePolicy::OPEN, None, 0)
            .unwrap();
        let guest = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let (mut a, answer) = arrival(&actor, &guest, open).await;
        a.peer = actor.host;
        actor.arrive(a);
        assert!(matches!(answer.await, Ok(Answer::Unknown)));
        assert_eq!(actor.state.members.len(), 1);
    }

    #[tokio::test]
    async fn kicking_a_member_who_is_away_removes_it_and_takes_its_vouch() {
        let mut actor = actor().await;
        let peer = PeerId([9; 32]);
        let who = join(&mut actor.state, peer, "away".into(), PeerAddr::default()).unwrap();
        actor.state.members.get_mut(&who).unwrap().away_until = Some(20_000);
        actor.gate.vouch([peer]);
        let zero = InviteToken([0; 16]);
        let members = actor.member_keys();
        assert_eq!(actor.gate.enter(&zero, peer, &members, 0), Ok(Door::Rejoin));
        actor.handle(HostCmd::Kick(who), 0);
        assert!(!actor.state.members.contains_key(&who));
        let members = actor.member_keys();
        assert!(actor.gate.enter(&zero, peer, &members, 0).is_err());
    }

    #[tokio::test]
    async fn a_made_up_token_is_closed_at_the_door_and_never_queued() {
        let (read, code, queued) = at_the_door(InvitePolicy::OPEN, 0, InviteToken([2; 16])).await;
        assert_eq!(read, None, "a stranger learns nothing");
        assert_eq!(code, Some(CLOSE_UNKNOWN_INVITE));
        assert!(!queued, "a made-up token reached the actor");
    }

    #[tokio::test]
    async fn a_dead_invite_is_refused_at_the_door_with_its_reason() {
        let policy = InvitePolicy {
            ttl_ms: Some(60_000),
            ..InvitePolicy::OPEN
        };
        let (read, _, queued) = at_the_door(policy, 60_000, InviteToken([1; 16])).await;
        assert_eq!(read, Some(HostMsg::Rejected(Reject::InviteExpired)));
        assert!(!queued, "an expired invite reached the actor");
        let (read, _, queued) = at_the_door(policy, 59_999, InviteToken([1; 16])).await;
        assert_eq!(read, None, "the actor answers a live invite");
        assert!(queued, "a live invite was turned away");
    }
}

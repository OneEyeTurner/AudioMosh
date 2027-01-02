//! Host side: accept loop, handshake, and the actor that owns the room state.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use iroh::Endpoint;
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream};
use mosh_core::avatar::{Avatar, Pace};
use mosh_core::busy::{self, Menu};
use mosh_core::chatter::{Feeling, Floor, Said, Say, feeling_of};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::invite::{
    ASKING, Door, DoorList, FriendInvite, FriendsDoor, Gate, InviteError, InviteId, InviteInfo,
    InvitePolicy, InviteToken, Knock, KnockId, Refusal, Via,
};
use mosh_core::latency;
use mosh_core::looks::Looks;
use mosh_core::love::{self, Fans, Loves, Play};
use mosh_core::migrate::{accepts_claim, yields};
use mosh_core::pass::{DiscordId, Pass, ServiceKey, VerifiedPass};
use mosh_core::playing::{self, Board, Playing, Shown};
use mosh_core::progress::{self, Progress};
use mosh_core::remote::{Answered, Desk, Forward, MediaAction, MediaResult};
use mosh_core::room::{
    Checked, Intent, ModePace, Profile, Reject, RoomState, Start, StartWait, apply, away,
    check_start, expired, forget_former, join_as, leave, move_host, move_target, song_over,
    stalled, tick, transfer,
};
use mosh_core::shot::{self, Feel, Shot, Target, Volley};
use mosh_core::songwatch::{Seen, SongWatch, Verdict};
use mosh_core::turns::Turns;
use mosh_core::wire::{
    CLOSE_KICKED, CLOSE_LEFT, CLOSE_MOVED, CLOSE_PROTOCOL, CLOSE_REPLACED, CLOSE_ROOM_ENDED,
    CLOSE_UNKNOWN_INVITE, FrameDecoder, GuestMsg, HostMsg, MAX_MEMBERS, MAX_QUEUE,
    MAX_SOURCES_PER_MEMBER, ON_KEY, Peer, ProfileJoinCode, Version, WireError, parse_datagram,
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::guest::{self, Connected};
use crate::looks::Table;
use crate::net::SILENT_MS;
use crate::room::{Press, Shared, TransferError};
use crate::router::{Bucket, Out, Router, Sink};
use crate::{
    AtWork, Bubble, Delays, LooksTable, Progresses, RoomEvent, RoomTicket, Timed, addr, instant_at,
    turns_clock_ms,
};

/// A new connection must deliver its `Hello` or `Probe` within this time.
pub(crate) const HELLO_DEADLINE: Duration = Duration::from_secs(4);
/// Connections still owing a `Hello`. One more evicts the oldest, so a flood cannot lock out a
/// guest that arrives in between.
const MAX_PENDING: usize = 64;
/// How long a removed member's writer gets to deliver `Kicked` before the host closes the
/// connection itself.
const CLOSE_GRACE: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(250);
/// How long a leaving host waits for its guests to read the hand-off and close.
const MOVE_WAIT: Duration = Duration::from_secs(2);
/// How long a host keeps a member whose connection dropped, and a promoted host the members that
/// have not reconnected yet.
pub(crate) const AWAY_GRACE: Duration = Duration::from_secs(20);
/// How long a host that yields to a claimant waits for its Welcome.
const CLAIM_JOIN: Duration = Duration::from_secs(10);
/// How often a host with no connected guest probes the members it lost.
const PROBE_EVERY: Duration = Duration::from_secs(3);
/// How long a host remembers a member whose grace ran out, to probe it.
const LOST_FOR: Duration = Duration::from_secs(5 * 60);
// The burst holds more than a guest's largest share of the queue, MAX_QUEUE / 2, which the app
// enqueues back to back. 20 a second outpaces clicks and queue playback.
const INTENT_RATE: f64 = 20.0;
const INTENT_BURST: f64 = MAX_QUEUE as f64 + 50.0;
// A member's watcher sends a song at most every 2 s for each of its shares, and all of them at
// once to a new host. Faster songs wait at the reader, the newest for each source, so no guest can
// fill the command queue with art or multiply the board's limit with fresh shares, and the last
// song of each share still lands. The reader keeps reading while songs wait.
const SONG_RATE: f64 = MAX_SOURCES_PER_MEMBER as f64 / 2.0;
const SONG_BURST: f64 = 2.0 * MAX_SOURCES_PER_MEMBER as f64;
/// Songs and progress that may wait at once, one of each for each source. A guest has at most 8
/// shares; past this the oldest waiting one is dropped.
const MAX_WAITING_SONGS: usize = 2 * MAX_SOURCES_PER_MEMBER;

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
    /// How many guests could not knock because every place was taken. See [`Gate::crowded_out`].
    pub crowded_out: u8,
    /// The devices the host admitted by hand, in this room or an earlier one, for the app to
    /// save.
    pub known: Vec<PeerId>,
    /// The friends invited from Discord whose invite still stands, the one invited longest ago
    /// first.
    pub invited: Vec<DiscordId>,
    /// Set in every view a live host publishes. The empty view left when hosting ends has it
    /// unset, so the app never saves that view's empty `known` as the host's list.
    pub hosting: bool,
    /// How many members this host kicked, so a watcher that shares a code with the members knows
    /// to replace it. A member that leaves by itself does not count.
    pub kicks: u64,
}

/// A connection whose `Hello` passed the door list, handed to the actor.
pub(crate) struct Arrival {
    peer: PeerId,
    name: String,
    avatar: Avatar,
    listen_only: bool,
    /// What the pass in its `Hello` proved about `peer`: the gate's word on who this is.
    verified: Option<VerifiedPass>,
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

/// A guest's connection and the queue its control writer reads.
struct Line {
    conn: Connection,
    ctrl: mpsc::Sender<HostMsg>,
}

/// A knock's connection while the host decides.
pub(crate) struct Waiting {
    /// The alien from the knock's `Hello`, for its join once admitted.
    avatar: Avatar,
    listen_only: bool,
    /// What its pass proved when it knocked.
    verified: Option<VerifiedPass>,
    addr: PeerAddr,
    conn: Connection,
    ctrl: mpsc::Sender<HostMsg>,
    reply: oneshot::Sender<Answer>,
}

/// Why a member's session ends with [`HostCmd::Leave`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// It said `Bye`, or closed as one that left.
    Left,
    /// It broke the protocol.
    Broke,
}

pub(crate) enum HostCmd {
    Arrive(Arrival),
    /// The host invited this friend from Discord.
    InviteFriend {
        friend: DiscordId,
        reply: oneshot::Sender<FriendInvite>,
    },
    /// That invite could not be sent.
    UninviteFriend(DiscordId),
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
    /// How far one of a member's shares has played, as of the moment the actor reads it.
    Progress {
        who: MemberIdx,
        session: u64,
        source: SourceId,
        progress: Option<Progress>,
    },
    /// A member favorited `play`. See [`mosh_core::love`].
    Love {
        who: MemberIdx,
        session: u64,
        play: Play,
    },
    /// A member pressed a media key on the stage stream `key`.
    Press {
        who: MemberIdx,
        session: u64,
        key: StreamKey,
        action: MediaAction,
    },
    /// A sharer answered the press `id` the host passed it.
    Answer {
        who: MemberIdx,
        session: u64,
        id: u32,
        result: MediaResult,
    },
    /// What a member's alien says, for the floor to let through or not.
    Say {
        who: MemberIdx,
        session: u64,
        say: Say,
        /// What the sender picked for typed words. The room shows a line's own feeling instead.
        feeling: Feeling,
    },
    /// How a member's alien and bubbles look, for the table to pace and show.
    Looks {
        who: MemberIdx,
        session: u64,
        looks: Looks,
    },
    /// A member's word on whether the play on stage is one of its favorites. See
    /// [`mosh_core::love::Fans`].
    LovesCurrent {
        who: MemberIdx,
        session: u64,
        play: Option<Play>,
    },
    /// The menu a member works in, or none. See [`mosh_core::busy`].
    Busy {
        who: MemberIdx,
        session: u64,
        menu: Option<Menu>,
    },
    OwnDelay {
        who: MemberIdx,
        session: u64,
        ms: u16,
    },
    Leave {
        who: MemberIdx,
        session: u64,
        why: Why,
    },
    /// The connection dropped without a `Bye`: the member is away until it reconnects or its
    /// grace runs out.
    Lost {
        who: MemberIdx,
        session: u64,
    },
    Kick(MemberIdx),
    Transfer {
        to: MemberIdx,
        reply: TransferReply,
    },
    Invite {
        policy: InvitePolicy,
        label: Option<String>,
        /// Hand out the newest live invite with these settings when it has life left.
        reuse: bool,
        reply: oneshot::Sender<Result<(InviteId, RoomTicket), InviteError>>,
    },
    InviteLink {
        id: InviteId,
        reply: oneshot::Sender<Option<RoomTicket>>,
    },
    Revoke(InviteId),
    Retire(InviteId),
    RevokeAll,
    SetApproval {
        id: InviteId,
        approval: bool,
    },
    Admit(KnockId),
    Deny(KnockId),
    /// `done` fires once the gate view shows the list.
    SetKnown {
        devices: Vec<PeerId>,
        done: oneshot::Sender<()>,
    },
    /// The join code to send the members for their Discord profiles, or `None` for none.
    SetProfileJoin(Option<ProfileJoinCode>),
    /// The join code the members' friends knock with, or `None` for none.
    SetMemberInvite(Option<ProfileJoinCode>),
    /// `done` fires once the door list holds the friends.
    SetFriends {
        friends: FriendsDoor,
        done: oneshot::Sender<()>,
    },
}

/// A member whose grace ran out, kept for probing.
pub(crate) struct Gone {
    peer: PeerId,
    addr: PeerAddr,
    at_ms: u64,
}

/// What a host with no connected guest learns from its probes.
enum Probed {
    /// The probed member hosts the room at `term`.
    Claim {
        peer: PeerId,
        addr: PeerAddr,
        term: u64,
    },
    /// The claimant welcomed this member as a guest of its room.
    Joined(Box<Connected>),
    /// Joining the claimant failed, or its Welcome did not match the claim.
    Failed,
}

/// The handshakes still owing their first message. Dropping a sender cancels its handshake, and a
/// handshake past its first message drops the receiver.
#[derive(Default)]
pub(crate) struct Slots(VecDeque<oneshot::Sender<()>>);

impl Slots {
    /// A slot for one more handshake, evicting the oldest when all are taken.
    pub(crate) fn take(&mut self) -> oneshot::Receiver<()> {
        self.0.retain(|p| !p.is_closed());
        if self.0.len() >= MAX_PENDING {
            self.0.pop_front();
        }
        let (evict, evicted) = oneshot::channel();
        self.0.push_back(evict);
        evicted
    }
}

struct Ctx {
    door: watch::Receiver<DoorList>,
    clock: Clock,
    keys: &'static [ServiceKey],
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
    /// The presses on this member's own shares, for its sharer's task.
    pub presses: mpsc::Sender<Press>,
    /// Room control: who may press, the rate limits, and the presses waiting for an answer.
    pub desk: Desk,
    pub shared: Arc<Shared>,
    pub next_session: u64,
    /// Guests' intent limits, by index and the peer that holds it. See `take_intent_token`.
    pub intent_buckets: HashMap<MemberIdx, (PeerId, Bucket)>,
    /// Each member's avatar pace, by index and the peer that holds it, like `intent_buckets`.
    pub avatar_paces: HashMap<MemberIdx, (PeerId, Pace<Avatar>)>,
    /// The wait between guests' mode changes. Each host starts its own.
    pub mode_pace: ModePace,
    /// The members' looks, each paced like its avatar.
    pub looks: Table,
    /// What the room's aliens may say. Each host starts its own: bubbles do not outlive it.
    pub floor: Floor,
    pub gate: Gate,
    pub clock: Clock,
    /// The pass service's keys this host believes ([`mosh_core::pass::SERVICE_KEYS`]).
    pub keys: &'static [ServiceKey],
    pub waiting: HashMap<KnockId, Waiting>,
    /// What the handshake checks before it hands a connection over.
    pub door: watch::Sender<DoorList>,
    pub gate_view: watch::Sender<GateView>,
    /// The gate changed, or its clock moved, since the door list and view were published. Each
    /// tick sets it, so expiry shows within a tick, and the publish skips unchanged values.
    pub gate_dirty: bool,
    /// See [`GateView::kicks`].
    pub kicks: u64,
    /// The members' keys in the last door list.
    pub door_members: Vec<PeerId>,
    /// Connections greeted before this host started: the dial that promoted it.
    pub first: Vec<Greeted>,
    /// This member's name, for joining another room when it steps down.
    pub name: String,
    pub listen_only: bool,
    /// Members whose grace ran out in the last `LOST_FOR`, oldest first, at most `MAX_MEMBERS`.
    pub lost: VecDeque<Gone>,
    /// When each guest's connection last brought a packet.
    pub heard: HashMap<MemberIdx, Heard>,
    /// What each share plays, at most one change per share every 2 s.
    pub board: Board,
    /// How far each share has played, at most one change per share every 2 s.
    pub progress: progress::Board,
    pub songwatch: SongWatch,
    /// The clock at the last `watch_song`.
    pub song_watched_ms: u64,
    /// Who loved the play on stage, so each member's love reaches its owner once.
    pub loves: Loves,
    /// The loves this host showed for its own plays: a second guard, as each guest owner keeps.
    pub loved_mine: Loves,
    /// The play the members' `loves_current` flags are for.
    pub fans: Fans,
    pub start_wait: Option<StartWait>,
    /// The lasers on their way out. See [`mosh_core::shot`].
    pub volley: Volley,
    /// Who works in which menu. See [`mosh_core::busy`].
    pub at_work: busy::Board,
    pub delays: latency::Board,
    /// For each owner whose queue plays, the play of its track (entry id and play count) that
    /// the owner's last progress was for, so a seek is told from the next track or the next play.
    /// Multi plays one queue per seat at once.
    pub seen_tracks: HashMap<MemberIdx, (u32, u32)>,
}

type TransferReply = oneshot::Sender<Result<(), TransferError>>;

/// Why `run`'s loop ended.
enum Ending {
    /// The handle dropped, or the room's stop signal fired.
    Stopped,
    /// A claimant let this host in as a guest of its room.
    SteppedDown(Box<Connected>),
    /// This member took the room from the host, who stays in it. The task closes the other
    /// guests' connections once they have read the state that names it.
    Transferred(MemberIdx, JoinHandle<()>),
}

pub(crate) enum Exit {
    SteppedDown(Box<Connected>),
    /// The endpoint must stay open until the task ends, or a guest may lose the state that
    /// names the new host and fail over instead.
    Transferred(RoomState, JoinHandle<()>),
    Done,
}

/// When the host last heard a guest's connection: the datagrams it had received by then.
pub(crate) struct Heard {
    session: u64,
    datagrams: u64,
    at_ms: u64,
}

impl Actor {
    pub async fn run(mut self, stop: &mut oneshot::Receiver<()>) -> Exit {
        self.publish_gate();
        let ctx = Arc::new(Ctx {
            door: self.door.subscribe(),
            clock: self.clock.clone(),
            keys: self.keys,
            host: self.host,
            router: self.router.clone(),
            cmd: self.cmd_tx.clone(),
        });
        for greeted in std::mem::take(&mut self.first) {
            tokio::spawn(enter(greeted, ctx.clone()));
        }
        let mut slots = Slots::default();
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut prober =
            tokio::time::interval_at(tokio::time::Instant::now() + PROBE_EVERY, PROBE_EVERY);
        prober.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let (probed_tx, mut probed_rx) = mpsc::channel(MAX_MEMBERS * 2);
        let mut reader = tokio::time::interval(Duration::from_millis(latency::EVERY_MS));
        reader.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut joining = false;
        self.watch_start(None, None, turns_clock_ms());
        let ending = loop {
            let before = self.state.first_seat();
            let mut handing = None;
            // A drag that settles or a board that may go: shots and menus leave on time.
            let wake = self.lasers_due().into_iter().chain(self.song_due()).min();
            let wake_at = instant_at(wake.unwrap_or(0));
            // Each arm reads the clock once it wakes: a wait can last a whole tick.
            tokio::select! {
                _ = &mut *stop => break Ending::Stopped,
                _ = tokio::time::sleep_until(wake_at.into()), if wake.is_some() => {}
                _ = ticker.tick() => {
                    let now_ms = turns_clock_ms();
                    self.tick(now_ms);
                    self.tick_gate();
                    self.board.tick(now_ms);
                }
                _ = prober.tick() => self.probe(&probed_tx),
                // Reports only write the board, so a guest that floods them sends nothing more.
                _ = reader.tick() => {
                    self.read_round_trips();
                    self.publish_delays();
                }
                Some(probed) = probed_rx.recv() => match probed {
                    Probed::Claim { peer, addr, term } => {
                        if !joining && self.alone() && yields(&self.state, self.host, term, peer) {
                            joining = true;
                            tokio::spawn(self.join_claimant(peer, addr, term, probed_tx.clone()));
                        }
                    }
                    Probed::Joined(c) if self.alone() => break Ending::SteppedDown(c),
                    Probed::Joined(c) => {
                        joining = false;
                        // The claimant let us in already: leave, so it keeps no ghost.
                        c.conn.close(CLOSE_LEFT.into(), b"no longer alone");
                    }
                    Probed::Failed => joining = false,
                },
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { break Ending::Stopped };
                    let Ok(accepting) = incoming.accept() else { continue };
                    tokio::spawn(handshake(accepting, ctx.clone(), slots.take()));
                }
                cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break Ending::Stopped };
                    handing = self.command(cmd, turns_clock_ms());
                }
                cmd = self.local_rx.recv() => {
                    let Some(cmd) = cmd else { break Ending::Stopped };
                    handing = self.command(cmd, turns_clock_ms());
                }
            }
            if let Some((to, reply)) = handing {
                let taken = self.hand_over(to).await;
                let _ = reply.send(taken.as_ref().map(|_| ()).ok_or(TransferError::NotTaken));
                if let Some(closing) = taken {
                    break Ending::Transferred(to, closing);
                }
            }
            self.watch_song(turns_clock_ms());
            self.watch_start(None, before, turns_clock_ms());
            self.board.retain(&self.state);
            self.progress.retain(&self.state);
            self.looks.retain(&self.state);
            let songs = &self.board;
            self.progress.tick(|k| songs.holds(k));
            self.follow_play();
            self.publish();
            self.publish_playing();
            self.publish_progress();
            self.publish_looks();
            // After the state, so a writer that sends a shot can send the state it hit first.
            self.publish_lasers(turns_clock_ms());
            self.publish_gate();
        };
        probed_rx.close();
        while let Ok(probed) = probed_rx.try_recv() {
            if let Probed::Joined(c) = probed {
                c.conn.close(CLOSE_LEFT.into(), b"left");
            }
        }
        let moved = match &ending {
            Ending::Transferred(to, _) => Some(*to),
            Ending::SteppedDown(_) => None,
            Ending::Stopped if self.shared.ends_on_leave() => None,
            Ending::Stopped => self.hand_off().await,
        };
        if moved.is_none() && matches!(ending, Ending::Stopped) {
            self.end().await;
        }
        // A guest that is knocking or still waiting for its Welcome has no state to follow, so
        // it stops. The close code tells it why: the new host, a host that stepped down, or the
        // end of the room.
        let stepped_down = matches!(ending, Ending::SteppedDown(_));
        let close = |c: &Connection| match moved {
            Some(to) => c.close(CLOSE_MOVED.into(), &[to.0]),
            None if stepped_down => c.close(CLOSE_MOVED.into(), b""),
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
        match ending {
            Ending::Transferred(_, closing) => Exit::Transferred(self.state.clone(), closing),
            Ending::SteppedDown(c) => Exit::SteppedDown(c),
            Ending::Stopped => Exit::Done,
        }
    }

    /// Whether no guest is connected: this host lost the room, or has not been found yet.
    fn alone(&self) -> bool {
        !self
            .router
            .sinks
            .read()
            .unwrap()
            .values()
            .any(|s| matches!(s.out, Out::Conn(_)))
    }

    /// Moves the members whose grace runs out now to the lost list, then ticks the room.
    fn tick(&mut self, now_ms: u64) {
        self.close_silent(now_ms);
        for who in expired(&self.state, now_ms) {
            if let Some(m) = self.state.members.get(&who) {
                self.lost.retain(|g| g.peer != m.peer);
                self.lost.push_back(Gone {
                    peer: m.peer,
                    addr: m.addr.clone(),
                    at_ms: now_ms,
                });
            }
        }
        let keep_from = now_ms.saturating_sub(LOST_FOR.as_millis() as u64);
        self.lost.retain(|g| g.at_ms >= keep_from);
        while self.lost.len() > MAX_MEMBERS {
            self.lost.pop_front();
        }
        tick(&mut self.state, now_ms);
        self.check_start(now_ms);
        for late in self.desk.expire(&self.state, now_ms) {
            self.tell_presser(late);
        }
        self.release_avatars(now_ms);
        self.looks.release(&self.state, now_ms);
        // This member's own menu needs no restate: the board reads it from the handle.
        self.at_work.set(self.me, self.shared.busy(), now_ms);
    }

    /// When a drag settles or the board may go next, as `now_ms` since `started`.
    fn lasers_due(&self) -> Option<u64> {
        let (shots, menus) = (self.volley.next_due(), self.at_work.next_due());
        shots.into_iter().chain(menus).min()
    }

    /// Sends each shot the volley releases now, and the board when it may go.
    fn publish_lasers(&mut self, now_ms: u64) {
        for shot in self.volley.due(now_ms) {
            // Nobody may be listening, which is fine: a shot is of the moment.
            let _ = self.router.shots.send(shot);
        }
        if let Some(at_work) = self.at_work.take(now_ms) {
            self.router.at_work.send_replace(at_work);
        }
    }

    fn read_round_trips(&mut self) {
        let sinks = self.router.sinks.read().unwrap();
        for (who, sink) in sinks.iter() {
            let Out::Conn(c) = &sink.out else { continue };
            if let Some(rtt) = c.paths().iter().find(|p| p.is_selected()).map(|p| p.rtt()) {
                let ms = rtt.as_millis().min(u128::from(latency::MAX_MS));
                self.delays.rtt(*who, ms as u16);
            }
        }
    }

    fn publish_delays(&self) {
        let table = self.delays.table();
        self.router.delays.send_if_modified(|shown| {
            let changed = *shown != table;
            *shown = table;
            changed
        });
    }

    /// Fires a laser from `from`: the member the host stamped from the connection, or itself.
    fn shoot(&mut self, from: MemberIdx, target: Target, feel: Feel, now_ms: u64) {
        if let Some(peer) = self.state.members.get(&from).map(|m| m.peer) {
            self.volley.fire(from, peer, target, feel, now_ms);
        }
    }

    /// Fires a seek when the owner of the queued track that plays says where it stands, and that
    /// is more than the drift from where its last word on the same play says it should be.
    fn watch_seek(&mut self, key: StreamKey, progress: Option<Progress>, now_ms: u64) {
        let Some(track) = self
            .state
            .playing_track(key.member)
            .filter(|_| key.source == SourceId::QUEUE)
            .map(|e| (e.id, e.played))
        else {
            return;
        };
        let same_play = self.seen_tracks.insert(key.member, track) == Some(track);
        let before = self.progress.shown().get(&key).map(|s| s.aged(now_ms));
        if let (true, Some(before), Some(after)) = (same_play, before, progress)
            && shot::is_seek(&before, &after)
        {
            self.shoot(key.member, Target::seek_to(&after), Feel::Drag, now_ms);
        }
    }

    /// When the song on stage ends by the clock, if that is still to come since the last watch.
    fn song_due(&self) -> Option<u64> {
        self.songwatch
            .due_ms()
            .filter(|&due| due > self.song_watched_ms)
    }

    fn watch_song(&mut self, now_ms: u64) {
        self.song_watched_ms = now_ms;
        let turns = self.state.turns.as_deref();
        let stage = turns.and(self.state.first_seat());
        let watched = turns.zip(stage).map(|(t, key)| {
            let seen = Seen {
                key,
                playing: self.board.shown().get(&key).map(|p| &**p),
                progress: self.progress.shown().get(&key).copied(),
            };
            (seen, t.into())
        });
        let verdict = self.songwatch.watch(watched, now_ms);
        let (Some(verdict), Some(key)) = (verdict, stage) else {
            return;
        };
        match verdict {
            Verdict::Over(how) => song_over(&mut self.state, key, how, now_ms),
            Verdict::Stalled => stalled(&mut self.state, key, now_ms),
        };
    }

    fn watch_start(&mut self, by: Option<MemberIdx>, before: Option<StreamKey>, now_ms: u64) {
        let stage = self.state.first_seat();
        if stage != before && self.start_wait.is_none_or(|w| Some(w.key) != stage) {
            self.start_wait = StartWait::after_move(&self.state, by, before, now_ms);
        }
    }

    fn version_of(&self, who: MemberIdx) -> Version {
        match self.router.sinks.read().unwrap().get(&who).map(|s| &s.out) {
            Some(Out::Conn(c)) => crate::net::version(c),
            _ => Version::NEWEST,
        }
    }

    fn check_start(&mut self, now_ms: u64) {
        let Some(wait) = self.start_wait else {
            return;
        };
        match check_start(&mut self.state, wait, now_ms) {
            Start::Waits => {}
            Start::Over => self.start_wait = None,
            Start::Late => {
                self.start_wait = None;
                if let Some(by) = wait.by {
                    self.reject(by, Reject::UnknownStream(wait.key));
                }
            }
        }
    }

    /// Passes a press the desk let through to its sharer only: this member's own sharer task, or
    /// the sharer's connection. One that cannot be passed on is answered `NoAnswer` at once.
    fn forward_press(&mut self, f: Forward) {
        let sent = if f.to == self.me {
            let press = Press {
                id: f.id,
                from: f.from,
                source: f.source,
                action: f.action,
                received: Instant::now(),
            };
            self.presses.try_send(press).is_ok()
        } else {
            let msg = HostMsg::Press {
                id: f.id,
                from: f.from,
                source: f.source,
                action: f.action,
            };
            self.router
                .sinks
                .read()
                .unwrap()
                .get(&f.to)
                .and_then(|s| s.ctrl.as_ref())
                .is_some_and(|ctrl| ctrl.try_send(msg).is_ok())
        };
        if !sent
            && let Some(a) = self
                .desk
                .answer(&self.state, f.to, f.id, MediaResult::NoAnswer)
        {
            self.tell_presser(a);
        }
    }

    /// Tells the member who pressed how it went, and no one else.
    fn tell_presser(&self, a: Answered) {
        if a.to == self.me {
            let _ = self.events.try_send(RoomEvent::Pressed {
                key: a.key,
                action: a.action,
                result: a.result,
            });
            return;
        }
        let msg = HostMsg::Answer {
            key: a.key,
            action: a.action,
            result: a.result,
        };
        if let Some(ctrl) = self
            .router
            .sinks
            .read()
            .unwrap()
            .get(&a.to)
            .and_then(|s| s.ctrl.as_ref())
        {
            let _ = ctrl.try_send(msg);
        }
    }

    /// Closes each guest connection that brought no packet for `SILENT_MS`, and its reader
    /// reports the guest lost. Every peer sends a keep-alive each second, so the guest is gone,
    /// even when QUIC would wait longer: after this machine slept, a dead guest would otherwise
    /// keep a host that lost the room from probing for up to a minute.
    fn close_silent(&mut self, now_ms: u64) {
        let sinks = self.router.sinks.read().unwrap();
        let mut last = std::mem::take(&mut self.heard);
        for (idx, sink) in sinks.iter() {
            let Out::Conn(conn) = &sink.out else { continue };
            let datagrams = conn.stats().udp_rx.datagrams;
            let heard = match last.remove(idx) {
                Some(h) if h.session == sink.session && h.datagrams == datagrams => h,
                _ => Heard {
                    session: sink.session,
                    datagrams,
                    at_ms: now_ms,
                },
            };
            if now_ms.saturating_sub(heard.at_ms) >= SILENT_MS {
                conn.close(0u32.into(), b"silent");
            }
            self.heard.insert(*idx, heard);
        }
    }

    /// With no connected guest, asks every away and lost member whether it hosts the room. One
    /// that does and outranks this host gets it: see `Probed`.
    fn probe(&self, found: &mpsc::Sender<Probed>) {
        if !self.alone() {
            return;
        }
        let away = self
            .state
            .members
            .iter()
            .filter(|(i, m)| **i != self.me && m.is_away())
            .map(|(_, m)| (m.peer, m.addr.clone()));
        let lost = self
            .lost
            .iter()
            .filter(|g| !self.state.members.values().any(|m| m.peer == g.peer))
            .map(|g| (g.peer, g.addr.clone()));
        for (peer, hint) in away.chain(lost) {
            let Some(at) = addr::dial_addr(&self.endpoint, peer, &hint) else {
                continue;
            };
            let (endpoint, found) = (self.endpoint.clone(), found.clone());
            tokio::spawn(async move {
                let term = tokio::time::timeout(PROBE_EVERY, probe(&endpoint, at)).await;
                if let Ok(Some(term)) = term {
                    let _ = found
                        .send(Probed::Claim {
                            peer,
                            addr: hint,
                            term,
                        })
                        .await;
                }
            });
        }
    }

    /// Joins the room of a claimant this host yields to, on its key: the claimant vouched for the
    /// host it took over from. Its Welcome must show it hosting this room at the claimed rank at
    /// least.
    fn join_claimant(
        &self,
        peer: PeerId,
        hint: PeerAddr,
        term: u64,
        found: mpsc::Sender<Probed>,
    ) -> impl std::future::Future<Output = ()> + Send + 'static {
        let me_as = Profile {
            name: self.name.clone(),
            avatar: self.shared.avatar(),
            listen_only: self.listen_only,
            pass: self.shared.pass(),
        };
        let (endpoint, me) = (self.endpoint.clone(), self.host);
        let room = self.state.id;
        async move {
            let dialed = match addr::dial_addr(&endpoint, peer, &hint) {
                Some(at) => {
                    let dial = guest::dial(&endpoint, at, ON_KEY, me_as, PROBE_EVERY, None);
                    // A claimant that stalls, or puts us in its waiting list, is given up on, so
                    // this host can yield to another.
                    match tokio::time::timeout(CLAIM_JOIN, dial).await {
                        Ok(Ok(c)) => Some(c),
                        _ => None,
                    }
                }
                None => None,
            };
            let joined = match dialed {
                Some(c) if accepts_claim(room, term, peer, me, c.me, &c.state) => {
                    Probed::Joined(Box::new(c))
                }
                Some(c) => {
                    c.conn.close(CLOSE_LEFT.into(), b"not the room");
                    Probed::Failed
                }
                None => Probed::Failed,
            };
            if let Err(mpsc::error::SendError(Probed::Joined(c))) = found.send(joined).await {
                // This host stopped while the join was under way: leave the claimant's room.
                c.conn.close(CLOSE_LEFT.into(), b"left");
            }
        }
    }

    /// Ends the room for every connected guest. Each hears `Ended` on its control stream and
    /// closes once it has read it, so a lost close cannot leave a guest searching for a room that
    /// ended. A guest that has not closed after `MOVE_WAIT` is closed with `CLOSE_ROOM_ENDED`.
    async fn end(&self) {
        let guests: Vec<(Connection, Option<mpsc::Sender<HostMsg>>)> = self
            .router
            .sinks
            .read()
            .unwrap()
            .values()
            .filter_map(|s| match &s.out {
                Out::Conn(c) => Some((c.clone(), s.ctrl.clone())),
                Out::Local(_) => None,
            })
            .collect();
        for ctrl in guests.iter().filter_map(|(_, ctrl)| ctrl.as_ref()) {
            let _ = ctrl.try_send(HostMsg::Ended);
        }
        let deadline = tokio::time::Instant::now() + MOVE_WAIT;
        for (c, _) in &guests {
            let _ = tokio::time::timeout_at(deadline, c.closed()).await;
        }
    }

    /// Hands the room to the first connected member of the line. Every guest gets the snapshot
    /// that names the new host, and `close_moved` gives each `MOVE_WAIT` to read it. Returns the
    /// new host, or `None` when nobody can take over.
    async fn hand_off(&mut self) -> Option<MemberIdx> {
        let to = move_target(&self.state)?;
        move_host(&mut self.state, to).ok()?;
        let conns = self.guest_conns();
        self.publish();
        close_moved(conns, to, tokio::time::Instant::now() + MOVE_WAIT).await;
        Some(to)
    }

    /// Gives the room to `to`, whom `self.state` already names as host. `to` gets that state
    /// first and alone: a guest closes with `moved` once it reads a state naming another host,
    /// and only that close shows `to` holds the room. Then the others get the state, and the
    /// task returned gives them `MOVE_WAIT` (`close_moved`). When `to` closes any other way, or
    /// not within `MOVE_WAIT`, nobody else has seen the state: this member takes the room back at
    /// a higher term, so even a `to` that read it late yields, and returns `None`.
    async fn hand_over(&mut self, to: MemberIdx) -> Option<JoinHandle<()>> {
        let target =
            self.router
                .sinks
                .read()
                .unwrap()
                .get(&to)
                .and_then(|s| match (&s.out, &s.ctrl) {
                    (Out::Conn(c), Some(ctrl)) => Some((c.clone(), ctrl.clone())),
                    _ => None,
                });
        let deadline = tokio::time::Instant::now() + MOVE_WAIT;
        if let Some((conn, ctrl)) = &target {
            let now_ms = turns_clock_ms();
            self.shoot(self.me, Target::Member(to), Feel::Tap, now_ms);
            self.publish_lasers(now_ms);
            let state = HostMsg::State(self.state.clone());
            if let Ok(Ok(())) = tokio::time::timeout_at(deadline, ctrl.send(state)).await {
                let _ = tokio::time::timeout_at(deadline, conn.closed()).await;
            }
            if read_the_move(conn) {
                let conns = self.guest_conns();
                // `run` drains the sinks and the router may go once it returns. Each writer
                // needs its sender and the state's watch until its guest has read the state.
                let writers: Vec<_> = (self.router.sinks.read().unwrap().values())
                    .filter_map(|s| s.ctrl.clone())
                    .collect();
                let router = self.router.clone();
                self.publish();
                let others = tokio::time::Instant::now() + MOVE_WAIT;
                return Some(tokio::spawn(async move {
                    close_moved(conns, to, others).await;
                    drop((writers, router));
                }));
            }
        }
        transfer(&mut self.state, self.me).expect("this member hosted a moment ago");
        // A connection that ended has a reader that reports it: a leave or a loss.
        if target.is_some_and(|(c, _)| c.close_reason().is_none()) {
            self.lose(to, turns_clock_ms());
        }
        None
    }

    fn guest_conns(&self) -> Vec<Connection> {
        self.router
            .sinks
            .read()
            .unwrap()
            .values()
            .filter_map(|s| match &s.out {
                Out::Conn(c) => Some(c.clone()),
                Out::Local(_) => None,
            })
            .collect()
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

    /// The members' looks, after `publish`: a member that left has no entry, and a writer sends
    /// the whole table whenever it changes.
    pub(crate) fn publish_looks(&self) {
        let table = self.looks.view();
        self.router.looks.send_if_modified(|shown| {
            let changed = *shown != table;
            if changed {
                *shown = table;
            }
            changed
        });
    }

    /// After `publish`, as songs are. Each progress is stamped with when it arrived, so a writer
    /// ages it to the moment it sends.
    pub(crate) fn publish_progress(&self) {
        let shown: Progresses = self
            .progress
            .shown()
            .iter()
            .map(|(k, s)| {
                let at = instant_at(s.at_ms);
                (
                    *k,
                    Timed {
                        progress: s.progress,
                        at,
                    },
                )
            })
            .collect();
        self.router
            .progress
            .send_if_modified(|p| replace_if_changed(p, shown));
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
            crowded_out: self.gate.crowded_out(),
            known: self.gate.known(),
            invited: self.gate.invited((self.clock)()),
            hosting: true,
            kicks: self.kicks,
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

    /// Runs `cmd`. A transfer the rules accept comes back for `hand_over`, which answers it.
    fn command(&mut self, cmd: HostCmd, now_ms: u64) -> Option<(MemberIdx, TransferReply)> {
        let HostCmd::Transfer { to, reply } = cmd else {
            self.handle(cmd, now_ms);
            return None;
        };
        match transfer(&mut self.state, to) {
            Ok(()) => Some((to, reply)),
            Err(r) => {
                let _ = reply.send(Err(TransferError::Refused(r)));
                None
            }
        }
    }

    fn handle(&mut self, cmd: HostCmd, now_ms: u64) {
        match cmd {
            HostCmd::Arrive(a) => self.arrive(a),
            HostCmd::InviteFriend { friend, reply } => {
                let members = self.member_keys();
                let noted = self.gate.invite_friend(friend, &members, (self.clock)());
                self.gate_dirty = true;
                let _ = reply.send(noted);
            }
            HostCmd::UninviteFriend(friend) => {
                self.gate.uninvite_friend(friend);
                self.gate_dirty = true;
            }
            HostCmd::CancelKnock(id) => {
                self.gate.cancel(id);
                self.waiting.remove(&id);
                self.gate_dirty = true;
            }
            HostCmd::Invite {
                policy,
                label,
                reuse,
                reply,
            } => {
                let now = (self.clock)();
                let reused = reuse
                    .then(|| self.gate.reusable(policy, label.as_deref(), now))
                    .flatten()
                    .and_then(|id| Some((id, self.gate.token(id, now)?)));
                if let Some((id, token)) = reused {
                    let _ =
                        reply.send(Ok((id, RoomTicket::for_host(&self.endpoint.addr(), token))));
                    return;
                }
                // Followers dial a new host with the all-zero token and a friend who asks brings
                // `ASKING`, so no invite ever has either.
                let token = loop {
                    let t = InviteToken(rand::random());
                    if t != ON_KEY && t != ASKING {
                        break t;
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
            HostCmd::Retire(id) => {
                self.gate.retire(id, (self.clock)());
                self.gate_dirty = true;
            }
            HostCmd::RevokeAll => {
                let members = self.member_keys();
                for k in self.gate.revoke_all(&members) {
                    self.answer_knock(k.id, Answer::Rejected(Reject::InviteRevoked));
                }
                // The gate forgot the former hosts it vouched for. The next host must not vouch
                // for them again from the state.
                forget_former(&mut self.state, |_| true);
                self.gate_dirty = true;
            }
            HostCmd::SetApproval { id, approval } => {
                let members = self.member_keys();
                self.gate.set_approval(id, approval, &members);
                self.gate_dirty = true;
            }
            HostCmd::Admit(id) => self.admit(id, now_ms),
            HostCmd::Deny(id) => {
                if let Some(k) = self.gate.deny(id, (self.clock)()) {
                    self.answer_knock(k.id, Answer::Rejected(Reject::NotAdmitted));
                }
                self.gate_dirty = true;
            }
            HostCmd::SetKnown { devices, done } => {
                self.gate.set_known(devices);
                self.gate_dirty = true;
                self.publish_gate();
                let _ = done.send(());
            }
            HostCmd::SetProfileJoin(code) => {
                self.router
                    .profile_join
                    .send_if_modified(|shared| replace_if_changed(shared, code));
            }
            HostCmd::SetMemberInvite(code) => {
                // Whoever gets the code from a member must still meet the host's Admit.
                let code = code.filter(|code| {
                    crate::ticket::parse_join_code(code.as_str())
                        .is_ok_and(|ticket| !self.gate.skips_the_knock(&ticket.invite))
                });
                self.router
                    .member_invite
                    .send_if_modified(|shared| replace_if_changed(shared, code));
            }
            HostCmd::SetFriends { friends, done } => {
                self.gate.set_friends(friends);
                self.gate_dirty = true;
                self.publish_gate();
                let _ = done.send(());
            }
            HostCmd::Say {
                who,
                session,
                say,
                feeling,
            } => {
                if !self.is_current(who, session) {
                    return;
                }
                // The sender is the connection's member, never a field of the message.
                let Some(peer) = self.state.members.get(&who).map(|m| m.peer) else {
                    return;
                };
                match self.floor.offer(who, peer, say, now_ms) {
                    // Nobody may be listening yet, which is fine: a bubble is of the moment.
                    Ok(said) => {
                        let feeling = feeling_of(&said.say, feeling);
                        let _ = self.router.bubbles.send(Bubble { said, feeling });
                    }
                    Err(_) => self.router.count_hushed(),
                }
            }
            HostCmd::Looks {
                who,
                session,
                looks,
            } => {
                if !self.is_current(who, session) {
                    return;
                }
                // The sender is the connection's member, never a field of the message.
                if let Some(peer) = self.state.members.get(&who).map(|m| m.peer) {
                    self.looks.offer(who, peer, looks, now_ms);
                }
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
                let intent = match intent {
                    Intent::SetAvatar(avatar) => match self.pace_avatar(who, avatar, now_ms) {
                        Some(avatar) => Intent::SetAvatar(avatar),
                        None => return,
                    },
                    // A guest does not choose the order Shuffle plays.
                    Intent::SetTurns { rule, .. } if who != self.me => Intent::SetTurns {
                        rule,
                        seed: rand::random(),
                    },
                    intent => intent,
                };
                // An app before `audiomosh/24` plays no queue in Elected, so its queue takes no
                // vote.
                if let Intent::Vote(Some(k)) = intent
                    && k.source == SourceId::QUEUE
                    && self.version_of(k.member) < Version::V24
                {
                    return self.reject(who, Reject::UnknownStream(k));
                }
                let before = self.state.clone();
                match self
                    .mode_pace
                    .apply(&mut self.state, who, intent.clone(), now_ms)
                {
                    Err(reject) => self.reject(who, reject),
                    Ok(()) => {
                        // Only a change shoots: a no-op, such as a stale Skip, fires nothing.
                        if self.state.epoch != before.epoch
                            && let Some((target, feel)) =
                                shot::of_intent(&before, &self.state, who, &intent)
                        {
                            self.shoot(who, target, feel, now_ms);
                        }
                        let picked = match &intent {
                            Intent::TakeStage(k) | Intent::Vote(Some(k)) => Some(*k),
                            _ => None,
                        };
                        let by = picked.filter(|k| self.state.first_seat() == Some(*k));
                        self.watch_start(by.map(|_| who), before.first_seat(), now_ms);
                    }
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
            HostCmd::Progress {
                who,
                session,
                source,
                progress,
            } => {
                let key = StreamKey {
                    member: who,
                    source,
                };
                // Only the share's owner, for a share the room lists, the queue source included.
                if self.is_current(who, session) && self.state.is_published(key) {
                    self.watch_seek(key, progress, now_ms);
                    let wait = self.board.holds(key);
                    self.progress.offer(key, progress, now_ms, wait);
                }
            }
            HostCmd::Love { who, session, play } => {
                if !self.is_current(who, session) {
                    return;
                }
                if who != self.me && !self.take_intent_token(who) {
                    self.router.count_intent_limited();
                    return;
                }
                self.love(who, play);
            }
            HostCmd::Press {
                who,
                session,
                key,
                action,
            } => {
                if !self.is_current(who, session) {
                    return;
                }
                // Each refused press gets an answer, so a flood of them shares the intent limit
                // and gets none past it.
                if who != self.me && !self.take_intent_token(who) {
                    self.router.count_intent_limited();
                    return;
                }
                // `who` comes from the connection the press arrived on, never from the message.
                match self.desk.press(&self.state, who, key, action, now_ms) {
                    Ok(f) => self.forward_press(f),
                    Err(result) => self.tell_presser(Answered {
                        to: who,
                        key,
                        action,
                        result,
                    }),
                }
                // A press that a full table pushed out hears so now.
                for a in self.desk.expire(&self.state, now_ms) {
                    self.tell_presser(a);
                }
            }
            HostCmd::Answer {
                who,
                session,
                id,
                result,
            } => {
                if self.is_current(who, session)
                    && let Some(a) = self.desk.answer(&self.state, who, id, result)
                {
                    // The sharer's player did it: the key the member pressed shoots.
                    if a.result == MediaResult::Done {
                        self.shoot(a.to, Target::Key(a.action), Feel::Tap, now_ms);
                    }
                    self.tell_presser(a);
                }
            }
            HostCmd::LovesCurrent { who, session, play } => {
                if !self.is_current(who, session) {
                    return;
                }
                if who != self.me && !self.take_intent_token(who) {
                    self.router.count_intent_limited();
                    return;
                }
                let now = self.stage_plays();
                self.fans.set(&mut self.state, &now, who, play);
            }
            HostCmd::Busy { who, session, menu } => {
                if !self.is_current(who, session) {
                    return;
                }
                if who != self.me && !self.take_intent_token(who) {
                    self.router.count_intent_limited();
                    return;
                }
                self.at_work.set(who, menu, now_ms);
            }
            HostCmd::OwnDelay { who, session, ms } => {
                if self.is_current(who, session) {
                    self.delays.own(who, ms);
                }
            }
            HostCmd::Leave { who, session, why } => {
                if self.is_current(who, session) {
                    match why {
                        Why::Left => self.remove(who, CLOSE_ROOM_ENDED, b"left the room"),
                        // Not the room-ended code: a guest on another version may rejoin.
                        Why::Broke => self.remove(who, CLOSE_PROTOCOL, b"broke the protocol"),
                    }
                }
            }
            HostCmd::Lost { who, session } => {
                if self.is_current(who, session) {
                    self.lose(who, now_ms);
                }
            }
            HostCmd::Transfer { .. } => unreachable!("`command` takes a transfer"),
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
                self.kicks += 1;
                forget_former(&mut self.state, |p| *p == peer);
                self.lost.retain(|g| g.peer != peer);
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
                // At the card the member had: the app keeps its box for a moment.
                self.shoot(self.me, Target::Member(who), Feel::Tap, now_ms);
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

    /// The avatar to show for `who` now, or `None` while it waits for the pace. A pace outlives
    /// its member, as an intent bucket does, so leaving and rejoining refills nothing.
    fn pace_avatar(&mut self, who: MemberIdx, avatar: Avatar, now_ms: u64) -> Option<Avatar> {
        let Some(peer) = self.state.members.get(&who).map(|m| m.peer) else {
            return Some(avatar); // `apply` refuses a sender that is not in the room
        };
        let fresh = || (peer, Pace::new(now_ms));
        let held = self.avatar_paces.entry(who).or_insert_with(fresh);
        if held.0 != peer {
            *held = fresh();
        }
        held.1.offer(avatar, now_ms)
    }

    /// Shows each waiting avatar whose pace allows it now. A waiting avatar whose member left,
    /// or whose index another peer holds now, goes.
    fn release_avatars(&mut self, now_ms: u64) {
        let mut due = Vec::new();
        for (who, (peer, pace)) in self.avatar_paces.iter_mut() {
            if self.state.members.get(who).is_none_or(|m| m.peer != *peer) {
                pace.cancel();
            } else if let Some(avatar) = pace.release(now_ms) {
                due.push((*who, avatar));
            }
        }
        for (who, avatar) in due {
            let _ = apply(&mut self.state, who, Intent::SetAvatar(avatar), now_ms);
        }
    }

    /// `who`'s connection is gone: it is away for `AWAY_GRACE`, and may come back to its index.
    fn lose(&mut self, who: MemberIdx, now_ms: u64) {
        let until = now_ms.saturating_add(AWAY_GRACE.as_millis() as u64);
        away(&mut self.state, who, until);
        self.volley.leave(who);
        self.at_work.leave(who);
        self.delays.leave(who);
        let sink = self.router.sinks.write().unwrap().remove(&who);
        self.router.forget_member(who);
        if let Some(Sink {
            out: Out::Conn(conn),
            ..
        }) = sink
        {
            conn.close(0u32.into(), b"lost");
        }
    }

    fn is_current(&self, who: MemberIdx, session: u64) -> bool {
        self.router.holds(who, session)
    }

    /// Drops `who` from the room. A guest's connection closes after `CLOSE_GRACE` even when its
    /// writer is stuck behind flow control, and the close ends every task that serves it.
    fn remove(&mut self, who: MemberIdx, code: u32, reason: &'static [u8]) {
        leave(&mut self.state, who);
        self.volley.leave(who);
        self.at_work.leave(who);
        self.delays.leave(who);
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

    pub(crate) fn follow_play(&mut self) {
        let now = self.stage_plays();
        self.fans.follow(&mut self.state, &now);
    }

    fn stage_plays(&self) -> Vec<Play> {
        love::stage_plays(&self.state, self.board.shown())
    }

    /// Forwards `who`'s love for `play` to the play's owner, once, and only for a play on
    /// stage. The sender hears nothing back. A love for the host's own play shows here. A love
    /// for a guest's play is spent only with a slot in the owner's control channel. One for an
    /// owner who is away waits in `loves` until `add` brings the owner back, and one for a full
    /// channel is dropped and may come again.
    fn love(&mut self, who: MemberIdx, play: Play) {
        let now = self.stage_plays();
        let Some(to) = love::owner(&self.state, play) else {
            return;
        };
        if to == self.me {
            if self.loves.take(&self.state, &now, who, play).is_some()
                && let Some(l) =
                    self.loved_mine
                        .heard(&self.state, self.board.shown(), self.me, who, play)
            {
                let _ = self.events.try_send(RoomEvent::Loved {
                    name: l.name,
                    title: l.title,
                });
            }
            return;
        }
        let sinks = self.router.sinks.read().unwrap();
        // A guest with no sink is away, and `take` holds its love.
        let permit = match sinks.get(&to).and_then(|s| s.ctrl.as_ref()) {
            Some(ctrl) => match ctrl.try_reserve() {
                Ok(permit) => Some(permit),
                Err(_) => return,
            },
            None => None,
        };
        if self.loves.take(&self.state, &now, who, play).is_some()
            && let Some(permit) = permit
        {
            permit.send(HostMsg::Loved { by: who, play });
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
            avatar,
            listen_only,
            verified,
            addr,
            invite,
            conn,
            ctrl,
            reply,
        } = a;
        let me = |name| Profile {
            name,
            avatar,
            listen_only,
            pass: None,
        };
        let now = (self.clock)();
        let members = self.member_keys();
        self.gate_dirty = true;
        // The handshake closes the host's own key first. If one got here, its join would take
        // over the host's own member.
        let answer = if peer == self.host {
            Answer::Unknown
        } else {
            match self
                .gate
                .enter(&invite, peer, verified.as_ref(), &members, now)
            {
                Err(r) => r.into(),
                Ok(Door::Rejoin) => {
                    let line = Line { conn, ctrl };
                    let answer = self.add(peer, me(name), verified, addr, line, None);
                    self.friend_here(&answer, verified, peer);
                    answer
                }
                Ok(Door::Friend) => {
                    let line = Line { conn, ctrl };
                    let answer = self.add(peer, me(name), verified, addr, line, None);
                    if let (Answer::Joined(..), Some(pass)) = (&answer, verified) {
                        let _ = self.events.try_send(RoomEvent::FriendJoined {
                            discord: pass.discord(),
                            device: peer,
                        });
                    }
                    answer
                }
                Ok(Door::Join(id)) => {
                    let line = Line { conn, ctrl };
                    let answer = self.add(peer, me(name), verified, addr, line, Some(id));
                    self.friend_here(&answer, verified, peer);
                    answer
                }
                Ok(door @ (Door::Knock(_) | Door::FriendKnock(_))) => {
                    let via = match door {
                        Door::FriendKnock(friend) => Via::Friend(friend),
                        Door::Knock(id) => Via::Invite(id),
                        _ => unreachable!("matched above"),
                    };
                    match self.gate.knock(peer, name, via, now) {
                        Err(r) => r.into(),
                        Ok((knock, replaced)) => {
                            if let Some(old) = replaced {
                                self.answer_knock(old.id, Answer::Replaced);
                            }
                            let (tx, rx) = oneshot::channel();
                            self.waiting.insert(
                                knock,
                                Waiting {
                                    avatar,
                                    listen_only,
                                    verified,
                                    addr,
                                    conn,
                                    ctrl,
                                    reply: tx,
                                },
                            );
                            Answer::Knocking(knock, rx)
                        }
                    }
                }
            }
        };
        // The handshake task waits for this answer, so it is gone only if it panicked.
        if let Err(answer) = reply.send(answer) {
            self.undo(answer);
        }
    }

    /// Says [`RoomEvent::FriendHere`] for a guest with a checked pass that the room took.
    fn friend_here(&self, answer: &Answer, pass: Option<VerifiedPass>, device: PeerId) {
        if let (Answer::Joined(..), Some(pass)) = (answer, pass) {
            let _ = self.events.try_send(RoomEvent::FriendHere {
                discord: pass.discord(),
                device,
            });
        }
    }

    fn admit(&mut self, id: KnockId, now_ms: u64) {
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
            Profile {
                name: knock.name.clone(),
                avatar: w.avatar,
                listen_only: w.listen_only,
                pass: None,
            },
            w.verified,
            w.addr,
            Line {
                conn: w.conn,
                ctrl: w.ctrl,
            },
            knock.via.invite(),
        );
        self.friend_here(&answer, w.verified, knock.peer);
        match &answer {
            Answer::Rejected(reason) => {
                let _ = self.events.try_send(RoomEvent::AdmitFailed {
                    name: knock.name,
                    reason: reason.clone(),
                });
            }
            Answer::Joined(idx, _) => self.shoot(self.me, Target::Member(*idx), Feel::Tap, now_ms),
            _ => {}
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
        me: Profile,
        verified: Option<VerifiedPass>,
        addr: PeerAddr,
        line: Line,
        via: Option<InviteId>,
    ) -> Answer {
        let Line { conn, ctrl } = line;
        // A member before `/27` runs a reducer whose round robin plays no queue, so its queue
        // task never publishes there and its queue is no turn.
        let version = crate::net::version(&conn);
        let checked = Checked {
            legacy_queue: version < Version::V27,
            verified: verified.is_some(),
        };
        let idx = match join_as(&mut self.state, peer, me, addr, checked) {
            Ok(idx) => idx,
            Err(reject) => return Answer::Rejected(reject),
        };
        // Its `Hello` brought the avatar it has now, newer than any change still waiting.
        if let Some((held, pace)) = self.avatar_paces.get_mut(&idx)
            && *held == peer
        {
            pace.cancel();
        }
        // It is back, so this host stops probing it. Were it kicked or to leave later, a lost
        // entry would let a device that is no longer a member claim the room.
        self.lost.retain(|g| g.peer != peer);
        for k in self.gate.joined(peer, via, verified.as_ref()) {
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
                ctrl: Some(ctrl.clone()),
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
        // Loves held while it was away, each taken now as a new love. A task sends them as its
        // writer drains its channel, after the Welcome and the songs, so none needs a free slot
        // before the writer starts.
        let now = self.stage_plays();
        let mut loved = Vec::new();
        // An owner on `/28` keeps the loves it showed across its connections, so it gets every
        // love kept for its plays on stage, held ones included: one that went out on a link that
        // died before this host noticed reaches it now, and one it showed shows nothing again.
        // An older owner shows each love its connection has not seen, so it gets the held ones.
        let restate = version >= Version::V28;
        for (by, play) in self.loves.back(&self.state, idx) {
            if self.loves.take(&self.state, &now, by, play).is_some() && !restate {
                loved.push(HostMsg::Loved { by, play });
            }
        }
        if restate {
            for &play in &now {
                if love::owner(&self.state, play) == Some(idx) {
                    let senders = self.loves.senders(&self.state, play);
                    loved.extend(senders.into_iter().map(|by| HostMsg::Loved { by, play }));
                }
            }
        }
        if !loved.is_empty() {
            tokio::spawn(async move {
                for msg in loved {
                    if ctrl.send(msg).await.is_err() {
                        return;
                    }
                }
            });
        }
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

/// A connection whose first message was a `Hello`.
pub(crate) struct Greeted {
    pub conn: Connection,
    pub send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<GuestMsg>,
    /// The protocol the connection negotiated.
    version: Version,
    pub peer: PeerId,
    name: String,
    avatar: Avatar,
    listen_only: bool,
    pass: Option<Pass>,
    addr: PeerAddr,
    invite: InviteToken,
}

impl Greeted {
    /// What its pass proves at `now_ms`, against the key its connection proved. The door and the
    /// gate ask this and never read the pass.
    fn verified(&self, keys: &[ServiceKey], now_ms: u64) -> Option<VerifiedPass> {
        VerifiedPass::of(self.pass, keys, &self.peer, now_ms)
    }
}

/// The first message of a connection.
pub(crate) enum First {
    Hello(Box<Greeted>),
    Probe { conn: Connection, send: SendStream },
}

/// Reads the first message of a new connection. `allowed` sees the key, which the TLS handshake
/// proved, before anything is read, and a key it refuses is closed at once, without a word.
pub(crate) async fn first(
    accepting: Accepting,
    allowed: impl FnOnce(PeerId) -> bool,
) -> Result<First> {
    let conn = accepting.await?;
    let peer = PeerId(*conn.remote_id().as_bytes());
    if !allowed(peer) {
        conn.close(CLOSE_UNKNOWN_INVITE.into(), b"unknown invite");
        bail!("key not allowed");
    }
    let (send, mut recv) = conn.accept_bi().await?;
    let version = crate::net::version(&conn);
    let mut dec = FrameDecoder::<GuestMsg>::speaking(version);
    match read_msg(&mut recv, &mut dec).await? {
        Some(GuestMsg::Hello {
            invite,
            name,
            addr,
            avatar,
            listen_only,
            pass,
        }) => Ok(First::Hello(Box::new(Greeted {
            conn,
            send,
            recv,
            dec,
            version,
            peer,
            name,
            avatar,
            listen_only,
            pass,
            addr,
            invite,
        }))),
        Some(GuestMsg::Probe) => Ok(First::Probe { conn, send }),
        _ => {
            conn.close(CLOSE_PROTOCOL.into(), b"expected hello");
            bail!("first message was not Hello or Probe");
        }
    }
}

/// Sends `msg` as the only answer on a connection, then closes it. Bounded, so a peer that
/// withholds stream credit cannot keep the task alive.
pub(crate) async fn answer_once(conn: Connection, mut send: SendStream, msg: HostMsg, code: u32) {
    let _ = tokio::time::timeout(CLOSE_GRACE, async {
        let _ = write_msg(&mut send, &msg, crate::net::version(&conn)).await;
        finish_flush(&mut send).await;
    })
    .await;
    conn.close(code.into(), b"answered");
}

/// Only the first message and the door list run under the deadline and can be evicted. A probe
/// gets this host's term and nothing else.
async fn handshake(accepting: Accepting, ctx: Arc<Ctx>, evicted: oneshot::Receiver<()>) {
    // A friend-link connection leaves here for its own answerer. Until its handshake says which
    // it is, it is under this slot and this deadline like any other.
    let first = async {
        let accepting = crate::friend::sort(ctx.host, accepting).await?;
        Some(hello(accepting, &ctx).await)
    };
    let greeted = tokio::select! {
        _ = evicted => return,
        hello = tokio::time::timeout(HELLO_DEADLINE, first) => hello,
    };
    match greeted {
        Ok(Some(Ok(First::Hello(g)))) => enter(*g, ctx).await,
        Ok(Some(Ok(First::Probe { conn, send }))) => {
            let term = ctx.router.state.borrow().term;
            answer_once(conn, send, HostMsg::Claim { term }, 0).await;
        }
        _ => {}
    }
}

/// Hands a greeted guest to the actor. Once the arrival is queued the task always waits for the
/// answer, so the actor never adds a member that has no reader or writer.
async fn enter(greeted: Greeted, ctx: Arc<Ctx>) {
    let verified = greeted.verified(ctx.keys, (ctx.clock)());
    let Greeted {
        conn,
        mut send,
        mut recv,
        mut dec,
        version,
        peer,
        name,
        avatar,
        listen_only,
        pass: _,
        addr,
        invite,
    } = greeted;
    let (ctrl, ctrl_rx) = mpsc::channel(8);
    let (reply, reply_rx) = oneshot::channel();
    let arrival = Arrival {
        peer,
        name,
        avatar,
        listen_only,
        verified,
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
    tokio::spawn(control_reader(
        conn.clone(),
        recv,
        dec,
        idx,
        session,
        ctx.cmd.clone(),
    ));
    tokio::spawn(datagram_reader(
        conn.clone(),
        idx,
        session,
        ctx.router.clone(),
    ));
    let watches = Watches {
        state: ctx.router.state.subscribe(),
        playing: ctx.router.playing.subscribe(),
        progress: ctx.router.progress.subscribe(),
        bubbles: ctx.router.bubbles.subscribe(),
        looks: ctx.router.looks.subscribe(),
        shots: ctx.router.shots.subscribe(),
        at_work: ctx.router.at_work.subscribe(),
        delays: ctx.router.delays.subscribe(),
        // A member that only listens has no profile to put it on.
        profile_join: (version >= Version::V35 && !listen_only)
            .then(|| ctx.router.profile_join.subscribe()),
        member_invite: (version >= Version::V36 && !listen_only)
            .then(|| ctx.router.member_invite.subscribe()),
    };
    let router = ctx.router.clone();
    let seated = move || router.holds(idx, session);
    control_writer(conn, &mut send, version, idx, seated, watches, ctrl_rx).await;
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
    let version = crate::net::version(conn);
    let told =
        tokio::time::timeout(CLOSE_GRACE, write_msg(send, &HostMsg::Knocking, version)).await;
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
            let why = Why::Left;
            let _ = ctx.cmd.send(HostCmd::Leave { who, session, why }).await;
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
        let _ = write_msg(send, &HostMsg::Rejected(reject), crate::net::version(conn)).await;
        finish_flush(send).await;
    })
    .await;
    conn.close(CLOSE_PROTOCOL.into(), b"join refused");
}

/// Reads the first message and checks it against the door list, so a made-up token is closed
/// here, still under the deadline and evictable, and never reaches the actor's queue. The host's
/// own key is closed before anything is read. A probe is answered only for a key that may
/// rejoin on its own: a member, the host this one took over from, or a member it lost.
async fn hello(accepting: Accepting, ctx: &Ctx) -> Result<First> {
    let host = ctx.host;
    let first = first(accepting, |peer| peer != host).await?;
    let now = (ctx.clock)();
    match first {
        First::Hello(mut g) => {
            // The actor checks the pass again when it asks the gate.
            let verified = VerifiedPass::of(g.pass, ctx.keys, &g.peer, now);
            let checked = ctx
                .door
                .borrow()
                .check(&g.invite, &g.peer, verified.as_ref(), now);
            if let Err(refusal) = checked {
                match refusal.reject() {
                    Some(reject) => refuse(&g.conn, &mut g.send, reject).await,
                    None => g.conn.close(CLOSE_UNKNOWN_INVITE.into(), b"unknown invite"),
                }
                bail!("turned away at the door: {refusal}");
            }
            Ok(First::Hello(g))
        }
        First::Probe { conn, send } => {
            let peer = PeerId(*conn.remote_id().as_bytes());
            if !ctx.door.borrow().may_rejoin(&peer, now) {
                conn.close(CLOSE_UNKNOWN_INVITE.into(), b"unknown invite");
                bail!("a probe from a key that may not rejoin");
            }
            Ok(First::Probe { conn, send })
        }
    }
}

/// Asks the endpoint at `addr` whether it hosts the room. `Some(term)` when it claims to.
async fn probe(endpoint: &Endpoint, addr: iroh::EndpointAddr) -> Option<u64> {
    let conn = crate::net::connect(endpoint, addr).await.ok()?;
    let version = crate::net::version(&conn);
    let answer = async {
        let (mut send, mut recv) = conn.open_bi().await.ok()?;
        write_msg(&mut send, &GuestMsg::Probe, version).await.ok()?;
        let mut dec = FrameDecoder::<HostMsg>::speaking(version);
        match read_msg(&mut recv, &mut dec).await {
            Ok(Some(HostMsg::Claim { term })) => Some(term),
            _ => None,
        }
    }
    .await;
    conn.close(0u32.into(), b"probed");
    answer
}

async fn control_reader(
    conn: Connection,
    mut recv: RecvStream,
    mut dec: FrameDecoder<GuestMsg>,
    who: MemberIdx,
    session: u64,
    cmd: mpsc::Sender<HostCmd>,
) {
    let mut songs = Songs::new(Instant::now());
    let mut release = tokio::time::interval(Duration::from_secs_f64(1.0 / SONG_RATE));
    release.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let leave = |why| HostCmd::Leave { who, session, why };
    let end = loop {
        // Reading is cancel-safe: a read consumes nothing from the stream until it returns.
        let read = tokio::select! {
            read = read_msg(&mut recv, &mut dec) => read,
            _ = release.tick(), if songs.waiting() => {
                if let Some((source, word)) = songs.release(Instant::now())
                    && cmd.send(word.into_cmd(who, session, source)).await.is_err()
                {
                    return;
                }
                continue;
            }
        };
        let msg = match read {
            Ok(Some(GuestMsg::Intent(intent))) => {
                // Intents pass songs that wait, so a song for a share that stops goes with it,
                // and never lands on a later share that reuses the source id.
                if let Intent::Unpublish(source) = intent {
                    songs.forget(source);
                }
                HostCmd::Intent {
                    who,
                    session,
                    intent,
                }
            }
            Ok(Some(GuestMsg::Subscribe(keys))) => HostCmd::Subscribe { who, session, keys },
            Ok(Some(GuestMsg::Say(say))) => HostCmd::Say {
                who,
                session,
                say,
                feeling: Feeling::Plain,
            },
            Ok(Some(GuestMsg::SayFelt(words, feeling))) => HostCmd::Say {
                who,
                session,
                say: Say::Typed(words),
                feeling,
            },
            Ok(Some(GuestMsg::Looks(looks))) => HostCmd::Looks {
                who,
                session,
                looks,
            },
            Ok(Some(GuestMsg::Playing(source, playing))) => {
                match songs.offer(source, Word::Song(playing), Instant::now()) {
                    Some((source, word)) => word.into_cmd(who, session, source),
                    None => continue,
                }
            }
            Ok(Some(GuestMsg::Progress(source, progress))) => {
                let now = Instant::now();
                match songs.offer(source, Word::Progress(progress, now), now) {
                    Some((source, word)) => word.into_cmd(who, session, source),
                    None => continue,
                }
            }
            Ok(Some(GuestMsg::Love(play))) => HostCmd::Love { who, session, play },
            Ok(Some(GuestMsg::Press(key, action))) => HostCmd::Press {
                who,
                session,
                key,
                action,
            },
            Ok(Some(GuestMsg::Answer(id, result))) => HostCmd::Answer {
                who,
                session,
                id,
                result,
            },
            Ok(Some(GuestMsg::LovesCurrent(play))) => HostCmd::LovesCurrent { who, session, play },
            Ok(Some(GuestMsg::Busy(menu))) => HostCmd::Busy {
                who,
                session,
                menu: menu.map(Menu::from_byte),
            },
            // The member is the connection's, not the message's.
            Ok(Some(GuestMsg::OwnDelay(ms))) => HostCmd::OwnDelay { who, session, ms },
            Ok(Some(GuestMsg::Bye)) => break leave(Why::Left),
            // A broken protocol ends the session too: a repeated Hello, a Probe, a bad frame.
            Ok(Some(_)) => break leave(Why::Broke),
            Err(e) if e.is::<WireError>() => break leave(Why::Broke),
            // A guest that left can close before its Bye is read.
            Ok(None) | Err(_) if left(&conn) => break leave(Why::Left),
            // The connection dropped: the guest is away and may come back.
            Ok(None) | Err(_) => break HostCmd::Lost { who, session },
        };
        if cmd.send(msg).await.is_err() {
            return;
        }
    };
    let _ = cmd.send(end).await;
}

/// What a guest says about one of its shares: what it plays, or how far it has played and when
/// the reader read that.
#[derive(Debug, PartialEq)]
enum Word {
    Song(Option<Playing>),
    Progress(Option<Progress>, Instant),
}

impl Word {
    fn same_kind(&self, other: &Word) -> bool {
        matches!(
            (self, other),
            (Word::Song(_), Word::Song(_)) | (Word::Progress(..), Word::Progress(..))
        )
    }

    /// The actor's command for it. A progress that waited at the reader is aged by its wait.
    fn into_cmd(self, who: MemberIdx, session: u64, source: SourceId) -> HostCmd {
        match self {
            Word::Song(playing) => HostCmd::Playing {
                who,
                session,
                source,
                playing,
            },
            Word::Progress(progress, read) => HostCmd::Progress {
                who,
                session,
                source,
                progress: progress.map(|p| p.after(read.elapsed().as_millis() as u64)),
            },
        }
    }
}

/// The songs and progress one guest's reader passes on, together: at most [`SONG_RATE`] a second
/// after a burst of [`SONG_BURST`]. Faster ones wait, the newest of each kind for each source,
/// oldest first.
struct Songs {
    bucket: Bucket,
    waiting: VecDeque<(SourceId, Word)>,
}

impl Songs {
    fn new(now: Instant) -> Songs {
        Songs {
            bucket: Bucket::new(SONG_RATE, SONG_BURST, now),
            waiting: VecDeque::new(),
        }
    }

    fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The word to pass on now, or `None` when it waits. A word for a source that has one of its
    /// kind waiting takes its place.
    fn offer(&mut self, source: SourceId, word: Word, now: Instant) -> Option<(SourceId, Word)> {
        if let Some(slot) = self
            .waiting
            .iter_mut()
            .find(|(s, w)| *s == source && w.same_kind(&word))
        {
            slot.1 = word;
            return None;
        }
        if self.waiting.is_empty() && self.bucket.take(now) {
            return Some((source, word));
        }
        if self.waiting.len() >= MAX_WAITING_SONGS {
            self.waiting.pop_front();
        }
        self.waiting.push_back((source, word));
        None
    }

    /// Drops the words waiting for `source`, if any do.
    fn forget(&mut self, source: SourceId) {
        self.waiting.retain(|(s, _)| *s != source);
    }

    /// The oldest waiting word, once the rate allows it.
    fn release(&mut self, now: Instant) -> Option<(SourceId, Word)> {
        if self.waiting.is_empty() || !self.bucket.take(now) {
            return None;
        }
        self.waiting.pop_front()
    }
}

/// Gives each guest until `deadline` to read the state that names `to` and close, then closes
/// the rest with `CLOSE_MOVED` and `to`'s index. A close from this side could discard a state
/// the guest has not read.
async fn close_moved(conns: Vec<Connection>, to: MemberIdx, deadline: tokio::time::Instant) {
    for c in &conns {
        let _ = tokio::time::timeout_at(deadline, c.closed()).await;
    }
    for c in &conns {
        if c.close_reason().is_none() {
            c.close(CLOSE_MOVED.into(), &[to.0]);
        }
    }
}

/// Whether the guest closed because it read a state that names another host, as every version
/// since 0.4.0 does.
fn read_the_move(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == 0u32.into() && &c.reason[..] == b"moved"
    )
}

/// Whether the guest closed the connection because it left the room.
fn left(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_LEFT.into()
    )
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
    progress: watch::Receiver<Progresses>,
    bubbles: broadcast::Receiver<Bubble>,
    looks: watch::Receiver<LooksTable>,
    shots: broadcast::Receiver<Shot>,
    at_work: watch::Receiver<AtWork>,
    delays: watch::Receiver<Delays>,
    /// `None` for a guest that has no use for the join code.
    profile_join: Option<watch::Receiver<Option<ProfileJoinCode>>>,
    /// `None` for a guest that has no friends to invite.
    member_invite: Option<watch::Receiver<Option<ProfileJoinCode>>>,
}

/// The next change to a join code, or never for a guest that has no use for it.
async fn code_changed(
    rx: &mut Option<watch::Receiver<Option<ProfileJoinCode>>>,
) -> Option<ProfileJoinCode> {
    if let Some(rx) = rx
        && rx.changed().await.is_ok()
    {
        return rx.borrow_and_update().clone();
    }
    std::future::pending().await
}

/// The board as a guest reads it: each menu as its byte.
fn at_work_msg(at_work: &AtWork) -> HostMsg {
    HostMsg::Busy(
        at_work
            .iter()
            .map(|(m, menu)| (*m, menu.to_byte()))
            .collect(),
    )
}

/// The songs a guest was sent, by allocation. A `Weak` keeps the allocation's address, so no new
/// song can take it, but not the song itself, so a writer that waits on a slow guest holds no
/// songs the board has replaced.
type Sent = HashMap<StreamKey, Weak<Playing>>;

/// The shares whose song differs from what the guest was sent: gone from `now`, or a new entry.
/// Entries are told apart by their allocation: the board makes a new one for every change.
fn songs_to_send(sent: &Sent, now: &Shown) -> Vec<StreamKey> {
    let mut out: Vec<StreamKey> = sent
        .keys()
        .filter(|k| !now.contains_key(k))
        .copied()
        .collect();
    out.extend(
        now.iter()
            .filter(|(k, p)| sent.get(k).is_none_or(|old| !same_song(old, p)))
            .map(|(k, _)| *k),
    );
    out
}

fn same_song(sent: &Weak<Playing>, now: &Arc<Playing>) -> bool {
    std::ptr::eq(sent.as_ptr(), Arc::as_ptr(now))
}

/// The message that brings share `k` from what the guest was sent to `now`, with `sent`
/// updated to match, or nothing when it already matches. Copies one song at most.
fn song_update(sent: &mut Sent, k: StreamKey, now: Option<Arc<Playing>>) -> Option<HostMsg> {
    let Some(p) = now else {
        return sent.remove(&k).map(|_| HostMsg::Playing(k, None));
    };
    if sent.get(&k).is_some_and(|old| same_song(old, &p)) {
        return None;
    }
    sent.insert(k, Arc::downgrade(&p));
    Some(HostMsg::Playing(k, Some((*p).clone())))
}

/// Share `k`'s turn in a writer: the song the board holds for it now, if the guest was not sent
/// it, and before it the newest state, if one is waiting. The song is read first: the actor
/// publishes a state before the songs it allows, so a state read after the song lists the song's
/// share, even one that left while the writer waited and came back under the same key. A share
/// that left reads as `None`.
fn song_turn(
    k: StreamKey,
    state_rx: &mut watch::Receiver<RoomState>,
    playing_rx: &watch::Receiver<Shown>,
    sent: &mut Sent,
) -> (Option<HostMsg>, Option<HostMsg>) {
    let now = playing_rx.borrow().get(&k).cloned();
    let state = state_rx
        .has_changed()
        .unwrap_or(false)
        .then(|| HostMsg::State(state_rx.borrow_and_update().clone()));
    (state, song_update(sent, k, now))
}

/// The progress a guest was sent for each share, as the board stamped it.
type Told = HashMap<StreamKey, Timed>;

/// The shares whose progress differs from what the guest was told: gone, or stamped anew.
fn progress_to_send(told: &Told, now: &Progresses) -> Vec<StreamKey> {
    let mut out: Vec<StreamKey> = told
        .keys()
        .filter(|k| !now.contains_key(k))
        .copied()
        .collect();
    out.extend(
        now.iter()
            .filter(|(k, t)| told.get(k) != Some(t))
            .map(|(k, _)| *k),
    );
    out
}

/// Share `k`'s progress turn in a writer, as [`song_turn`] for songs: the newest state first if
/// one waits, then the progress the board holds now, aged to this moment, if the guest was not
/// told it.
fn progress_turn(
    k: StreamKey,
    state_rx: &mut watch::Receiver<RoomState>,
    progress_rx: &watch::Receiver<Progresses>,
    told: &mut Told,
) -> (Option<HostMsg>, Option<HostMsg>) {
    let now = progress_rx.borrow().get(&k).copied();
    let state = state_rx
        .has_changed()
        .unwrap_or(false)
        .then(|| HostMsg::State(state_rx.borrow_and_update().clone()));
    let msg = match now {
        None => told.remove(&k).map(|_| HostMsg::Progress(k, None)),
        Some(t) if told.get(&k) == Some(&t) => None,
        Some(t) => {
            told.insert(k, t);
            Some(HostMsg::Progress(k, Some(t.now())))
        }
    };
    (state, msg)
}

/// Writes each share's turn in `keys`: [`song_turn`] or [`progress_turn`]. False once a write
/// fails. Each turn reads its share only when it comes, so a guest that withholds stream credit
/// makes the writer hold one song, not a board of copies.
async fn write_turns(
    send: &mut SendStream,
    peer: Peer,
    keys: Vec<StreamKey>,
    state_rx: &mut watch::Receiver<RoomState>,
    rr_sent: &mut RoundRobinSent,
    mut turn: impl FnMut(
        StreamKey,
        &mut watch::Receiver<RoomState>,
    ) -> (Option<HostMsg>, Option<HostMsg>),
) -> bool {
    for k in keys {
        let (state, msg) = turn(k, state_rx);
        for msg in state.iter().chain(&msg) {
            if !write_with_round_robin(send, peer, msg, rr_sent).await {
                return false;
            }
        }
    }
    true
}

struct RoundRobinSent {
    last: Option<Box<Turns>>,
}

impl RoundRobinSent {
    fn after(&mut self, msg: &HostMsg) -> Option<HostMsg> {
        let (HostMsg::Welcome { state, .. } | HostMsg::State(state)) = msg else {
            return None;
        };
        if self.last == state.turns {
            return None;
        }
        self.last = state.turns.clone();
        Some(HostMsg::Turns(state.turns_at(turns_clock_ms())))
    }
}

async fn write_with_round_robin(
    send: &mut SendStream,
    peer: Peer,
    msg: &HostMsg,
    rr_sent: &mut RoundRobinSent,
) -> bool {
    if write_msg(send, msg, peer).await.is_err() {
        return false;
    }
    match rr_sent.after(msg) {
        Some(t) => write_msg(send, &t, peer).await.is_ok(),
        None => true,
    }
}

async fn write_state_first(
    send: &mut SendStream,
    peer: Peer,
    state_rx: &mut watch::Receiver<RoomState>,
    rr_sent: &mut RoundRobinSent,
) -> bool {
    if !state_rx.has_changed().unwrap_or(false) {
        return true;
    }
    let state = HostMsg::State(state_rx.borrow_and_update().clone());
    write_with_round_robin(send, peer, &state, rr_sent).await
}

async fn write_released_shots(
    send: &mut SendStream,
    peer: Peer,
    shots_rx: &mut broadcast::Receiver<Shot>,
    state_rx: &mut watch::Receiver<RoomState>,
    rr_sent: &mut RoundRobinSent,
) -> bool {
    loop {
        let shot = match shots_rx.try_recv() {
            Ok(shot) => shot,
            Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(_) => return true,
        };
        if !write_state_first(send, peer, state_rx, rr_sent).await
            || !write_with_round_robin(send, peer, &shot_msg(shot), rr_sent).await
        {
            return false;
        }
    }
}

fn shot_msg(shot: Shot) -> HostMsg {
    HostMsg::Shot {
        from: shot.from,
        aim: shot.target.aim(),
    }
}

/// The message that shows a bubble: typed words with a feeling go as `SaidFelt`, everything else
/// as `Said`. `write_msg` sends a guest on an older version the plain `Said`.
fn said_msg(Bubble { said, feeling }: Bubble) -> HostMsg {
    match said.say {
        Say::Typed(words) if feeling != Feeling::Plain => HostMsg::SaidFelt {
            id: said.id,
            from: said.from,
            words,
            feeling,
        },
        say => HostMsg::Said(Said { say, ..said }),
    }
}

/// The message that sends the whole table of looks.
fn looks_msg(table: LooksTable) -> HostMsg {
    HostMsg::Looks(table.into_iter().collect())
}

/// What a writer sends next: one message, or the songs or progress that changed.
enum Next {
    Msg(HostMsg),
    AfterShots(HostMsg),
    Songs(Vec<StreamKey>),
    Progress(Vec<StreamKey>),
    /// A shot or the board, which name members and queue rows, so the state that lists them
    /// goes first.
    AfterState(HostMsg),
}

/// Writes the welcome, then the latest snapshot after each change, and what each share plays
/// and, to a guest that speaks [`Version::V21`], how far it has played, whenever that changes. To
/// a guest that speaks [`Version::V25`] it also writes each shot and who works in which menu. A
/// slow guest skips snapshots, songs, progress and shots instead of queueing them. A guest never
/// hears of a song or a progress before the state that lists its share, nor of a shot or a menu
/// before the state that shows what it hit or who works in it. A guest that `seated` says is no
/// member any more, as one that was kicked and whose connection lingers, hears no join code.
async fn control_writer(
    conn: Connection,
    send: &mut SendStream,
    version: Version,
    you: MemberIdx,
    seated: impl Fn() -> bool,
    w: Watches,
    mut ctrl_rx: mpsc::Receiver<HostMsg>,
) {
    let Watches {
        state: mut state_rx,
        playing: mut playing_rx,
        progress: mut progress_rx,
        bubbles: mut bubbles_rx,
        looks: mut looks_rx,
        shots: mut shots_rx,
        at_work: mut at_work_rx,
        delays: mut delays_rx,
        profile_join: mut profile_join_rx,
        member_invite: mut member_invite_rx,
    } = w;
    let peer = Peer::new(version).member(you);
    let welcome = HostMsg::Welcome {
        you,
        state: state_rx.borrow_and_update().clone(),
    };
    let mut rr_sent = RoundRobinSent { last: None };
    if !write_with_round_robin(send, peer, &welcome, &mut rr_sent).await {
        return;
    }
    // Every song that shows now follows the welcome, before anything the actor queued for this
    // guest, so a love held for its return names a song it has.
    let mut sent = Sent::new();
    let keys = songs_to_send(&sent, &playing_rx.borrow_and_update());
    let songs = |k, s: &mut _| song_turn(k, s, &playing_rx, &mut sent);
    if !write_turns(send, peer, keys, &mut state_rx, &mut rr_sent, songs).await {
        return;
    }
    // Then how far each share has played, aged to now. `write_msg` drops it for a guest on
    // `audiomosh/20`.
    let mut told = Told::new();
    let keys = progress_to_send(&told, &progress_rx.borrow_and_update());
    let turns = |k, s: &mut _| progress_turn(k, s, &progress_rx, &mut told);
    if !write_turns(send, peer, keys, &mut state_rx, &mut rr_sent, turns).await {
        return;
    }
    // Then every member's looks, which `write_msg` drops for a guest on `audiomosh/22` or older.
    // A table with nothing in it has nothing to say to a guest that starts with none.
    let table = looks_rx.borrow_and_update().clone();
    if !table.is_empty() && write_msg(send, &looks_msg(table), version).await.is_err() {
        return;
    }
    // Then who works in which menu, when anyone does. `write_msg` drops it below `/25`.
    let at_work = at_work_rx.borrow_and_update().clone();
    if !at_work.is_empty()
        && write_msg(send, &at_work_msg(&at_work), version)
            .await
            .is_err()
    {
        return;
    }
    let delays = delays_rx.borrow_and_update().clone();
    if !delays.is_empty()
        && write_msg(send, &HostMsg::Delays(delays), version)
            .await
            .is_err()
    {
        return;
    }
    let code = profile_join_rx
        .as_mut()
        .and_then(|rx| rx.borrow_and_update().clone());
    if code.is_some()
        && seated()
        && write_msg(send, &HostMsg::ProfileJoin(code), version)
            .await
            .is_err()
    {
        return;
    }
    let code = member_invite_rx
        .as_mut()
        .and_then(|rx| rx.borrow_and_update().clone());
    if code.is_some()
        && seated()
        && write_msg(send, &HostMsg::MemberInvite(code), version)
            .await
            .is_err()
    {
        return;
    }
    loop {
        let next = tokio::select! {
            changed = state_rx.changed() => {
                if changed.is_err() { break }
                Next::Msg(HostMsg::State(state_rx.borrow_and_update().clone()))
            }
            m = ctrl_rx.recv() => match m {
                Some(m) => Next::AfterShots(m),
                // The sink was removed. Whoever removed it closes the connection with the right
                // code: `Actor::remove` after its grace period, or the replacing join at once.
                None => return,
            },
            changed = playing_rx.changed() => {
                if changed.is_err() { break }
                Next::Songs(songs_to_send(&sent, &playing_rx.borrow_and_update()))
            }
            changed = progress_rx.changed() => {
                if changed.is_err() { break }
                Next::Progress(progress_to_send(&told, &progress_rx.borrow_and_update()))
            }
            changed = looks_rx.changed() => {
                if changed.is_err() { break }
                Next::Msg(looks_msg(looks_rx.borrow_and_update().clone()))
            }
            // A guest that reads slowly misses bubbles rather than queueing them: they are of
            // the moment. The sender outlives every writer, since the room handle holds it.
            said = bubbles_rx.recv() => match said {
                Ok(bubble) => Next::Msg(said_msg(bubble)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            // Likewise for shots: a late laser would point at something that changed again.
            shot = shots_rx.recv() => match shot {
                Ok(shot) => Next::AfterState(shot_msg(shot)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            changed = at_work_rx.changed() => {
                if changed.is_err() { break }
                Next::AfterState(at_work_msg(&at_work_rx.borrow_and_update()))
            }
            changed = delays_rx.changed() => {
                if changed.is_err() { break }
                Next::AfterState(HostMsg::Delays(delays_rx.borrow_and_update().clone()))
            }
            // Each code is read before `seated` is asked, and a kick takes the seat before the
            // host makes the code that replaces the one the kicked member holds.
            code = code_changed(&mut profile_join_rx) => {
                if !seated() { continue }
                Next::Msg(HostMsg::ProfileJoin(code))
            }
            code = code_changed(&mut member_invite_rx) => {
                if !seated() { continue }
                Next::Msg(HostMsg::MemberInvite(code))
            }
            _ = conn.closed() => return,
        };
        let msg = match next {
            Next::Msg(msg) => msg,
            Next::AfterShots(msg) => {
                if version >= Version::V25
                    && !write_released_shots(send, peer, &mut shots_rx, &mut state_rx, &mut rr_sent)
                        .await
                {
                    return;
                }
                msg
            }
            Next::Songs(keys) => {
                let songs = |k, s: &mut _| song_turn(k, s, &playing_rx, &mut sent);
                if !write_turns(send, peer, keys, &mut state_rx, &mut rr_sent, songs).await {
                    return;
                }
                continue;
            }
            Next::Progress(keys) => {
                let turns = |k, s: &mut _| progress_turn(k, s, &progress_rx, &mut told);
                if !write_turns(send, peer, keys, &mut state_rx, &mut rr_sent, turns).await {
                    return;
                }
                continue;
            }
            Next::AfterState(_) if version < Version::V25 => continue,
            Next::AfterState(msg) => {
                if !write_state_first(send, peer, &mut state_rx, &mut rr_sent).await {
                    return;
                }
                msg
            }
        };
        let last = match msg {
            HostMsg::Kicked => Some((CLOSE_KICKED, &b"kicked"[..])),
            HostMsg::Ended => Some((CLOSE_ROOM_ENDED, &b"room ended"[..])),
            _ => None,
        };
        if !write_with_round_robin(send, peer, &msg, &mut rr_sent).await {
            return;
        }
        if let Some((code, reason)) = last {
            finish_flush(send).await;
            conn.close(code.into(), reason);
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
    use mosh_core::pass::{KeyId, PASS_LIFETIME_MS, Pass};
    use mosh_core::room::join;
    use mosh_core::wire::ALPN;

    /// A router whose state lists the host: a Welcome only parses when its state names a host
    /// that is in the room.
    fn router(host: PeerId) -> Arc<Router> {
        let mut state = RoomState::default();
        join(&mut state, host, "host".into(), PeerAddr::default()).unwrap();
        Arc::new(Router::new(
            watch::channel(state).0,
            watch::channel(Shown::new()).0,
            watch::channel(Progresses::new()).0,
            broadcast::channel(4).0,
            watch::channel(LooksTable::new()).0,
            broadcast::channel(4).0,
            watch::channel(AtWork::new()).0,
            watch::channel(Delays::new()).0,
        ))
    }

    #[test]
    fn songs_past_the_rate_wait_newest_first_per_source_and_all_land() {
        let song = |t: &str| {
            Word::Song(Some(Playing {
                title: t.into(),
                artist: String::new(),
                art: None,
                paused: false,
            }))
        };
        let t0 = Instant::now();
        let mut songs = Songs::new(t0);
        for n in 0..SONG_BURST as u8 {
            assert!(songs.offer(SourceId(n % 8), song("burst"), t0).is_some());
        }
        // The bucket is empty: these wait, and a newer song for a source replaces its older one.
        assert!(songs.offer(SourceId(1), song("old"), t0).is_none());
        assert!(songs.offer(SourceId(2), song("two"), t0).is_none());
        assert!(songs.offer(SourceId(1), song("new"), t0).is_none());
        assert!(songs.offer(SourceId(3), Word::Song(None), t0).is_none());
        assert_eq!(songs.waiting.len(), 3);
        assert_eq!(songs.release(t0), None, "no token yet");
        let tick = Duration::from_secs_f64(1.0 / SONG_RATE);
        let out: Vec<_> = (1..=3)
            .filter_map(|n| songs.release(t0 + tick * n))
            .collect();
        assert_eq!(
            out,
            [
                (SourceId(1), song("new")),
                (SourceId(2), song("two")),
                (SourceId(3), Word::Song(None))
            ]
        );
        assert!(!songs.waiting());
        // A song that comes while nothing waits and a token is free passes at once.
        assert!(songs.offer(SourceId(4), song("x"), t0 + tick * 4).is_some());
    }

    #[test]
    fn a_share_that_stops_takes_its_waiting_song_along() {
        let t0 = Instant::now();
        let mut songs = Songs::new(t0);
        for n in 0..SONG_BURST as u8 {
            songs.offer(SourceId(n % 8), Word::Song(None), t0);
        }
        let song = Word::Song(Some(Playing {
            title: "spotify".into(),
            artist: String::new(),
            art: None,
            paused: false,
        }));
        assert!(songs.offer(SourceId(1), song, t0).is_none());
        assert!(songs.offer(SourceId(2), Word::Song(None), t0).is_none());
        songs.forget(SourceId(1));
        let tick = Duration::from_secs_f64(1.0 / SONG_RATE);
        assert_eq!(
            songs.release(t0 + tick),
            Some((SourceId(2), Word::Song(None)))
        );
        assert_eq!(songs.release(t0 + tick * 2), None);
    }

    #[test]
    fn progress_waits_beside_its_song_under_the_same_rate_and_lands_aged() {
        let t0 = Instant::now();
        let mut songs = Songs::new(t0);
        for n in 0..SONG_BURST as u8 {
            assert!(songs.offer(SourceId(n % 8), Word::Song(None), t0).is_some());
        }
        let p = |at_ms| Progress {
            at_ms,
            length_ms: 200_000,
            paused: false,
        };
        // A song and a progress for one source wait side by side; a newer progress replaces the
        // older one and keeps its own read time.
        assert!(
            songs
                .offer(SourceId(1), Word::Progress(Some(p(0)), t0), t0)
                .is_none()
        );
        assert!(songs.offer(SourceId(1), Word::Song(None), t0).is_none());
        assert!(
            songs
                .offer(SourceId(1), Word::Progress(Some(p(5_000)), t0), t0)
                .is_none()
        );
        assert_eq!(songs.waiting.len(), 2);
        let tick = Duration::from_secs_f64(1.0 / SONG_RATE);
        let (source, word) = songs.release(t0 + tick).unwrap();
        assert_eq!(source, SourceId(1));
        assert!(matches!(word, Word::Progress(Some(q), at) if q == p(5_000) && at == t0));
        // Passed on, it is aged by its wait at the reader.
        let HostCmd::Progress { progress, .. } = word.into_cmd(MemberIdx(1), 1, source) else {
            panic!("not a progress");
        };
        let waited = t0.elapsed().as_millis() as u32;
        assert!(progress.unwrap().at_ms >= 5_000 + waited);
        assert_eq!(
            songs.release(t0 + tick * 2),
            Some((SourceId(1), Word::Song(None)))
        );
        // An unpublish takes both along.
        assert!(songs.offer(SourceId(3), Word::Song(None), t0).is_none());
        assert!(
            songs
                .offer(SourceId(3), Word::Progress(None, t0), t0)
                .is_none()
        );
        assert_eq!(songs.waiting.len(), 2);
        songs.forget(SourceId(3));
        assert!(!songs.waiting());
    }

    #[test]
    fn waiting_songs_are_capped() {
        let t0 = Instant::now();
        let mut songs = Songs::new(t0);
        for n in 0..SONG_BURST as u8 {
            songs.offer(SourceId(n), Word::Song(None), t0);
        }
        for n in 0..=255u8 {
            assert!(songs.offer(SourceId(n), Word::Song(None), t0).is_none());
        }
        assert_eq!(songs.waiting.len(), MAX_WAITING_SONGS);
        // The oldest went: the newest sources wait.
        assert_eq!(songs.waiting.back().unwrap().0, SourceId(255));
    }

    #[test]
    fn a_writer_sends_only_the_songs_that_changed() {
        let song = |t: &str| {
            Arc::new(Playing {
                title: t.into(),
                artist: String::new(),
                art: None,
                paused: false,
            })
        };
        let k = |s: u8| StreamKey {
            member: MemberIdx(1),
            source: SourceId(s),
        };
        // What a writer sends for `now`, reading each song from `now` as it goes.
        let send = |sent: &mut Sent, now: &Shown| -> Vec<HostMsg> {
            songs_to_send(sent, now)
                .into_iter()
                .filter_map(|key| song_update(sent, key, now.get(&key).cloned()))
                .collect()
        };
        let mut sent = Sent::new();
        let one = song("one");
        let mut now = Shown::from([(k(0), one.clone())]);
        assert_eq!(
            send(&mut sent, &now),
            [HostMsg::Playing(k(0), Some((*one).clone()))]
        );
        assert_eq!(send(&mut sent, &now), [], "nothing changed");
        // An equal song in a new allocation is a change the board made, so it goes out again.
        now.insert(k(0), song("one"));
        now.insert(k(1), song("two"));
        assert_eq!(send(&mut sent, &now).len(), 2);
        now.remove(&k(0));
        assert_eq!(send(&mut sent, &now), [HostMsg::Playing(k(0), None)]);
        assert_eq!(sent.len(), 1);
    }

    #[test]
    fn a_writer_holds_no_song_the_board_replaced() {
        let k = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        let old = Arc::new(Playing {
            title: "old".into(),
            artist: String::new(),
            art: None,
            paused: false,
        });
        let mut sent = Sent::new();
        assert!(song_update(&mut sent, k, Some(old.clone())).is_some());
        let weak = Arc::downgrade(&old);
        drop(old);
        assert!(
            weak.upgrade().is_none(),
            "the record of what was sent keeps no song alive"
        );
        // The list is read before a slow write, the song after it: a song that changed in between
        // goes out as it is now, and one that left goes out as `None`.
        let newer = Arc::new(Playing {
            title: "newer".into(),
            artist: String::new(),
            art: None,
            paused: false,
        });
        let keys = songs_to_send(&sent, &Shown::new());
        assert_eq!(keys, [k]);
        assert_eq!(
            song_update(&mut sent, k, Some(newer.clone())),
            Some(HostMsg::Playing(k, Some((*newer).clone())))
        );
        assert_eq!(song_update(&mut sent, k, Some(newer)), None);
        assert_eq!(
            song_update(&mut sent, k, None),
            Some(HostMsg::Playing(k, None))
        );
        assert_eq!(song_update(&mut sent, k, None), None);
    }

    #[test]
    fn a_share_that_comes_back_under_its_key_reaches_the_guest_after_its_state() {
        let k = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        let song = |t: &str| {
            Arc::new(Playing {
                title: t.into(),
                artist: String::new(),
                art: None,
                paused: false,
            })
        };
        let (state_tx, mut state_rx) = watch::channel(RoomState::default());
        let (playing_tx, playing_rx) = watch::channel(Shown::new());
        let mut sent = Sent::new();
        assert!(song_update(&mut sent, k, Some(song("a"))).is_some());
        // The share stopped: its key is on the list to send, and the writer then blocks.
        let keys = songs_to_send(&sent, &playing_rx.borrow());
        assert_eq!(keys, [k]);
        // Meanwhile a new share takes the same key: the actor publishes its state, then its song.
        let listed = RoomState {
            term: 7,
            ..RoomState::default()
        };
        state_tx.send(listed.clone()).unwrap();
        let b = song("b");
        playing_tx.send(Shown::from([(k, b.clone())])).unwrap();
        let (state, msg) = song_turn(k, &mut state_rx, &playing_rx, &mut sent);
        assert_eq!(state, Some(HostMsg::State(listed)), "the state goes first");
        assert_eq!(msg, Some(HostMsg::Playing(k, Some((*b).clone()))));
        // Nothing new: no state, and the song was sent.
        assert_eq!(
            song_turn(k, &mut state_rx, &playing_rx, &mut sent),
            (None, None)
        );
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
            keys: &[],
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
            avatar: Avatar::default(),
            listen_only: false,
            pass: None,
        };
        write_msg(&mut send, &hello, Version::NEWEST).await.unwrap();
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
            keys: &[],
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
            avatar: Avatar::default(),
            listen_only: false,
            pass: None,
        };
        write_msg(&mut send, &hello, Version::NEWEST).await.unwrap();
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
            keys: &[],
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
            avatar: Avatar::default(),
            listen_only: false,
            pass: None,
        };
        write_msg(&mut send, &hello, Version::NEWEST).await.unwrap();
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
                    session: 9,
                    ..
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
                watch::channel(Progresses::new()).0,
                broadcast::channel(4).0,
                watch::channel(LooksTable::new()).0,
                broadcast::channel(4).0,
                watch::channel(AtWork::new()).0,
                watch::channel(Delays::new()).0,
            )),
            host,
            me,
            state,
            cmd_tx,
            cmd_rx,
            local_rx,
            events,
            presses: mpsc::channel(1).0,
            desk: Desk::default(),
            shared: Arc::new(Shared::new(me, Avatar::default(), None)),
            next_session: 1,
            intent_buckets: Default::default(),
            avatar_paces: Default::default(),
            mode_pace: Default::default(),
            looks: Default::default(),
            floor: Floor::new(),
            gate: Gate::default(),
            clock: Arc::new(|| 0),
            keys: &[],
            waiting: Default::default(),
            door,
            gate_view,
            kicks: 0,
            gate_dirty: true,
            door_members: Vec::new(),
            first: Vec::new(),
            name: "host".into(),
            listen_only: false,
            lost: VecDeque::new(),
            heard: HashMap::new(),
            board: Board::default(),
            progress: Default::default(),
            songwatch: Default::default(),
            song_watched_ms: 0,
            loves: Loves::default(),
            loved_mine: Loves::default(),
            fans: Fans::default(),
            start_wait: None,
            volley: Volley::default(),
            at_work: busy::Board::default(),
            delays: latency::Board::default(),
            seen_tracks: HashMap::new(),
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
            avatar: Avatar::default(),
            listen_only: false,
            verified: None,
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

    /// The host denied a friend on one computer, then invites them and admits their knock from
    /// another. The pass from that knock clears the friend, on every computer of theirs.
    #[tokio::test]
    async fn admitting_an_invited_friends_knock_forgives_their_earlier_denial() {
        let service = SecretKey::generate();
        let keys = [ServiceKey {
            id: KeyId(1),
            public: *service.public().as_bytes(),
        }];
        let signed_in = |device: PeerId| {
            let sign = |m: &[u8]| service.sign(m).to_bytes();
            let pass = Pass::sign_with(KeyId(1), 42, device, 0, PASS_LIFETIME_MS, sign).unwrap();
            pass.verify(&keys, &device, 0).unwrap()
        };
        let mut actor = actor().await;
        let ask = InviteToken([2; 16]);
        let policy = InvitePolicy {
            approval: true,
            ..InvitePolicy::OPEN
        };
        let id = actor.gate.create(ask, policy, None, 0).unwrap();
        actor.gate.set_friends(FriendsDoor::WalkIn(vec![42]));
        let walks_in = |actor: &mut Actor, device: PeerId| {
            let pass = signed_in(device);
            let none = InviteToken([0; 16]);
            actor.gate.enter(&none, device, Some(&pass), &[], 0)
        };

        let device = || PeerId(*SecretKey::generate().public().as_bytes());
        let first = device();
        assert_eq!(walks_in(&mut actor, first), Ok(Door::Friend));
        let (denied, _) = actor.gate.knock(first, "bix".into(), id, 0).unwrap();
        actor.gate.deny(denied, 0).unwrap();
        assert_eq!(walks_in(&mut actor, first), Err(Refusal::Unknown));

        let guest = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let (mut a, _answer) = arrival(&actor, &guest, ask).await;
        let pass = signed_in(a.peer);
        a.verified = Some(pass);
        actor.arrive(a);
        let knock = actor.gate.knocks()[0].id;
        actor.gate.invite_friend(pass.discord(), &[], 0);
        actor.admit(knock, 0);
        assert_eq!(actor.state.members.len(), 2);
        assert_eq!(walks_in(&mut actor, device()), Ok(Door::Friend));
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

    /// A device on the lost list is probed, and a claim from it can make this host step down. So
    /// the list holds each device once, and forgets one that is back: kicked or gone again
    /// later, it is no longer a member.
    #[tokio::test]
    async fn the_lost_list_holds_a_device_once_and_forgets_it_when_it_is_back() {
        let mut actor = actor().await;
        let guest = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let peer = PeerId(*guest.id().as_bytes());
        for at in [1_000, 2_000] {
            let who = join(&mut actor.state, peer, "ann".into(), PeerAddr::default()).unwrap();
            actor.state.members.get_mut(&who).unwrap().away_until = Some(at);
            actor.tick(at);
        }
        assert_eq!(actor.lost.len(), 1, "one entry per device");
        actor.gate.vouch([peer]);
        let (a, answer) = arrival(&actor, &guest, InviteToken([0; 16])).await;
        actor.arrive(a);
        assert!(matches!(answer.await, Ok(Answer::Joined(..))));
        assert!(actor.lost.is_empty(), "a device that is back is not probed");
    }

    /// A device that reconnects keeps its index, and its old connection's reader may still queue
    /// a report: the host takes a guest's own delay only from the session that holds the index.
    #[tokio::test]
    async fn an_own_delay_from_a_guests_previous_session_is_dropped() {
        let mut actor = actor().await;
        let open = InviteToken([1; 16]);
        actor
            .gate
            .create(open, InvitePolicy::OPEN, None, 0)
            .unwrap();
        let guest = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let mut sessions = Vec::new();
        for _ in 0..2 {
            let (a, answer) = arrival(&actor, &guest, open).await;
            actor.arrive(a);
            let Ok(Answer::Joined(who, session)) = answer.await else {
                panic!("the device did not join");
            };
            sessions.push((who, session));
        }
        let [(who, before), (again, now)] = sessions[..] else {
            unreachable!()
        };
        assert_eq!(again, who, "the device keeps its index");
        actor.delays.rtt(who, 40);
        let own = |session, ms| HostCmd::OwnDelay { who, session, ms };
        actor.handle(own(now, 120), 0);
        actor.handle(own(before, 900), 0);
        let held = latency::Delay {
            rtt_ms: 40,
            own_ms: Some(120),
        };
        assert_eq!(actor.delays.table(), [(who, held)]);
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
        assert_eq!(
            actor.gate.enter(&zero, peer, None, &members, 0),
            Ok(Door::Rejoin)
        );
        actor.handle(HostCmd::Kick(who), 0);
        assert!(!actor.state.members.contains_key(&who));
        let members = actor.member_keys();
        assert!(actor.gate.enter(&zero, peer, None, &members, 0).is_err());
    }

    /// The next host vouches for every key in `former`, so a host that locks a former host out
    /// takes its key out of the state too: all of them when it turns off every invite, and the
    /// device's own when it kicks it.
    #[tokio::test]
    async fn locking_out_former_hosts_takes_them_out_of_the_state() {
        let mut actor = actor().await;
        let (old, kicked) = (PeerId([7; 32]), PeerId([8; 32]));
        let who = join(&mut actor.state, kicked, "kim".into(), PeerAddr::default()).unwrap();
        actor.state.former = vec![old, kicked];
        actor.handle(HostCmd::Kick(who), 0);
        assert_eq!(
            actor.state.former,
            vec![old],
            "a kick takes the device's key"
        );
        actor.handle(HostCmd::RevokeAll, 0);
        assert!(
            actor.state.former.is_empty(),
            "turning off all invites takes them all"
        );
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

//! The `Room` handle and the driver task behind it.
//!
//! One driver task per room owns the endpoint and runs the room as host, as guest, or searching
//! for the room. Its role can change while the room lives: a guest whose host hands off becomes
//! the host or moves to the new one, a guest that loses its host searches for the room, and a host
//! that lost every guest steps down when it finds a host that outranks it. See
//! `docs/design/host-migration.md`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use iroh::endpoint::Connection;
use iroh::{Endpoint, TransportAddr};
use mosh_core::avatar::Avatar;
use mosh_core::busy::{self, Menu};
use mosh_core::chatter::{Feeling, Floor, Said, Say};
use mosh_core::friend::{Invite, MemberCode, Seen};
use mosh_core::friend_invite::{Pending, Sent};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, RoomId, SourceId, StreamKey};
use mosh_core::invite::{FriendInvite, FriendsDoor, Gate, InviteId, InvitePolicy, KnockId};
use mosh_core::latency::{self, Delay};
use mosh_core::looks::Looks;
use mosh_core::love::{self, Loves, Play};
use mosh_core::pass::{DiscordId, Pass, SERVICE_KEYS, ServiceKey, VerifiedPass};
use mosh_core::playing::{self, Playing, Shown};
use mosh_core::progress::{self, Progress};
use mosh_core::remote::{Desk, MediaAction, MediaResult, Remote};
use mosh_core::room::{
    Checked, Intent, Profile, Reject, RoomState, SourceInfo, join_as, move_host, promote,
    succession,
};
use mosh_core::shot::{Shot, Volley};
use mosh_core::turns::TurnRule;
use mosh_core::wire::{
    AudioHeader, GuestMsg, MAX_MEMBERS, MAX_SUBSCRIPTIONS, ON_KEY, ProfileJoinCode, Version,
    encode_datagram,
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::friend::{Asking, code_of, mono_ms};
use crate::guest::{Connected, GuestEnd, HostClosed, OtherVersion, host_key};
use crate::host::{
    AWAY_GRACE, Actor, Clock, Exit, GateView, Greeted, HostCmd, LOCAL_SESSION, wall_clock,
};
use crate::looks::{self, Carried};
use crate::router::{DropStats, Out, Router, Sink};
use crate::search::{Found, Searcher};
use crate::{FriendLink, LooksTable, RoomTicket, addr, guest};

const AUDIO_QUEUE: usize = 256;
const EVENT_QUEUE: usize = 16;
/// Bubbles a slow receiver may fall behind by before it skips the oldest. The host's floor lets
/// through a few a second at most, so this is seconds of slack.
pub(crate) const BUBBLE_QUEUE: usize = 32;
/// Shots a receiver may fall behind by before it skips the oldest. A room releases at most 6 at
/// once, then 4 a second.
pub(crate) const SHOT_QUEUE: usize = 16;
const CMD_QUEUE: usize = 256;
/// Presses on this member's shares that wait for the sharer's task. One more is dropped, and its
/// member hears `NoAnswer` when the host gives up on it.
const PRESS_QUEUE: usize = 8;
const HOME_RELAY_WAIT: Duration = Duration::from_secs(5);
/// How long a rejoin waits for one member to connect, and for its whole answer.
const REJOIN_CONNECT: Duration = Duration::from_secs(5);
const REJOIN_ANSWER: Duration = Duration::from_secs(10);
/// How a member that could not find the room is told.
const LOST: &str = "Lost the connection to the room.";

/// Who gets back in on their keys alone when this member takes over `state`, before any invite
/// exists: every member, and every former host, the one it took over from among them. Invites
/// die with the host that made them.
fn comeback(state: &RoomState) -> impl Iterator<Item = PeerId> + '_ {
    let members = state.members.values().map(|m| m.peer);
    members.chain(state.former.iter().copied())
}

/// Closes an endpoint in the background when a join fails or is dropped. An endpoint that is
/// only dropped never sends its close, so the host would hold the guest's knock until the
/// connection timed out. The join closes its connection as a leave first (`guest::dial`), so a
/// member the host had just admitted is removed at once.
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

/// A member of a room, as a device that left the room remembers it to come back: its key and
/// where to dial it. Nothing in it lets anyone in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub peer: PeerId,
    pub addr: PeerAddr,
}

impl Contact {
    /// Whom to try, in order, to get back into `state`: its host, then the line of succession.
    pub fn of_room(state: &RoomState) -> Vec<Contact> {
        let contact = |idx| {
            state.members.get(&idx).map(|m| Contact {
                peer: m.peer,
                addr: m.addr.clone(),
            })
        };
        std::iter::once(state.host)
            .chain(succession(state))
            .filter_map(contact)
            .collect()
    }
}

/// Why a [`Room::rejoin`] found no way back in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RejoinError {
    /// A host that let the device through its door turned the join away, such as for a full room.
    #[error("The host turned the rejoin away: {0}.")]
    Refused(Reject),
    /// The member most likely to host closed on this device's key: it no longer lets the device
    /// in without an invite.
    #[error("The host no longer lets this device in. Ask for a new link.")]
    NotAdmitted,
    /// Every member answered, and none of them hosts the room for this device.
    #[error("The room has ended.")]
    Ended,
    /// Every member answered, but only by closing on this device's key with code 1, as a
    /// searcher or the host of another room does for a key it does not know. The room may still
    /// run with no one in it who lets this device in.
    #[error("No one in the room let this device back in.")]
    NotLetIn,
    /// A member answered on another version of AudioMosh.
    #[error("The room runs another version of AudioMosh.")]
    OtherVersion,
    /// A member did not answer, so it may still host the room.
    #[error("Could not reach anyone in the room.")]
    Unreachable,
}

impl RejoinError {
    /// Whether trying again later could work, so the room is worth remembering: a full room, a
    /// name that another member took, which a new name fixes, another version, a member that
    /// did not answer, or answers that cannot tell whether the room ended.
    pub fn may_pass(&self) -> bool {
        match self {
            RejoinError::Refused(r) => {
                matches!(r, Reject::RoomFull | Reject::NameTaken | Reject::BadName)
            }
            RejoinError::OtherVersion | RejoinError::Unreachable | RejoinError::NotLetIn => true,
            RejoinError::NotAdmitted | RejoinError::Ended => false,
        }
    }
}

/// What the rejoin heard so far.
#[derive(Default)]
struct Heard {
    refused: Option<Reject>,
    /// The first member dialed, the last host this device knew or the one it handed off to,
    /// closed on this device's key.
    not_admitted: bool,
    version: bool,
    /// A member answered without hosting the room for this device.
    answered: bool,
    /// One of those answers says the room is not here for this device: not only a close on its
    /// key with code 1, which a searcher or the host of another room gives any key it does not
    /// know.
    firm: bool,
    /// A member did not answer at all, so it may still host the room.
    silent: bool,
}

impl Heard {
    /// Notes how the dial of a member failed. `first`: it was the first member dialed.
    fn note(&mut self, first: bool, e: &anyhow::Error) {
        if let Some(closed) = e.downcast_ref::<HostClosed>() {
            // A searcher and the host of another room close a key they do not know with code 1
            // too, so only the likeliest host's close says the device is out.
            if first && closed.code == mosh_core::wire::CLOSE_UNKNOWN_INVITE {
                self.not_admitted = true;
            } else {
                self.answered = true;
                self.firm |= closed.code != mosh_core::wire::CLOSE_UNKNOWN_INVITE;
            }
        } else if e.downcast_ref::<OtherVersion>().is_some() {
            self.version = true;
        } else if let Some(r) = e.downcast_ref::<Reject>() {
            if *r == Reject::NotHosting {
                self.firm_answer();
            } else {
                self.refused = Some(r.clone());
            }
        } else if guest::answer_of(e) == mosh_core::migrate::Answer::Refused {
            // A guest refuses connections: a host may be alive, but not one this device knows.
            self.firm_answer();
        } else {
            self.silent = true;
        }
    }

    fn firm_answer(&mut self) {
        self.answered = true;
        self.firm = true;
    }

    /// The most telling answer. The room has ended only if every member answered, and not only
    /// by closing on this device's key.
    fn error(self) -> RejoinError {
        if let Some(r) = self.refused {
            RejoinError::Refused(r)
        } else if self.not_admitted {
            RejoinError::NotAdmitted
        } else if self.version {
            RejoinError::OtherVersion
        } else if self.answered && !self.silent && self.firm {
            RejoinError::Ended
        } else if self.answered && !self.silent {
            RejoinError::NotLetIn
        } else {
            RejoinError::Unreachable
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

/// Why [`Room::transfer`] left this member hosting.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransferError {
    /// `to` is not a connected member who is not away (`Reject::BadHeir`). Nothing changed.
    #[error("the host refused the transfer: {0:?}")]
    Refused(Reject),
    /// `to` left, or did not read the state that named it host in time. This member took the
    /// room back at a higher term, and `to` is away or gone.
    #[error("the member did not take the room")]
    NotTaken,
}

/// How the room changed hands, as [`RoomEvent::HostChanged`] tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handover {
    /// The old host left the room and handed it to the next member in line.
    Left,
    /// The old host vanished, and the room found a new host without it.
    Lost,
    /// The old host gave the room to a member it picked, and is still in the room as a guest.
    Stayed,
}

/// How a hand-off to `to` happened, from the state a guest got: a transfer names `to` and still
/// lists the old host, a graceful leave does not.
fn handover(state: &RoomState, to: MemberIdx, old_host: Option<PeerId>) -> Handover {
    let stayed = state.host == to
        && old_host.is_some_and(|key| state.members.values().any(|m| m.peer == key));
    if stayed {
        Handover::Stayed
    } else {
        Handover::Left
    }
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
    /// Host only: a friend walked in on their pass, with no invite and no knock, from `device`.
    /// The app names the friend from its own list and says so when the device is new.
    FriendJoined {
        discord: DiscordId,
        device: PeerId,
    },
    /// Host only: a guest whose checked pass names `discord` came in through a link or back into
    /// the room, from `device`, the key its connection proved. The account need not be a friend of
    /// the host: the app keeps the device only for an account on its friends list. A friend who
    /// walks in says [`RoomEvent::FriendJoined`] instead.
    FriendHere {
        discord: DiscordId,
        device: PeerId,
    },
    Kicked,
    /// The host ended the room for everyone, so there is no room to come back to.
    Ended,
    Disconnected(String),
    /// The room has a new host, which the state names and which may be us. `from` hosted before,
    /// or `None` when we did and gave the room away or stepped down. `how` says how the old host
    /// went.
    HostChanged {
        from: Option<String>,
        how: Handover,
    },
    /// The connection to the host dropped, and this member is looking for the room.
    Reconnecting,
    /// Back with the same host after `Reconnecting`.
    Reconnected,
    /// Another member favorited this member's play on stage: `name` loved `title`. Both come from
    /// this member's own view of the room. See [`mosh_core::love`].
    Loved {
        name: String,
        title: String,
    },
    /// How our press of `action` on the stage stream `key` went (see `Room::press`).
    Pressed {
        key: StreamKey,
        action: MediaAction,
        result: MediaResult,
    },
}

/// A member pressed a media key on one of this member's shares, and the host passed it on. Run
/// it on that share's player, then answer with [`Presses::answer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    /// Echo it in the answer.
    pub id: u32,
    /// Who pressed, as the host saw it.
    pub from: MemberIdx,
    pub source: SourceId,
    pub action: MediaAction,
    /// When this member got it, so one that waited too long is dropped rather than run late.
    pub received: std::time::Instant,
}

/// The presses on this member's shares, from [`Room::take_presses`].
pub struct Presses {
    rx: mpsc::Receiver<Press>,
    room: std::sync::Weak<Room>,
}

impl Presses {
    /// The next press. `None` once the room is gone.
    pub async fn recv(&mut self) -> Option<Press> {
        self.rx.recv().await
    }

    /// The room, while it lives. Let go of it before waiting on anything.
    pub fn room(&self) -> Option<Arc<Room>> {
        self.room.upgrade()
    }

    /// Answers press `id` through the current host. A host that changed since drops it, and the
    /// member who pressed hears nothing: its stage bar stops waiting on its own.
    pub fn answer(&self, id: u32, result: MediaResult) {
        if let Some(room) = self.room.upgrade() {
            room.answer(id, result);
        }
    }
}

/// How far a share has played, as of `at` on this machine's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timed {
    pub progress: Progress,
    pub at: Instant,
}

impl Timed {
    /// Where the play stands now.
    pub fn now(&self) -> Progress {
        self.progress.after(self.at.elapsed().as_millis() as u64)
    }
}

/// How far each share has played, for the room.
pub type Progresses = BTreeMap<StreamKey, Timed>;

/// A bubble the room shows: the host's `Said`, and the feeling it shows in. The feeling comes
/// from the sender for typed words, from the line for a quip or an answer, and is plain for a
/// reaction (see `mosh_core::chatter::feeling_of`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bubble {
    pub said: Said,
    pub feeling: Feeling,
}

/// Every member at work in a menu, in member order. See [`mosh_core::busy`].
pub type AtWork = Vec<(MemberIdx, Menu)>;

/// Each guest's delay to the host, in member order. See [`mosh_core::latency`].
pub type Delays = Vec<(MemberIdx, Delay)>;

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

/// This member's own way to the host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HostLink {
    /// This member hosts, so there is no way to measure.
    Hosting,
    Guest {
        /// The round trip QUIC measured on the selected path, whole ms, so 0 is under 1.
        rtt_ms: u16,
        path: HostPath,
    },
    /// Between hosts, or no path is selected yet.
    #[default]
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPath {
    Direct,
    /// Through the relay with this host name.
    Relay(String),
}

impl HostLink {
    fn of(conn: &Connection) -> HostLink {
        let paths = conn.paths();
        let Some(selected) = paths.iter().find(|p| p.is_selected()) else {
            return HostLink::Down;
        };
        let path = match selected.remote_addr() {
            TransportAddr::Ip(_) => HostPath::Direct,
            // The host name alone: a relay's URL can hold more.
            TransportAddr::Relay(url) => {
                // A DNS name holds at most 253 characters. One with none is still a relay.
                HostPath::Relay(url.host_str().unwrap_or("").chars().take(253).collect())
            }
            _ => return HostLink::Down,
        };
        let rtt = selected.rtt().as_millis();
        HostLink::Guest {
            rtt_ms: rtt.min(u128::from(u16::MAX)) as u16,
            path,
        }
    }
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
    /// How far each of those sources has played, restated aged after the songs.
    progress: BTreeMap<SourceId, Timed>,
    /// This member's alien as it last chose it. Every `Hello` carries it, and a new host whose
    /// state shows another hears it again.
    avatar: Avatar,
    /// This member's last word on the play on stage it loves, said again to every host it reaches.
    /// See [`Room::love_current`].
    loves_current: Option<Play>,
    /// This member's looks as it last set them, said again after every Welcome. `None` until it
    /// sets some: the room then shows the defaults.
    looks: Option<Looks>,
    /// The menu this member works in, said again to every host it reaches. See
    /// [`Room::set_busy`].
    busy: Option<Menu>,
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
                self.progress.remove(id);
            }
            Intent::SetAvatar(avatar) => self.avatar = *avatar,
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

    /// How far each published source has played now, for a new host. It shows none until told.
    fn progresses(&self) -> impl Iterator<Item = (SourceId, Progress)> + '_ {
        self.progress
            .iter()
            .filter(|(id, _)| self.sources.contains_key(id))
            .map(|(id, t)| (*id, t.now()))
    }

    /// The intents that make `state` list `me`'s sources as the member published them, and show
    /// its avatar.
    fn restate(&self, me: MemberIdx, state: &RoomState) -> Vec<Intent> {
        let shown = state.members.get(&me).map(|m| m.avatar);
        let avatar = (shown.is_some_and(|a| a != self.avatar)).then_some(self.avatar);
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
        out.extend(avatar.map(Intent::SetAvatar));
        out
    }
}

/// What the handle and the driver share.
pub(crate) struct Shared {
    me: AtomicU8,
    /// This member's pass, which each `Hello` it sends carries.
    pass: Mutex<Option<Pass>>,
    end_on_leave: AtomicBool,
    link: RwLock<Link>,
    /// Lock order: `replay`, then `link`. The handle records and sends under `replay`, and the
    /// driver puts a link up and replays under it, so nothing slips between the two.
    replay: Mutex<Replay>,
    /// Whom this member invited while its host's guest, for [`Room::sent_invites`].
    sent: Mutex<Sent>,
}

impl Shared {
    pub(crate) fn new(me: MemberIdx, avatar: Avatar, pass: Option<Pass>) -> Self {
        Self {
            me: AtomicU8::new(me.0),
            pass: Mutex::new(pass),
            end_on_leave: AtomicBool::new(false),
            link: RwLock::new(Link::Down),
            replay: Mutex::new(Replay {
                avatar,
                ..Replay::default()
            }),
            sent: Mutex::default(),
        }
    }

    pub(crate) fn pass(&self) -> Option<Pass> {
        *self.pass.lock().unwrap()
    }

    /// This member's alien as it last chose it.
    pub(crate) fn avatar(&self) -> Avatar {
        self.replay().avatar
    }

    fn replay(&self) -> std::sync::MutexGuard<'_, Replay> {
        self.replay.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sent(&self) -> std::sync::MutexGuard<'_, Sent> {
        self.sent.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn me(&self) -> MemberIdx {
        MemberIdx(self.me.load(Relaxed))
    }

    /// The menu this member works in, as it last said.
    pub(crate) fn busy(&self) -> Option<Menu> {
        self.replay().busy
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
    peer: PeerId,
    /// The driver's endpoint, for what this device says on the friend link from the room.
    endpoint: Endpoint,
    /// The asking behind [`Room::friends_seen`], once something has asked for it.
    friends_seen: Mutex<Option<Asking>>,
    state: watch::Receiver<RoomState>,
    /// What each share plays, as the host shows it to the room.
    playing: watch::Receiver<Shown>,
    /// How far each share has played, as the host shows it to the room.
    progress: watch::Receiver<Progresses>,
    /// The bubbles the room shows, as the host lets them through.
    bubbles: broadcast::Sender<Bubble>,
    /// How each member's alien and bubbles look, as the host shows them to the room.
    looks: watch::Receiver<LooksTable>,
    /// The room's lasers, as the host releases them.
    shots: broadcast::Sender<Shot>,
    /// Who works in which menu, as the host shows it.
    at_work: watch::Receiver<AtWork>,
    delays: watch::Receiver<Delays>,
    /// The join code the host shares, while this member is its guest.
    profile_join: watch::Receiver<Option<ProfileJoinCode>>,
    /// The code this member's friends knock with, while this member is the host's guest.
    member_invite: watch::Receiver<Option<ProfileJoinCode>>,
    /// The invites and knocks while this member hosts. Empty otherwise.
    gate: watch::Receiver<GateView>,
    // Async mutexes so one task can receive through `&Room` while other threads call `send_audio`.
    audio: tokio::sync::Mutex<mpsc::Receiver<AudioIn>>,
    events: tokio::sync::Mutex<mpsc::Receiver<RoomEvent>>,
    /// The presses on this member's shares, until [`Room::take_presses`] takes them.
    presses: Mutex<Option<mpsc::Receiver<Press>>>,
    /// Firing or dropping this ends the room for this member: it hands off when it hosts.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    /// What this device's friend link answers about this room, for as long as the handle lives.
    _friends: crate::friend::InRoom,
}

impl Room {
    /// Opens a room on `endpoint`, with no invite. Make one with [`Room::invite`]. `me` is the
    /// host's name and alien; a bare name brings the default alien.
    pub async fn host(endpoint: Endpoint, me: Profile) -> Result<Room> {
        Room::start_host(endpoint, me, [], wall_clock(), SERVICE_KEYS).await
    }

    /// [`Room::host`] for a host that believes the passes of a test service and not the real
    /// one's. Only tests reach it.
    #[cfg(any(test, feature = "test-stub"))]
    pub async fn host_believing(
        endpoint: Endpoint,
        me: Profile,
        keys: Vec<ServiceKey>,
    ) -> Result<Room> {
        Room::start_host(endpoint, me, [], wall_clock(), keys.leak()).await
    }

    /// [`Room::host`] on the gate's `clock`, with the `vouched` devices let in on their keys
    /// alone, as a host that took over a room lets in its members. It believes a pass that one
    /// of `keys` signed, its own included.
    pub(crate) async fn start_host(
        endpoint: Endpoint,
        me_as: Profile,
        vouched: impl IntoIterator<Item = PeerId>,
        clock: Clock,
        keys: &'static [ServiceKey],
    ) -> Result<Room> {
        let mut state = RoomState {
            id: RoomId(rand::random()),
            ..RoomState::default()
        };
        let host = PeerId(*endpoint.id().as_bytes());
        // An invite without a relay only works on a LAN, so give the home relay a moment to
        // connect. A loopback-only endpoint (`Relays::Disabled`) has no relay to wait for.
        if !addr::relay_less(&endpoint) {
            let _ = tokio::time::timeout(HOME_RELAY_WAIT, endpoint.online()).await;
        }
        let checked = Checked {
            legacy_queue: false,
            verified: VerifiedPass::of(me_as.pass, keys, &host, clock()).is_some(),
        };
        let own = addr::own_hint(&endpoint);
        let me = join_as(&mut state, host, me_as.clone(), own, checked)?;
        let first = Next::Host {
            state: state.clone(),
            vouched: vouched.into_iter().collect(),
            changed: None,
            first: Vec::new(),
        };
        Ok(Room::start(endpoint, me_as, me, state, first, clock, keys))
    }

    pub async fn join(endpoint: Endpoint, ticket: &RoomTicket, me: Profile) -> Result<Room> {
        Room::join_knocking(endpoint, ticket, me, None).await
    }

    /// [`Room::join`], telling `knocking` when the host puts us in its waiting list. The join
    /// then waits up to 2 minutes and 10 seconds for the host. Dropping the future cancels it
    /// and closes the endpoint, so the host drops the knock at once.
    pub async fn join_knocking(
        endpoint: Endpoint,
        ticket: &RoomTicket,
        me_as: Profile,
        knocking: Option<oneshot::Sender<()>>,
    ) -> Result<Room> {
        let mut closer = CloseOnDrop(Some(endpoint.clone()));
        let c = guest::connect(&endpoint, ticket, me_as.clone(), knocking).await?;
        closer.0 = None;
        let (me, state) = (c.me, c.state.clone());
        let first = Next::Guest(c);
        Ok(Room::start(
            endpoint,
            me_as,
            me,
            state,
            first,
            wall_clock(),
            SERVICE_KEYS,
        ))
    }

    /// Comes back to the room `id` on this device's key, with no invite: dials each contact in
    /// turn and joins the first that hosts that room and lets the device in. The host decides by
    /// its door list, as for any member that comes back. Dropping the future cancels the rejoin
    /// and closes the endpoint.
    pub async fn rejoin(
        endpoint: Endpoint,
        id: RoomId,
        contacts: &[Contact],
        me_as: Profile,
    ) -> Result<Room, RejoinError> {
        let closer = CloseOnDrop(Some(endpoint.clone()));
        let own = PeerId(*endpoint.id().as_bytes());
        let mut heard = Heard::default();
        let mut tried: Vec<PeerId> = Vec::new();
        for contact in contacts {
            if contact.peer == own || tried.contains(&contact.peer) {
                continue;
            }
            let first = tried.is_empty();
            tried.push(contact.peer);
            let Some(at) = addr::dial_addr(&endpoint, contact.peer, &contact.addr) else {
                continue;
            };
            let dial = guest::dial(&endpoint, at, ON_KEY, me_as.clone(), REJOIN_CONNECT, None);
            let c = match tokio::time::timeout(REJOIN_ANSWER, dial).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    heard.note(first, &e);
                    continue;
                }
                Err(_) => {
                    heard.silent = true;
                    continue;
                }
            };
            let hosts = c.state.members.get(&c.state.host).map(|m| m.peer);
            let mine = c.state.members.get(&c.me).map(|m| m.peer);
            if c.state.id != id || hosts != Some(contact.peer) || mine != Some(own) {
                // Another room, or a state that does not add up: leave it at once.
                heard.firm_answer();
                c.conn.close(mosh_core::wire::CLOSE_LEFT.into(), b"left");
                continue;
            }
            let mut closer = closer;
            closer.0 = None;
            let (me, state) = (c.me, c.state.clone());
            return Ok(Room::start(
                endpoint,
                me_as,
                me,
                state,
                Next::Guest(c),
                wall_clock(),
                SERVICE_KEYS,
            ));
        }
        Err(heard.error())
    }

    fn start(
        endpoint: Endpoint,
        me_as: Profile,
        me: MemberIdx,
        state: RoomState,
        first: Next,
        clock: Clock,
        keys: &'static [ServiceKey],
    ) -> Room {
        let (state_tx, state_rx) = watch::channel(state);
        let (playing_tx, playing_rx) = watch::channel(Shown::new());
        let (progress_tx, progress_rx) = watch::channel(Progresses::new());
        let (bubbles_tx, _) = broadcast::channel(BUBBLE_QUEUE);
        let (looks_tx, looks_rx) = watch::channel(LooksTable::new());
        let (shots_tx, _) = broadcast::channel(SHOT_QUEUE);
        let (at_work_tx, at_work) = watch::channel(AtWork::new());
        let (delays_tx, delays) = watch::channel(Delays::new());
        let (profile_join_tx, profile_join) = watch::channel(None);
        let (member_invite_tx, member_invite) = watch::channel(None);
        let (gate_view, gate) = watch::channel(GateView::default());
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        let (events_tx, events) = mpsc::channel(EVENT_QUEUE);
        let (presses_tx, presses) = mpsc::channel(PRESS_QUEUE);
        let (stop, stop_rx) = oneshot::channel();
        let shared = Arc::new(Shared::new(me, me_as.avatar, me_as.pass));
        let peer = PeerId(*endpoint.id().as_bytes());
        let driver = Driver {
            endpoint: endpoint.clone(),
            name: me_as.name,
            listen_only: me_as.listen_only,
            peer,
            shared: shared.clone(),
            state_tx,
            playing_tx,
            progress_tx,
            bubbles_tx: bubbles_tx.clone(),
            looks_tx,
            shots_tx: shots_tx.clone(),
            at_work_tx,
            delays_tx,
            profile_join_tx,
            member_invite_tx,
            gate_view,
            clock,
            keys,
            audio_tx,
            events: events_tx,
            presses: presses_tx,
            heard: Loves::default(),
        };
        // The link is up before the handle is returned, so its first intent is not dropped.
        let first = driver.ready(first);
        Room {
            _friends: crate::friend::in_room(
                peer,
                state_rx.clone(),
                shared.clone(),
                member_invite.clone(),
            ),
            shared,
            peer,
            endpoint,
            friends_seen: Mutex::default(),
            state: state_rx,
            playing: playing_rx,
            progress: progress_rx,
            bubbles: bubbles_tx,
            looks: looks_rx,
            shots: shots_tx,
            at_work,
            delays,
            profile_join,
            member_invite,
            gate,
            audio: audio.into(),
            events: events.into(),
            presses: Mutex::new(Some(presses)),
            stop: Some(stop),
            task: tokio::spawn(driver.run(first, stop_rx)),
        }
    }

    pub fn me(&self) -> MemberIdx {
        self.shared.me()
    }

    /// The protocol this member's link to the host speaks, which bounds what it can send: a host
    /// on an older version never sees a newer reaction. A host, or a room between hosts, speaks
    /// the newest.
    pub fn host_speaks(&self) -> Version {
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Guest { conn, .. } => crate::net::version(conn),
            Link::Host { .. } | Link::Down => Version::NEWEST,
        }
    }

    /// The round trip and the path of this member's own connection to the host, as of now.
    pub fn host_link(&self) -> HostLink {
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { .. } => HostLink::Hosting,
            Link::Guest { conn, .. } => HostLink::of(conn),
            Link::Down => HostLink::Down,
        }
    }

    /// This member's key, which stays the same when its index changes.
    pub fn peer(&self) -> PeerId {
        self.peer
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
    /// limits, which the host would take for a protocol error, the queue source, and a source this
    /// member has not published or has unpublished since. Errs too when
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
        // A song for a share this member has stopped could land on a later share that reuses
        // its id. Intents and songs leave in the order they pass this lock.
        if !replay.sources.contains_key(&source) {
            return Err("this member does not share that source");
        }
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

    /// How far each share in the room has played, as the host shows it: only shares the state
    /// lists, each changing at most every 2 s, and each as of when it arrived, so a reader
    /// advances it with [`Timed::now`]. Empty for a moment after a host change, until each member
    /// restates its own, and always empty in a room whose host runs AudioMosh 0.4.0.
    pub fn progress(&self) -> watch::Receiver<Progresses> {
        self.progress.clone()
    }

    /// Says how far one of this member's shares, the queue source included, has played, or
    /// `None` to show nothing. The host shows a change at most every 2 s per share, the last one
    /// always, aged by its wait. Every new host hears it again, aged. Refuses a progress outside
    /// the wire's limits and a source this member has not published or has unpublished since.
    /// A host on AudioMosh 0.4.0 hears nothing. Errs too when a guest's command queue is full:
    /// the host has not heard it then, so the caller says it again later.
    pub fn set_progress(
        &self,
        source: SourceId,
        progress: Option<Progress>,
    ) -> Result<(), &'static str> {
        if let Some(p) = &progress {
            progress::check(p)?;
        }
        let mut replay = self.shared.replay();
        // As with songs: a progress for a share this member has stopped could land on a later
        // share that reuses its id.
        if !replay.sources.contains_key(&source) {
            return Err("this member does not share that source");
        }
        match progress {
            Some(progress) => replay.progress.insert(
                source,
                Timed {
                    progress,
                    at: Instant::now(),
                },
            ),
            None => replay.progress.remove(&source),
        };
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Progress {
                    who: me,
                    session: LOCAL_SESSION,
                    source,
                    progress,
                });
            }
            // A link to a host on `audiomosh/20` drops it unsent.
            Link::Guest { cmd, .. } => {
                if cmd.try_send(GuestMsg::Progress(source, progress)).is_err() {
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
    /// [`RoomEvent::Rejected`]. Between hosts the intent is dropped, but this member's sources and
    /// avatar are restated to the next host.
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

    /// Round robin plays `rule`, from the next round when it already does. The random value
    /// Shuffle needs is drawn here, and the host draws its own over a guest's (see
    /// `Intent::SetTurns`).
    pub fn set_turns(&self, rule: TurnRule) {
        self.intent(Intent::SetTurns {
            rule,
            seed: rand::random(),
        });
    }

    /// Presses a media key on the stage stream `key`, the live share the caller sees on stage.
    /// The host checks it and passes it to the sharer only, whose player does it. The answer
    /// comes from the host as [`RoomEvent::Pressed`]: its refusal, the sharer's answer, or
    /// `NoAnswer` when the sharer does not answer within 8 s. A press in flight when the host
    /// changes gets no answer. Errs, with nothing sent, when the command queue is full or the
    /// room is between hosts.
    pub fn press(&self, key: StreamKey, action: MediaAction) -> Result<(), &'static str> {
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => cmd
                .send(HostCmd::Press {
                    who: me,
                    session: LOCAL_SESSION,
                    key,
                    action,
                })
                .map_err(|_| "the room closed"),
            Link::Guest { cmd, .. } => cmd
                .try_send(GuestMsg::Press(key, action))
                .map_err(|_| "the room is busy"),
            Link::Down => Err("the room is reconnecting"),
        }
    }

    /// The presses the host passes on for this member's shares, once: a second call gets `None`.
    /// The receiver ends with the room. Answer each through the returned [`Presses`], which holds
    /// the room weakly so it never keeps a leave from saying goodbye.
    pub fn take_presses(self: &Arc<Self>) -> Option<Presses> {
        let rx = self
            .presses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        Some(Presses {
            rx,
            room: Arc::downgrade(self),
        })
    }

    /// The room control this member publishes for its source, as it asked for it.
    pub fn remote(&self, source: SourceId) -> Option<Remote> {
        self.shared.replay().sources.get(&source).map(|i| i.remote)
    }

    /// Changes the room control of one of this member's live shares, and tells the host when
    /// that changed something. Every new host hears it again. True when it changed. Refuses the
    /// queue source and a source this member does not publish.
    pub fn update_remote(
        &self,
        source: SourceId,
        change: impl FnOnce(&mut Remote),
    ) -> Result<bool, &'static str> {
        if source == SourceId::QUEUE {
            return Err("the queue source has no player");
        }
        let mut replay = self.shared.replay();
        let info = replay
            .sources
            .get_mut(&source)
            .ok_or("this member does not share that source")?;
        let before = info.remote;
        change(&mut info.remote);
        if info.remote == before {
            return Ok(false);
        }
        let intent = Intent::Publish(source, info.clone());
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
                // A full queue drops it, so the change is taken back, and a later call makes it
                // again. A reconnect restates the source as it stands.
                if cmd.try_send(GuestMsg::Intent(intent)).is_err() {
                    if let Some(info) = replay.sources.get_mut(&source) {
                        info.remote = before;
                    }
                    return Err("the room is busy");
                }
            }
            Link::Down => {}
        }
        Ok(true)
    }

    fn answer(&self, id: u32, result: MediaResult) {
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Answer {
                    who: me,
                    session: LOCAL_SESSION,
                    id,
                    result,
                });
            }
            Link::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Answer(id, result));
            }
            Link::Down => {}
        }
    }

    /// Has this member's alien say `say`, typed words in `feeling`. The host's floor decides
    /// whether the room shows it (see `mosh_core::chatter::Floor`); a bubble it lets through
    /// comes back on [`Room::bubbles`] like every other. Only typed words take a feeling: a quip
    /// or an answer has its line's own and a reaction none. A host on an older version shows the
    /// words plainly. Dropped while the room is between hosts: a bubble is of the moment.
    pub fn say(&self, say: Say, feeling: Feeling) {
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Say {
                    who: me,
                    session: LOCAL_SESSION,
                    say,
                    feeling,
                });
            }
            Link::Guest { cmd, .. } => {
                let msg = match say {
                    Say::Typed(words) if feeling != Feeling::Plain => {
                        GuestMsg::SayFelt(words, feeling)
                    }
                    say => GuestMsg::Say(say),
                };
                let _ = cmd.try_send(msg);
            }
            Link::Down => {}
        }
    }

    /// The bubbles the room shows from now on, this member's own included. A receiver that
    /// falls more than a few behind skips the oldest.
    pub fn bubbles(&self) -> broadcast::Receiver<Bubble> {
        self.bubbles.subscribe()
    }

    /// Shows `looks` for this member from now on: its temperament and bubble tint, which every
    /// member's app draws. The host paces changes as it does an avatar's, and every later host
    /// hears them again. A host on an older version shows no looks, and the room draws this
    /// member with the defaults.
    pub fn set_looks(&self, looks: Looks) {
        let mut replay = self.shared.replay();
        replay.looks = Some(looks.clone());
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Looks {
                    who: self.me(),
                    session: LOCAL_SESSION,
                    looks,
                });
            }
            Link::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Looks(looks));
            }
            Link::Down => {}
        }
    }

    /// The room's lasers from now on, this member's own included: each member's change to the room
    /// that the host applied, aimed at what changed. The host settles drags and limits a busy
    /// room, so a shot may never come. A receiver that falls behind skips the oldest. Always
    /// silent in a room whose host speaks no `audiomosh/25`. See [`mosh_core::shot`].
    pub fn shots(&self) -> broadcast::Receiver<Shot> {
        self.shots.subscribe()
    }

    /// Who works in which menu, as the host shows it, this member included, in member order. It
    /// changes at most every 250 ms. Empty for a moment after a host change, until each member
    /// says its menu again, and always empty in a room whose host speaks no `audiomosh/25`.
    pub fn at_work(&self) -> watch::Receiver<AtWork> {
        self.at_work.clone()
    }

    /// Tells the room which menu this member works in, or `None` once it closes. Peers learn the
    /// menu and nothing inside it. The engine says it again every 20 s while a menu is open, so
    /// the host keeps it, and to every host this member reaches. A call that changes nothing sends
    /// nothing. A host that speaks no `audiomosh/25` hears nothing.
    pub fn set_busy(&self, menu: Option<Menu>) {
        let mut replay = self.shared.replay();
        if replay.busy == menu {
            return;
        }
        replay.busy = menu;
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Busy {
                    who: me,
                    session: LOCAL_SESSION,
                    menu,
                });
            }
            // A full queue drops it: an open menu goes again with the next restate, and the host
            // forgets a closed one within `FORGET_MS`.
            Link::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Busy(menu.map(Menu::to_byte)));
            }
            Link::Down => {}
        }
    }

    /// Each guest's delay to the host, as the host shows it, in member order: the round trip the
    /// host measured and the own delay the guest said, which [`Delay::heard`] turns into how long
    /// after the host sends audio that guest hears it. The host is not in it, and a guest has no
    /// row until the host reads its round trip. Empty for a moment after a host change, and always
    /// empty in a room whose host speaks no `audiomosh/30`. See [`mosh_core::latency`].
    pub fn delays(&self) -> watch::Receiver<Delays> {
        self.delays.clone()
    }

    /// Says how long this member's own buffer and output hold audio before its ears hear it, in
    /// ms. The engine says it again every 2 s, as the host keeps the latest. Nothing goes while
    /// this member hosts, and a host that speaks no `audiomosh/30` hears nothing.
    pub fn set_own_delay(&self, ms: u16) {
        let ms = ms.min(latency::MAX_MS);
        if let Link::Guest { cmd, .. } =
            &*self.shared.link.read().unwrap_or_else(|e| e.into_inner())
        {
            let _ = cmd.try_send(GuestMsg::OwnDelay(ms));
        }
    }

    /// The host's Discord join code, for this member to put on its own profile. It names the host
    /// whose connection brought it, checked against the key that connection proved. `None` while
    /// the host shares none, as soon as the link to it goes down, while this member hosts, and
    /// always in a room whose host speaks no `audiomosh/35`.
    pub fn profile_join(&self) -> watch::Receiver<Option<ProfileJoinCode>> {
        self.profile_join.clone()
    }

    /// Host only: the join code every member may put on its Discord profile, or `None` to take
    /// it back. A member that only listens, or speaks no `audiomosh/35`, is not sent it. A member
    /// that takes over the room starts with `None`.
    pub fn set_profile_join(&self, code: Option<String>) -> Result<()> {
        let code = code.map(ProfileJoinCode::new).transpose()?;
        self.host_cmd(HostCmd::SetProfileJoin(code))
    }

    /// The host's code for its members' friends to knock with, checked as
    /// [`Room::profile_join`] is. `None` while the host shares none, as soon as the link to it
    /// goes down, while this member hosts or only listens, and always in a room whose host
    /// speaks no `audiomosh/36`.
    pub fn member_invite(&self) -> watch::Receiver<Option<ProfileJoinCode>> {
        self.member_invite.clone()
    }

    /// Host only: the join code a member's friend may fetch from that member, or `None` to take
    /// it back. A member that only listens, or speaks no `audiomosh/36`, is not sent it. A member
    /// that takes over the room starts with `None`.
    pub fn set_member_invite(&self, code: Option<String>) -> Result<()> {
        let code = code.map(ProfileJoinCode::new).transpose()?;
        self.host_cmd(HostCmd::SetMemberInvite(code))
    }

    /// Each member's looks as the host shows them: an entry for every member that set some, which
    /// goes when it leaves. Across a host change each member keeps the looks the last host showed
    /// until it says its own again. Empty under a host before `audiomosh/23`.
    pub fn looks(&self) -> watch::Receiver<LooksTable> {
        self.looks.clone()
    }

    /// Shows `avatar` for this member from now on. The host paces changes (see
    /// `mosh_core::avatar::Pace`), so a burst of them lands as the newest within about 2 s, and
    /// every later host and `Hello` carries it.
    pub fn set_avatar(&self, avatar: Avatar) {
        self.intent(Intent::SetAvatar(avatar));
    }

    /// Replaces the pass this member's next `Hello` carries: the one it sends when it joins the
    /// room again or follows it to a new host. The app calls it when it signs in, renews its
    /// pass or signs out. The mark the room already shows does not change until then.
    pub fn set_pass(&self, pass: Option<Pass>) {
        *self.shared.pass.lock().unwrap() = pass;
    }

    /// This member's alien as it last chose it, which the room shows once the host applies it.
    pub fn avatar(&self) -> Avatar {
        self.shared.avatar()
    }

    /// The plays on stage, one per seat, as this member sees them, for [`Room::love`]. See
    /// [`mosh_core::love`].
    pub fn stage_plays(&self) -> Vec<Play> {
        love::stage_plays(&self.state.borrow(), &self.playing.borrow())
    }

    /// Tells the owner of `play`, through the host, that this member favorited it. The host drops
    /// it without a word unless `play` is on stage and another member's, and forwards one love per
    /// member and play. Not restated to a new host, and dropped between hosts.
    pub fn love(&self, play: Play) {
        let me = self.me();
        match &*self.shared.link.read().unwrap_or_else(|e| e.into_inner()) {
            Link::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Love {
                    who: me,
                    session: LOCAL_SESSION,
                    play,
                });
            }
            Link::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Love(play));
            }
            Link::Down => {}
        }
    }

    /// Says whether the play on stage is one of this member's favorites: `Some` with the play, or
    /// None. The host keeps the word, sets this member's `loves_current` flag while the word names
    /// the play on stage, and takes a few changes per play. Every host this member reaches, the
    /// same one after a lost link included, hears the last word again. Returns false, with nothing
    /// queued, when the command queue is full or the room has closed.
    pub fn love_current(&self, play: Option<Play>) -> bool {
        let mut replay = self.shared.replay();
        let link = self.shared.link.read().unwrap_or_else(|e| e.into_inner());
        let sent = match &*link {
            Link::Host { cmd, .. } => cmd
                .send(HostCmd::LovesCurrent {
                    who: self.me(),
                    session: LOCAL_SESSION,
                    play,
                })
                .is_ok(),
            Link::Guest { cmd, .. } => cmd.try_send(GuestMsg::LovesCurrent(play)).is_ok(),
            Link::Down => !self.task.is_finished(),
        };
        if sent {
            replay.loves_current = play;
        }
        sent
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

    /// Host only: gives the room to `to` and stays in it as a guest, with its shares, queue
    /// entries and vote. Waits until `to` has read the state that names it host, at most two
    /// seconds. On `Err` this member still hosts: `to` is this member, the host refused
    /// ([`TransferError::Refused`]), or `to` did not take the room ([`TransferError::NotTaken`]).
    /// On `Ok` this member is searching for the new host and reports [`RoomEvent::HostChanged`]
    /// with [`Handover::Stayed`] once it joins.
    pub async fn transfer(&self, to: MemberIdx) -> Result<()> {
        if to == self.me() {
            bail!("cannot hand the room to yourself");
        }
        let (reply, answer) = oneshot::channel();
        self.host_cmd(HostCmd::Transfer { to, reply })?;
        Ok(answer.await??)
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
        self.make_invite(policy, label, false).await
    }

    /// Host only: what **Copy invite link** hands out. The newest live invite with exactly
    /// these settings that admits more than one person and has a quarter of its lifetime left,
    /// else a new one (`Gate::reusable`).
    pub async fn copy_link(
        &self,
        policy: InvitePolicy,
        label: Option<String>,
    ) -> Result<(InviteId, RoomTicket)> {
        self.make_invite(policy, label, true).await
    }

    async fn make_invite(
        &self,
        policy: InvitePolicy,
        label: Option<String>,
        reuse: bool,
    ) -> Result<(InviteId, RoomTicket)> {
        let (reply, answer) = oneshot::channel();
        self.host_cmd(HostCmd::Invite {
            policy,
            label,
            reuse,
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

    /// Host only: the invite expires now, for one a fresh invite replaces. It admits no one new,
    /// but the devices the host let in through it still get back in, and its guests still
    /// waiting stay for the host's answer.
    pub fn retire_invite(&self, id: InviteId) -> Result<()> {
        self.host_cmd(HostCmd::Retire(id))
    }

    /// Host only: [`Room::revoke_invite`] for every invite, and takes back the friend invites.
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

    /// Invites the Discord friend `friend` on every device this app knows of theirs. `Ok` once
    /// one device took the frame. Fails for a friend who is in the room.
    ///
    /// A host's invite lets the friend walk in, and the host notes them in [`GateView::invited`].
    /// When no device took the frame, a note this call made is taken back, and one that stood
    /// before it stays. A guest's invite lets the friend knock, needs the host's code
    /// ([`Room::member_invite`]) and shows in [`Room::sent_invites`] once a device took it.
    pub async fn invite_friend(&self, friend: DiscordId) -> Result<()> {
        if !self.is_host() {
            return self.invite_as_member(friend).await;
        }
        let headcount = self.state.borrow().members.len();
        if headcount >= MAX_MEMBERS {
            bail!("the room is full");
        }
        let link = FriendLink::of(self.peer).context("sign in with Discord to invite a friend")?;
        let devices = link.devices_of(friend);
        if devices.is_empty() {
            bail!("AudioMosh has not seen a device of this friend yet");
        }
        // Noted before it is sent, so the host knows the friend by the time they dial.
        let (reply, answer) = oneshot::channel();
        self.host_cmd(HostCmd::InviteFriend { friend, reply })?;
        let noted = answer.await?;
        if noted == FriendInvite::InRoom {
            bail!("this friend is already in the room");
        }
        let invite = Invite {
            headcount: headcount as u8,
            capacity: MAX_MEMBERS as u8,
        };
        let sent = link.send_invite_to_friend(&self.endpoint, &devices, invite);
        if !sent.await {
            if noted == FriendInvite::New {
                // A room that closed or changed hands meanwhile has no note left to take back.
                let _ = self.host_cmd(HostCmd::UninviteFriend(friend));
            }
            bail!("could not reach this friend");
        }
        Ok(())
    }

    async fn invite_as_member(&self, friend: DiscordId) -> Result<()> {
        let link = FriendLink::of(self.peer).context("sign in with Discord to invite a friend")?;
        let host = self
            .code_host()
            .context("the host has not let members invite friends")?;
        let headcount = self.state.borrow().members.len();
        if headcount >= MAX_MEMBERS {
            bail!("the room is full");
        }
        let devices = link.devices_of(friend);
        if devices.is_empty() {
            bail!("AudioMosh has not seen a device of this friend yet");
        }
        let theirs = |peer| devices.iter().any(|(device, _)| *device == peer);
        let here = self.state.borrow().members.values().any(|m| theirs(m.peer));
        if here {
            bail!("this friend is already in the room");
        }
        let invite = Invite {
            headcount: headcount as u8,
            capacity: MAX_MEMBERS as u8,
        };
        let sent = link.send_member_invite_to_friend(&self.endpoint, &devices, host, invite);
        if !sent.await {
            bail!("could not reach this friend");
        }
        let mut sent = self.shared.sent();
        if self.code_host() == Some(host) {
            sent.note(friend, mono_ms());
        }
        Ok(())
    }

    /// The host a friend would knock at, while this member holds its code.
    fn code_host(&self) -> Option<PeerId> {
        code_of(&self.member_invite.borrow()).map(|code| code.host)
    }

    /// The friends this member invited as a guest whose invite still stands, the one invited
    /// longest ago first. It admits nobody, and empties when this member loses its host or
    /// becomes the host, whose own list is [`GateView::invited`].
    pub fn sent_invites(&self) -> Vec<DiscordId> {
        self.shared.sent().standing(mono_ms())
    }

    /// The code a member's `invite` needs, fetched from that member on this room's endpoint.
    /// [`RoomTicket::of_member_code`] makes it the ticket to knock with. `None` without a
    /// friend link, for a host's invite, and when the member gives no code that names the host
    /// the invite named.
    pub async fn fetch_code(&self, invite: &Pending) -> Option<MemberCode> {
        let link = FriendLink::of(self.peer)?;
        link.fetch_for(&self.endpoint, invite).await
    }

    /// Whether a host's `invite` still stands, for a member about to leave this room for it:
    /// asks the host once over the friend link. `false` without a friend link and for a member's
    /// invite, which [`Room::fetch_code`] checks.
    pub async fn host_invite_stands(&self, invite: &Pending) -> bool {
        let Some(link) = FriendLink::of(self.peer) else {
            return false;
        };
        link.host_invite_stands(&self.endpoint, invite).await
    }

    /// The friends who answered from this room, asked as a lobby asks them, while the room and
    /// the friend link both live. `None` without a friend link. After a new sign-in, call it
    /// again: it asks from the new link and the old watch ends. Call it inside the tokio runtime.
    pub fn friends_seen(&self) -> Option<watch::Receiver<Vec<Seen>>> {
        let link = FriendLink::of(self.peer)?;
        let mut asking = self.friends_seen.lock().unwrap_or_else(|e| e.into_inner());
        let current = asking.take().filter(|a| a.asks_for(&link));
        let current = current.unwrap_or_else(|| link.ask_on(self.endpoint.clone()));
        Some(asking.insert(current).seen.clone())
    }

    /// Ends the asking [`Room::friends_seen`] started, and its watches. For a member that has
    /// nobody to invite for now.
    pub fn stop_asking_friends(&self) {
        let mut asking = self.friends_seen.lock().unwrap_or_else(|e| e.into_inner());
        *asking = None;
    }

    /// Host only: the devices the host admitted by hand in earlier rooms, as the app saved
    /// them. They skip the knock through a live invite. Returns once the gate view shows the
    /// list, so a view read after it is never older.
    pub async fn set_known(&self, devices: Vec<PeerId>) -> Result<()> {
        let (done, shown) = oneshot::channel();
        self.host_cmd(HostCmd::SetKnown { devices, done })?;
        Ok(shown.await?)
    }

    /// Host only: what the host's Discord friends get at the door with no invite. A guest whose
    /// checked pass names one of them walks in ([`FriendsDoor::WalkIn`]) or knocks and waits
    /// for the host ([`FriendsDoor::Knock`]). Returns once the door holds the list. A member
    /// that takes over the room starts with [`FriendsDoor::Shut`].
    pub async fn set_friends(&self, friends: FriendsDoor) -> Result<()> {
        let (done, held) = oneshot::channel();
        self.host_cmd(HostCmd::SetFriends { friends, done })?;
        Ok(held.await?)
    }

    /// Host only: the invites, the guests waiting and the known devices. `None` on a guest. A
    /// member that takes over the room starts with an empty view.
    pub fn gate(&self) -> Option<watch::Receiver<GateView>> {
        self.is_host().then(|| self.gate.clone())
    }

    /// The gate view whether or not this member hosts: empty while it does not. An app watches it
    /// from the start and sees the gate of a room it takes over.
    pub fn gate_watch(&self) -> watch::Receiver<GateView> {
        self.gate.clone()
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

/// `me` takes over `state`. `verified` is what its own pass proves: the marks are now its word.
fn promote_host(state: &mut RoomState, me: MemberIdx, verified: bool) -> Result<(), Reject> {
    let now_ms = crate::turns_clock_ms();
    let away_until = now_ms + AWAY_GRACE.as_millis() as u64;
    promote(state, me, verified, now_ms, away_until)
}

/// What the driver runs next.
enum Next {
    /// `vouched` get in on their keys alone: the members of the room a promoted host took over.
    /// `changed` is told once the link is up. `first` holds the connections to admit as soon as
    /// hosting starts: the dial that promoted this member.
    Host {
        state: RoomState,
        vouched: Vec<PeerId>,
        changed: Option<RoomEvent>,
        first: Vec<Greeted>,
    },
    Guest(Connected),
    Search {
        trusted: RoomState,
        from: Option<String>,
        how: Handover,
    },
    Done,
}

/// A role whose link is already up. A search has none.
enum Ready {
    Host(Box<Actor>),
    Guest(Box<Connected>, mpsc::Receiver<GuestMsg>),
    Search(Box<RoomState>, Option<String>, Handover),
    Done,
}

struct Driver {
    endpoint: Endpoint,
    name: String,
    listen_only: bool,
    peer: PeerId,
    shared: Arc<Shared>,
    state_tx: watch::Sender<RoomState>,
    playing_tx: watch::Sender<Shown>,
    progress_tx: watch::Sender<Progresses>,
    bubbles_tx: broadcast::Sender<Bubble>,
    looks_tx: watch::Sender<LooksTable>,
    shots_tx: broadcast::Sender<Shot>,
    at_work_tx: watch::Sender<AtWork>,
    delays_tx: watch::Sender<Delays>,
    profile_join_tx: watch::Sender<Option<ProfileJoinCode>>,
    member_invite_tx: watch::Sender<Option<ProfileJoinCode>>,
    gate_view: watch::Sender<GateView>,
    /// The gate's clock, for every term this member hosts.
    clock: Clock,
    keys: &'static [ServiceKey],
    audio_tx: mpsc::Sender<AudioIn>,
    events: mpsc::Sender<RoomEvent>,
    presses: mpsc::Sender<Press>,
    /// The loves this member showed for its plays as a guest, across its connections.
    heard: Loves,
}

impl Driver {
    async fn run(mut self, first: Ready, mut stop: oneshot::Receiver<()>) {
        let mut ready = first;
        let mut closing = None;
        loop {
            let next = match ready {
                Ready::Host(actor) => match actor.run(&mut stop).await {
                    Exit::SteppedDown(c) => self.stepped_down(*c),
                    Exit::Transferred(trusted, task) => {
                        closing = Some(task);
                        Next::Search {
                            trusted,
                            from: None,
                            how: Handover::Stayed,
                        }
                    }
                    Exit::Done => Next::Done,
                },
                Ready::Guest(c, cmd_rx) => self.guest(*c, cmd_rx, &mut stop).await,
                Ready::Search(trusted, from, how) => {
                    self.search(*trusted, from, how, &mut stop).await
                }
                Ready::Done => break,
            };
            self.shared.set_link(Link::Down);
            ready = self.ready(next);
        }
        // A leave just after a transfer must not cut off the old host's guests mid-read.
        if let Some(task) = closing {
            let _ = task.await;
        }
        self.endpoint.close().await;
    }

    /// Puts the link up for the next role.
    fn ready(&self, next: Next) -> Ready {
        match next {
            Next::Host {
                state,
                vouched,
                changed,
                first,
            } => Ready::Host(Box::new(self.host(state, vouched, changed, first))),
            Next::Search { trusted, from, how } => Ready::Search(Box::new(trusted), from, how),
            Next::Guest(c) => {
                // Each host shows its own boards, which start empty; the looks carried over show
                // until the host lists each member. Cleared before `replay` is taken, so a caller
                // that holds a borrow of `playing` while it calls in cannot deadlock with this.
                self.clear_boards();
                let replay = self.shared.replay();
                let (cmd, cmd_rx) = mpsc::channel(CMD_QUEUE);
                let _ = cmd.try_send(GuestMsg::Subscribe(replay.subs.clone()));
                for intent in replay.restate(self.shared.me(), &c.state) {
                    let _ = cmd.try_send(GuestMsg::Intent(intent));
                }
                for (source, song) in replay.songs() {
                    let _ = cmd.try_send(GuestMsg::Playing(source, Some(song)));
                }
                for (source, p) in replay.progresses() {
                    let _ = cmd.try_send(GuestMsg::Progress(source, Some(p)));
                }
                let _ = cmd.try_send(GuestMsg::LovesCurrent(replay.loves_current));
                // Its looks follow every Welcome, which is also what tells a new host.
                if let Some(looks) = &replay.looks {
                    let _ = cmd.try_send(GuestMsg::Looks(looks.clone()));
                }
                if let Some(menu) = replay.busy {
                    let _ = cmd.try_send(GuestMsg::Busy(Some(menu.to_byte())));
                }
                tokio::spawn(guest::datagram_reader(
                    c.conn.clone(),
                    self.audio_tx.clone(),
                ));
                self.shared.set_link(Link::Guest {
                    cmd,
                    conn: c.conn.clone(),
                });
                // A view of the state made before the link was up read the newest protocol for
                // `Room::host_speaks`, so the state shows again with the new host's.
                self.state_tx.send_modify(|_| ());
                Ready::Guest(Box::new(c), cmd_rx)
            }
            Next::Done => Ready::Done,
        }
    }

    fn host(
        &self,
        state: RoomState,
        vouched: Vec<PeerId>,
        changed: Option<RoomEvent>,
        first: Vec<Greeted>,
    ) -> Actor {
        let me = self.shared.me();
        let mut gate = Gate::default();
        gate.vouch(vouched.into_iter().filter(|p| *p != self.peer));
        let replay = self.shared.replay();
        let router = Arc::new(Router::new(
            self.state_tx.clone(),
            self.playing_tx.clone(),
            self.progress_tx.clone(),
            self.bubbles_tx.clone(),
            self.looks_tx.clone(),
            self.shots_tx.clone(),
            self.at_work_tx.clone(),
            self.delays_tx.clone(),
        ));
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
        for (source, p) in replay.progresses() {
            let _ = local_tx.send(HostCmd::Progress {
                who: me,
                session: LOCAL_SESSION,
                source,
                progress: Some(p),
            });
        }
        let _ = local_tx.send(HostCmd::LovesCurrent {
            who: me,
            session: LOCAL_SESSION,
            play: replay.loves_current,
        });
        if let Some(looks) = &replay.looks {
            let _ = local_tx.send(HostCmd::Looks {
                who: me,
                session: LOCAL_SESSION,
                looks: looks.clone(),
            });
        }
        self.shared.set_link(Link::Host {
            cmd: local_tx,
            router: router.clone(),
        });
        drop(replay);
        let mut actor = Actor {
            endpoint: self.endpoint.clone(),
            router,
            host: self.peer,
            me,
            state,
            cmd_tx,
            cmd_rx,
            local_rx,
            events: self.events.clone(),
            presses: self.presses.clone(),
            desk: Desk::new(rand::random()),
            shared: self.shared.clone(),
            next_session: LOCAL_SESSION,
            intent_buckets: Default::default(),
            avatar_paces: Default::default(),
            mode_pace: Default::default(),
            looks: Default::default(),
            floor: Floor::new(),
            gate,
            clock: self.clock.clone(),
            keys: self.keys,
            waiting: Default::default(),
            door: watch::channel(Default::default()).0,
            gate_view: self.gate_view.clone(),
            kicks: 0,
            gate_dirty: true,
            door_members: Vec::new(),
            first,
            name: self.name.clone(),
            listen_only: self.listen_only,
            lost: Default::default(),
            heard: Default::default(),
            board: Default::default(),
            progress: Default::default(),
            songwatch: Default::default(),
            song_watched_ms: 0,
            loves: Default::default(),
            loved_mine: Default::default(),
            fans: Default::default(),
            start_wait: None,
            // Shots and menus do not outlive their host: members say their menus again.
            volley: Volley::default(),
            at_work: busy::Board::default(),
            delays: latency::Board::default(),
            seen_tracks: Default::default(),
        };
        // Each member's looks show as the last host showed them until it restates its own.
        actor.looks.seed(&actor.state, self.carried_looks());
        // The old host's songs go before the new state, which may no longer list their shares.
        self.clear_boards();
        // The flags the old host set are for its view of the stage: each member says its word again.
        actor.follow_play();
        actor.publish();
        actor.publish_playing();
        actor.publish_progress();
        actor.publish_looks();
        // Told once the link is up and the state names this member, so the handle can invite.
        if let Some(changed) = changed {
            let _ = self.events.try_send(changed);
        }
        actor
    }

    async fn guest(
        &mut self,
        c: Connected,
        cmd_rx: mpsc::Receiver<GuestMsg>,
        stop: &mut oneshot::Receiver<()>,
    ) -> Next {
        let task = guest::Task {
            c,
            endpoint: &self.endpoint,
            state_tx: &self.state_tx,
            playing_tx: &self.playing_tx,
            progress_tx: &self.progress_tx,
            bubbles_tx: &self.bubbles_tx,
            looks_tx: &self.looks_tx,
            shots_tx: &self.shots_tx,
            at_work_tx: &self.at_work_tx,
            delays_tx: &self.delays_tx,
            profile_join_tx: &self.profile_join_tx,
            member_invite_tx: &self.member_invite_tx,
            shared: &self.shared,
            cmd_rx,
            events: &self.events,
            presses: &self.presses,
            heard: &mut self.heard,
        };
        let end = task.run(stop).await;
        self.shared.set_link(Link::Down);
        // However the link ended: each code is that host's, and a kick or a hand-off kills it.
        for code in [&self.profile_join_tx, &self.member_invite_tx] {
            code.send_if_modified(|code| code.take().is_some());
        }
        // After the code: [`Room::invite_friend`] notes a friend only while it holds one.
        self.shared.sent().clear();
        match end {
            GuestEnd::Done => Next::Done,
            GuestEnd::Moved {
                trusted,
                to,
                from,
                old_host,
            } => self.moved(trusted, to, from, old_host).await,
            GuestEnd::Lost { trusted, from } => Next::Search {
                trusted,
                from: Some(from),
                how: Handover::Lost,
            },
        }
    }

    async fn moved(
        &self,
        mut trusted: RoomState,
        to: MemberIdx,
        from: String,
        old_host: Option<PeerId>,
    ) -> Next {
        let me = self.shared.me();
        let how = handover(&trusted, to, old_host);
        if to == me {
            if promote_host(&mut trusted, me, self.verified()).is_err() {
                return self.lost().await;
            }
            let vouched = comeback(&trusted).chain(old_host).collect();
            return Next::Host {
                state: trusted,
                vouched,
                changed: Some(RoomEvent::HostChanged {
                    from: Some(from),
                    how,
                }),
                first: Vec::new(),
            };
        }
        // A guest that read the close before the hand-off state names the new host itself.
        if trusted.host != to {
            let _ = move_host(&mut trusted, to);
        }
        Next::Search {
            trusted,
            from: Some(from),
            how,
        }
    }

    /// Whether this member's own pass holds now, for the mark it gives itself as a host.
    fn verified(&self) -> bool {
        VerifiedPass::of(self.shared.pass(), self.keys, &self.peer, (self.clock)()).is_some()
    }

    /// Looks for the room, and joins or hosts it. See `search`.
    async fn search(
        &self,
        mut trusted: RoomState,
        from: Option<String>,
        how: Handover,
        stop: &mut oneshot::Receiver<()>,
    ) -> Next {
        let me = self.shared.me();
        let me_as = Profile {
            name: self.name.clone(),
            avatar: self.shared.avatar(),
            listen_only: self.listen_only,
            pass: self.shared.pass(),
        };
        let searcher = Searcher {
            endpoint: &self.endpoint,
            me_as: &me_as,
            me,
            trusted: &trusted,
            handed_off: how != Handover::Lost,
            events: &self.events,
        };
        let changed = RoomEvent::HostChanged { from, how };
        match searcher.run(stop).await {
            Found::Joined(c) => {
                // A host that took the room back after a failed transfer has a higher term.
                let same = how == Handover::Lost && host_key(&trusted) == host_key(&c.state);
                self.shared.me.store(c.me.0, Relaxed);
                // The old room's songs go before the new state names its shares.
                self.clear_boards();
                self.carry_looks(&c);
                self.state_tx.send_replace(c.state.clone());
                let _ = self.events.try_send(if same {
                    RoomEvent::Reconnected
                } else {
                    changed
                });
                Next::Guest(*c)
            }
            Found::Host(greeted) => {
                if promote_host(&mut trusted, me, self.verified()).is_err() {
                    return self.lost().await;
                }
                let vouched = comeback(&trusted).collect();
                Next::Host {
                    state: trusted,
                    vouched,
                    changed: Some(changed),
                    first: vec![*greeted],
                }
            }
            Found::Lost => self.lost().await,
            Found::Stopped => Next::Done,
        }
    }

    /// This member hosted alone, and joined a host that outranks it. It may have a new index.
    fn stepped_down(&self, c: Connected) -> Next {
        self.shared.me.store(c.me.0, Relaxed);
        // The old room's songs go before the new state names its shares.
        self.clear_boards();
        self.carry_looks(&c);
        self.state_tx.send_replace(c.state.clone());
        let _ = self.events.try_send(RoomEvent::HostChanged {
            from: None,
            how: Handover::Lost,
        });
        Next::Guest(c)
    }

    /// Forgets what the last host showed: each share's song and progress, who was at work, and
    /// each guest's delay. Every member's looks carry over instead (`carry_looks`).
    fn clear_boards(&self) {
        self.playing_tx.send_replace(Shown::new());
        self.progress_tx.send_replace(Progresses::new());
        self.at_work_tx
            .send_if_modified(|a| !std::mem::take(a).is_empty());
        self.delays_tx
            .send_if_modified(|d| !std::mem::take(d).is_empty());
    }

    /// Each member's looks as the room shows them now, by key.
    fn carried_looks(&self) -> Carried {
        looks::carry(&self.state_tx.borrow(), &self.looks_tx.borrow())
    }

    /// Shows the looks the last host showed under the indices of the host `c` joined, before the
    /// state changes. The guest task keeps them until that host lists each member. A host before
    /// `audiomosh/23` shows none.
    fn carry_looks(&self, c: &Connected) {
        let table = if c.version >= Version::V23 {
            looks::shown(&c.state, &LooksTable::new(), &mut self.carried_looks())
        } else {
            LooksTable::new()
        };
        guest::show_looks(&self.looks_tx, table);
    }

    async fn lost(&self) -> Next {
        let _ = self.events.send(RoomEvent::Disconnected(LOST.into())).await;
        Next::Done
    }
}

#[cfg(test)]
mod tests {
    use mosh_core::room::{Profile, join};

    use super::*;
    use mosh_core::wire::{CLOSE_ROOM_ENDED, CLOSE_UNKNOWN_INVITE};

    fn closed(code: u32) -> anyhow::Error {
        anyhow::Error::new(HostClosed::with_code(code))
    }

    #[test]
    fn a_rejoin_says_the_room_ended_only_on_an_answer_that_says_so() {
        // Only closes on the key with code 1, which a searcher or another room's host gives any
        // key it does not know: the room may still run.
        let mut h = Heard::default();
        h.note(false, &closed(CLOSE_UNKNOWN_INVITE));
        h.note(false, &closed(CLOSE_UNKNOWN_INVITE));
        let e = h.error();
        assert_eq!(e, RejoinError::NotLetIn);
        assert!(e.may_pass(), "kept, since the room may still run");
        assert!(!e.to_string().contains("ended"), "{e}");
        // One answer that says the room is not here is enough.
        for firm in [
            closed(CLOSE_ROOM_ENDED),
            anyhow::Error::new(Reject::NotHosting),
        ] {
            let mut h = Heard::default();
            h.note(false, &closed(CLOSE_UNKNOWN_INVITE));
            h.note(false, &firm);
            assert_eq!(h.error(), RejoinError::Ended);
        }
        // A member that did not answer may still host it.
        let mut h = Heard::default();
        h.note(false, &closed(CLOSE_UNKNOWN_INVITE));
        h.silent = true;
        assert_eq!(h.error(), RejoinError::Unreachable);
        // The likeliest host's code 1 still says the device is out.
        let mut h = Heard::default();
        h.note(true, &closed(CLOSE_UNKNOWN_INVITE));
        assert_eq!(h.error(), RejoinError::NotAdmitted);
    }

    fn me_in(avatar: Avatar) -> (MemberIdx, RoomState) {
        let mut state = RoomState::default();
        let me = join(
            &mut state,
            PeerId([1; 32]),
            Profile::new("ann", avatar),
            PeerAddr::default(),
        )
        .unwrap();
        (me, state)
    }

    #[test]
    fn the_state_tells_a_transfer_from_a_leave() {
        let (ann, mut state) = me_in(Avatar::default());
        let bob_key = PeerId([2; 32]);
        let bob = join(
            &mut state,
            bob_key,
            Profile::new("bob", Avatar::default()),
            PeerAddr::default(),
        )
        .unwrap();
        let old = Some(PeerId([1; 32]));
        // The state still names the old host as a member: it stayed.
        let mut moved = state.clone();
        moved.host = bob;
        assert_eq!(handover(&moved, bob, old), Handover::Stayed);
        // The old host's key is gone: it left.
        let mut left = moved.clone();
        left.members.remove(&ann);
        assert_eq!(handover(&left, bob, old), Handover::Left);
        // The state does not name `to` yet, or no old host is known: a leave.
        assert_eq!(handover(&state, bob, old), Handover::Left);
        assert_eq!(handover(&moved, bob, None), Handover::Left);
    }

    #[test]
    fn a_new_host_hears_the_avatar_only_when_its_state_shows_another() {
        let mine = Avatar::random([4; 8]);
        let mut replay = Replay {
            avatar: Avatar::default(),
            ..Replay::default()
        };
        replay.note(&Intent::SetAvatar(mine));
        assert_eq!(replay.avatar, mine);

        let (me, current) = me_in(mine);
        assert!(replay.restate(me, &current).is_empty());
        // A change the old host never applied, or one dropped between hosts.
        let (me, stale) = me_in(Avatar::default());
        assert_eq!(replay.restate(me, &stale), [Intent::SetAvatar(mine)]);
        // A state that does not list this member yet gets nothing.
        assert!(replay.restate(MemberIdx(9), &stale).is_empty());
    }

    #[test]
    fn a_new_host_keeps_the_time_the_turn_on_stage_already_played() {
        use mosh_core::ids::{MemberIdx, SourceId};
        use mosh_core::room::{SourceInfo, SourceKind, apply, tick};
        use mosh_core::turns::{DEFAULT_LONG_SONG_MS, Phase, Preset, Sequence, Slot, TurnRule};

        let slot = Slot::Time {
            ms: 30_000,
            cut: false,
        };
        let state_at = |now_ms: u64| {
            let mut s = RoomState::default();
            for n in 0..2u8 {
                let name = Profile::new(format!("m{n}"), Avatar::default());
                join(&mut s, PeerId([n; 32]), name, PeerAddr::default()).unwrap();
            }
            let info = SourceInfo {
                label: "tone".into(),
                kind: SourceKind::Device,
                remote: Default::default(),
            };
            apply(&mut s, MemberIdx(1), Intent::Publish(SourceId(3), info), 0).unwrap();
            let rule = TurnRule {
                sequence: Sequence::preset(Preset::InTurn, &[MemberIdx(0), MemberIdx(1)], 2, false),
                slot,
                long_song_ms: DEFAULT_LONG_SONG_MS,
            };
            apply(
                &mut s,
                MemberIdx(0),
                Intent::SetTurns { rule, seed: 0 },
                1_000,
            )
            .unwrap();
            tick(&mut s, now_ms);
            s
        };
        let mut s = state_at(31_000);
        assert_eq!(s.turns.as_ref().unwrap().marked(), 1);
        promote_host(&mut s, MemberIdx(1), false).unwrap();
        let t = s.turns.as_ref().unwrap();
        assert_eq!(t.marked(), 1);
        let left = t.deadline_ms().unwrap() - crate::turns_clock_ms();
        assert!((29_000..=30_000).contains(&left), "{left}");
        let mut s = state_at(70_000);
        assert!(matches!(
            s.turns.as_ref().unwrap().phase,
            Phase::Finishing { .. }
        ));
        promote_host(&mut s, MemberIdx(1), false).unwrap();
        let t = s.turns.as_ref().unwrap();
        assert!(matches!(t.phase, Phase::Finishing { .. }));
        let left = t.deadline_ms().unwrap() - crate::turns_clock_ms();
        assert!(
            (DEFAULT_LONG_SONG_MS as u64 - 1_000..=DEFAULT_LONG_SONG_MS as u64).contains(&left),
            "{left}"
        );
    }
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use iroh::endpoint::{
    ConnectOptions, Connection, ConnectionError, Incoming, RecvStream, SendStream,
};
use iroh::{Endpoint, EndpointAddr, RelayUrl, SecretKey};
use mosh_core::avatar::Avatar;
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, StreamKey};
use mosh_core::invite::{InviteToken, KNOCK_TIMEOUT_MS};
use mosh_core::latency;
use mosh_core::migrate::{Answer, DIAL_MS, Search, accepts};
use mosh_core::pass::Pass;
use mosh_core::room::{Profile, Reject, RoomState, move_host};
use mosh_core::wire::{
    ALPN, ALPNS, CLOSE_LEFT, CLOSE_PROTOCOL, CLOSE_UNKNOWN_INVITE, FrameDecoder, GuestMsg, HostMsg,
    ON_KEY, Version, encode_frame_for, parse_datagram, valid_addr,
};
use n0_future::time::{Instant, interval, sleep_until, timeout};
use tokio::sync::watch;

use crate::end::{DialError, Door, Loss, Reason, loss};
use crate::event::{Event, stream_id};
use crate::uplink::Uplink;
use crate::{relay, ticket};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);
/// The margin lets the host's `KnockTimeout` arrive first.
const KNOCK_WAIT: Duration = Duration::from_millis(KNOCK_TIMEOUT_MS + 10_000);
const CLOSE_WAIT: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_millis(250);
/// A member that dials the searching page gets the app's 4 s to finish, and at most 64 such
/// dials are answered at once; the page refuses the rest.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_ANSWERS: usize = 64;
const DELAY_NOT_TOLD: u32 = u32::MAX;
/// A first join speaks only to a host that reads `listen_only`. An older one would put the page
/// in its line to host the room. A search speaks every version, because the member it finds may
/// be older.
const FIRST_JOIN: Version = Version::V31;

pub(crate) trait Page {
    fn event(&self, event: Event<'_>);
    fn audio(&self, key: u32, seq: u32, payload: &[u8]);
}

pub(crate) struct Control {
    left: watch::Sender<bool>,
    conn: Mutex<Option<Connection>>,
    own_delay: AtomicU32,
}

impl Control {
    fn new() -> Control {
        Control {
            left: watch::Sender::new(false),
            conn: Mutex::new(None),
            own_delay: AtomicU32::new(DELAY_NOT_TOLD),
        }
    }

    fn conn(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn has_left(&self) -> bool {
        *self.left.borrow()
    }

    pub(crate) fn set_own_delay(&self, ms: u32) {
        let ms = ms.min(u32::from(latency::MAX_MS));
        self.own_delay.store(ms, Ordering::Relaxed);
    }

    pub(crate) fn leave(&self) {
        self.left.send_replace(true);
        if let Some(conn) = &*self.conn() {
            conn.close(CLOSE_LEFT.into(), b"left");
        }
    }
}

struct Link {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<HostMsg>,
    version: Version,
    me: MemberIdx,
    state: RoomState,
}

pub(crate) struct Session<P> {
    endpoint: Uplink,
    me_as: Profile,
    relays: Vec<RelayUrl>,
    page: P,
    control: Arc<Control>,
}

pub(crate) struct Welcomed<P> {
    session: Session<P>,
    link: Link,
}

/// What the page says about itself in every `Hello`: it only listens, and it shows its pass when
/// it has one. Bytes that are no pass count as none, and the host alone judges a pass that is one.
fn page_profile(name: String, pass: &[u8]) -> Profile {
    let mut me = Profile::listener(name, Avatar::default());
    me.pass = Pass::parse(pass).ok();
    me
}

/// Joins the room in `invite` as `name`, with the identity `key`, or a new one when it is empty,
/// and with the pass `pass`, or none when it is empty.
/// Nothing connects unless the ticket's relay is one of `relays`. `cancel` leaves the join, also
/// while the host has not answered a knock. Every failure reaches the page as `ended` before it
/// is returned.
pub(crate) async fn join<P: Page>(
    invite: &str,
    name: String,
    key: &[u8],
    pass: &[u8],
    relays: &[String],
    page: P,
    cancel: impl Future<Output = ()>,
) -> Result<Welcomed<P>, Reason> {
    let ticket = match ticket::parse_invite(invite) {
        Ok(ticket) => ticket,
        Err(e) => return fail(&page, Reason::refused(e.to_string(), false)),
    };
    let secret = match secret_of(key) {
        Ok(secret) => secret,
        Err(reason) => return fail(&page, reason),
    };
    let relays = relay::parse(relays);
    let Some(addr) = relay::ticket_addr(&ticket.addr, &relays) else {
        return fail(&page, Reason::Relay { again: false });
    };
    let me_as = page_profile(name, pass);
    let door = Door::Link(ticket.invite);
    connect(secret, relays, addr, door, me_as, page, cancel).await
}

/// Joins the room that the friend's device `host`, 64 hex characters, is hosting, with no invite:
/// the host's gate lets the page in on its pass, or closes. The rest is as [`join`].
pub(crate) async fn join_friend<P: Page>(
    host: &str,
    name: String,
    key: &[u8],
    pass: &[u8],
    relays: &[String],
    page: P,
    cancel: impl Future<Output = ()>,
) -> Result<Welcomed<P>, Reason> {
    let secret = match secret_of(key) {
        Ok(secret) => secret,
        Err(reason) => return fail(&page, reason),
    };
    let relays = relay::parse(relays);
    let Some(host) = device_key(host) else {
        return fail(&page, Reason::refused("That is not a device key.", false));
    };
    // A device is reached through the relay it is homed on, which the directory does not say.
    let addr = relay::member_addr(host, &PeerAddr::default(), &relays)
        .filter(|addr| addr.relay_urls().next().is_some());
    let Some(addr) = addr else {
        return fail(&page, Reason::Relay { again: false });
    };
    let me_as = page_profile(name, pass);
    connect(secret, relays, addr, Door::Key, me_as, page, cancel).await
}

/// A device key from 64 hex characters.
pub(crate) fn device_key(hex: &str) -> Option<PeerId> {
    let bytes = data_encoding::HEXLOWER.decode(hex.as_bytes()).ok()?;
    Some(PeerId(bytes.try_into().ok()?))
}

/// The page's identity from its 32 bytes, or a new one when there are none.
pub(crate) fn secret_of(key: &[u8]) -> Result<SecretKey, Reason> {
    match <[u8; 32]>::try_from(key) {
        Ok(bytes) => Ok(SecretKey::from_bytes(&bytes)),
        Err(_) if key.is_empty() => Ok(SecretKey::generate()),
        Err(_) => Err(Reason::refused("The identity must be 32 bytes.", false)),
    }
}

fn fail<T>(page: &impl Page, reason: Reason) -> Result<T, Reason> {
    page.event(Event::Ended(&reason));
    Err(reason)
}

async fn connect<P: Page>(
    secret: SecretKey,
    relays: Vec<RelayUrl>,
    addr: EndpointAddr,
    door: Door,
    me_as: Profile,
    page: P,
    cancel: impl Future<Output = ()>,
) -> Result<Welcomed<P>, Reason> {
    let Some(endpoint) = Uplink::open(secret, &relays).await else {
        return fail(&page, Reason::Relay { again: true });
    };
    let session = Session {
        endpoint,
        me_as,
        relays,
        page,
        control: Arc::new(Control::new()),
    };
    enter(session, addr, door, cancel).await
}

async fn enter<P: Page>(
    session: Session<P>,
    addr: EndpointAddr,
    door: Door,
    cancel: impl Future<Output = ()>,
) -> Result<Welcomed<P>, Reason> {
    let knocking = || session.page.event(Event::Knocking);
    let dialing = dial(
        &session.endpoint,
        addr,
        door.invite(),
        session.me_as.clone(),
        FIRST_JOIN,
        CONNECT_TIMEOUT,
        knocking,
    );
    // Losing the race drops the dial, which closes its connection as a leave.
    let dialed = tokio::select! {
        biased;
        () = cancel => None,
        dialed = dialing => Some(dialed),
    };
    let reason = match dialed {
        Some(Ok(link)) => {
            *session.control.conn() = Some(link.conn.clone());
            session.page.event(Event::Joined(link.me));
            session.page.event(Event::Room(&link.state, link.me));
            return Ok(Welcomed { session, link });
        }
        Some(Err(e)) => {
            // A home relay that connects shows the relay is not what failed.
            let online = n0_future::future::poll_once(session.endpoint.online())
                .await
                .is_some();
            match e {
                DialError::Failed if !online => Reason::Relay { again: true },
                e => door.reason(&e),
            }
        }
        None => Reason::Left,
    };
    session.endpoint.close().await;
    session.page.event(Event::Ended(&reason));
    Err(reason)
}

impl<P: Page> Welcomed<P> {
    pub(crate) fn control(&self) -> Arc<Control> {
        self.session.control.clone()
    }

    /// Listens until the page leaves or the room is over for it, says `ended`, and closes the
    /// endpoint.
    pub(crate) async fn run(self) {
        let Welcomed { session, link } = self;
        let reason = session.follow(link).await;
        session.page.event(Event::Ended(&reason));
        session.endpoint.close().await;
    }
}

impl<P: Page> Session<P> {
    fn tell_unless_left(&self, event: Event<'_>) {
        if !self.control.has_left() {
            self.page.event(event);
        }
    }

    /// Follows the room from host to host until it is over for the page, and says why.
    async fn follow(&self, link: Link) -> Reason {
        let mut left = self.control.left.subscribe();
        let reason = tokio::select! {
            biased;
            _ = async { let _ = left.wait_for(|l| *l).await; } => Reason::Left,
            reason = self.rooms(link) => reason,
        };
        // A leave from inside a callback may have come after the last look.
        if self.control.has_left() {
            Reason::Left
        } else {
            reason
        }
    }

    async fn rooms(&self, mut link: Link) -> Reason {
        loop {
            let me = link.me;
            let mut trusted = link.state.clone();
            let loss = self.listen(link, &mut trusted).await;
            // A connection that still stands would keep the page in the room.
            if let Some(conn) = self.control.conn().take() {
                conn.close(0u32.into(), b"bye");
            }
            let handed_off = match loss {
                Loss::Over(reason) => return reason,
                Loss::Moved(to) => {
                    if trusted.host != to {
                        let _ = move_host(&mut trusted, to);
                    }
                    true
                }
                Loss::Lost => false,
            };
            self.tell_unless_left(Event::Searching);
            let Some(found) = self.search(&trusted, me, handed_off).await else {
                return Reason::Lost;
            };
            link = found;
            *self.control.conn() = Some(link.conn.clone());
            self.tell_unless_left(Event::Room(&link.state, link.me));
        }
    }

    /// Listens to one host until the connection is lost or says the room is over. `trusted`
    /// follows the host's states, and never names the page as host.
    async fn listen(&self, link: Link, trusted: &mut RoomState) -> Loss {
        let Link {
            conn,
            mut send,
            mut recv,
            mut dec,
            version,
            me,
            ..
        } = link;
        let lost = |trusted: &RoomState| loss(conn.close_reason().as_ref(), trusted, me);
        let mut subscribed = stage_keys(trusted);
        let subscribe = GuestMsg::Subscribe(subscribed.clone());
        if write(&mut send, &subscribe, version).await.is_err() {
            return lost(trusted);
        }
        let mut say_delay = interval(Duration::from_millis(latency::EVERY_MS));
        loop {
            tokio::select! {
                msg = read(&mut recv, &mut dec) => match msg {
                    Ok(Some(HostMsg::State(state))) if state.host == me => {
                        // An older host that leaves with no app member left hands the page the
                        // room, then closes with `CLOSE_MOVED`. A newer one never does.
                        if version >= Version::V31 {
                            return Loss::Over(Reason::Lost);
                        }
                    }
                    Ok(Some(HostMsg::State(state))) => {
                        if state.host != trusted.host {
                            // Closing tells the old host that the hand-off was read.
                            conn.close(0u32.into(), b"moved");
                            let to = state.host;
                            *trusted = state;
                            return Loss::Moved(to);
                        }
                        *trusted = state;
                        self.tell_unless_left(Event::Room(trusted, me));
                        let keys = stage_keys(trusted);
                        if keys != subscribed {
                            subscribed = keys;
                            let subscribe = GuestMsg::Subscribe(subscribed.clone());
                            if write(&mut send, &subscribe, version).await.is_err() {
                                return lost(trusted);
                            }
                        }
                    }
                    Ok(Some(HostMsg::Kicked)) => return Loss::Over(Reason::Kicked),
                    Ok(Some(HostMsg::Ended)) => return Loss::Over(Reason::RoomEnded),
                    Ok(Some(HostMsg::Welcome { .. } | HostMsg::Knocking | HostMsg::Claim { .. })) => {
                        return Loss::Over(Reason::Lost);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        // Only a host that removed us ends the stream. Its close says why.
                        let _ = timeout(CLOSE_WAIT, conn.closed()).await;
                        return match lost(trusted) {
                            Loss::Lost => Loss::Over(Reason::Lost),
                            other => other,
                        };
                    }
                    Err(()) => return lost(trusted),
                },
                Ok(datagram) = conn.read_datagram() => {
                    if let Ok((header, payload)) = parse_datagram(&datagram)
                        && !self.control.has_left()
                    {
                        let key = StreamKey {
                            member: header.member,
                            source: header.source,
                        };
                        self.page.audio(stream_id(key), header.seq, payload);
                    }
                }
                _ = say_delay.tick() => {
                    let ms = self.control.own_delay.load(Ordering::Relaxed);
                    let Ok(ms) = u16::try_from(ms) else { continue };
                    if write(&mut send, &GuestMsg::OwnDelay(ms), version).await.is_err() {
                        return lost(trusted);
                    }
                }
                // A refusal tells a searching member that a host is alive.
                Some(incoming) = self.endpoint.accept() => incoming.refuse(),
            }
        }
    }

    /// Looks for the room as the app's guest does, but never hosts. `None` when the search ran
    /// out of time.
    async fn search(&self, trusted: &RoomState, me: MemberIdx, handed_off: bool) -> Option<Link> {
        let started = Instant::now();
        let now = || started.elapsed().as_millis() as u64;
        let mut search = match handed_off {
            true => Search::handed_off(trusted, me, 0),
            false => Search::new(trusted, me, 0),
        };
        let my_key = PeerId(*self.endpoint.id().as_bytes());
        let members: BTreeSet<PeerId> = trusted.members.values().map(|m| m.peer).collect();
        let mut dials = FuturesUnordered::new();
        let mut answers = FuturesUnordered::new();
        let mut dialing: BTreeSet<MemberIdx> = BTreeSet::new();
        let mut retry_at: BTreeMap<MemberIdx, Instant> = BTreeMap::new();
        loop {
            let t = now();
            search.tick(t);
            if search.expired(t) {
                return None;
            }
            let wall = Instant::now();
            for who in search.targets() {
                if dialing.contains(&who) || retry_at.get(&who).is_some_and(|&at| at > wall) {
                    continue;
                }
                let Some(addr) = trusted
                    .members
                    .get(&who)
                    .and_then(|m| relay::member_addr(m.peer, &m.addr, &self.relays))
                else {
                    continue;
                };
                dialing.insert(who);
                let me_as = self.me_as.clone();
                dials.push(async move {
                    let connect = Duration::from_millis(DIAL_MS);
                    let dialed = dial(
                        &self.endpoint,
                        addr,
                        ON_KEY,
                        me_as,
                        Version::V20,
                        connect,
                        || {},
                    );
                    let r = timeout(connect, dialed).await;
                    (who, r.unwrap_or(Err(DialError::Failed)))
                });
            }
            let turn_end = started + Duration::from_millis(search.turn_end());
            let wake = retry_at
                .values()
                .copied()
                .filter(|&at| at > wall)
                .fold(turn_end, Instant::min);
            tokio::select! {
                Some((who, dialed)) = dials.next() => {
                    dialing.remove(&who);
                    retry_at.insert(who, Instant::now() + RETRY);
                    let key = trusted.members.get(&who).map(|m| m.peer);
                    match dialed {
                        Ok(l) if key.is_some_and(|k| accepts(trusted, k, my_key, l.me, &l.state)) => {
                            return Some(l);
                        }
                        Ok(l) => {
                            // That member let us in already: leave, so it keeps no ghost.
                            l.conn.close(CLOSE_LEFT.into(), b"not the room");
                            search.answer(who, Answer::Failed, now());
                        }
                        Err(e) => search.answer(who, e.answer(), now()),
                    }
                }
                Some(incoming) = self.endpoint.accept() => {
                    if answers.len() < MAX_ANSWERS {
                        answers.push(timeout(ANSWER_TIMEOUT, not_hosting(incoming, &members)));
                    } else {
                        incoming.refuse();
                    }
                }
                Some(_) = answers.next() => {}
                _ = sleep_until(wake) => {}
            }
        }
    }
}

/// Tells a member that dials the searching page that the page does not host, as the app's
/// searcher does. A `/30` member also dials the page, which is behind it in its line. While that
/// dial is unanswered, the member takes the page's dial for a crossing one, where only the lower
/// key hosts, so half the rooms would wait another turn.
async fn not_hosting(incoming: Incoming, members: &BTreeSet<PeerId>) {
    let Ok(accepting) = incoming.accept() else {
        return;
    };
    let Ok(conn) = accepting.await else { return };
    if !members.contains(&PeerId(*conn.remote_id().as_bytes())) {
        conn.close(CLOSE_UNKNOWN_INVITE.into(), b"");
        return;
    }
    let version = Version::from_alpn(conn.alpn()).unwrap_or(Version::V20);
    let answer = HostMsg::Rejected(Reject::NotHosting);
    if let Ok((mut send, _recv)) = conn.accept_bi().await
        && let Some(frame) = encode_frame_for(&answer, version)
        && send.write_all(&frame).await.is_ok()
    {
        let _ = send.finish();
        let _ = timeout(CLOSE_WAIT, conn.closed()).await;
    }
    conn.close(CLOSE_PROTOCOL.into(), b"");
}

fn stage_keys(state: &RoomState) -> Vec<StreamKey> {
    state.stage.iter().map(|seat| seat.key).collect()
}

struct LeaveOnDrop(Option<Connection>);

impl Drop for LeaveOnDrop {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            conn.close(CLOSE_LEFT.into(), b"left");
        }
    }
}

async fn dial(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    invite: InviteToken,
    me_as: Profile,
    oldest: Version,
    connect_timeout: Duration,
    knocking: impl FnOnce(),
) -> Result<Link, DialError> {
    let older = ALPNS
        .iter()
        .filter(|a| **a != ALPN && Version::from_alpn(a) >= Some(oldest));
    let options = ConnectOptions::new().with_additional_alpns(older.map(|a| a.to_vec()).collect());
    let connecting = async {
        let connecting = endpoint
            .connect_with_opts(addr, ALPN, options)
            .await
            .map_err(|e| dial_error(&e))?;
        connecting.await.map_err(|e| dial_error(&e))
    };
    let conn = timeout(connect_timeout, connecting)
        .await
        .map_err(|_| DialError::Failed)??;
    let version = Version::from_alpn(conn.alpn()).unwrap_or(Version::V20);
    let mut leave = LeaveOnDrop(Some(conn.clone()));
    let hint = own_hint(endpoint);
    let mut deadline = Instant::now() + WELCOME_TIMEOUT;
    let opened = timeout(WELCOME_TIMEOUT, async {
        let (mut send, recv) = conn.open_bi().await.map_err(|_| ())?;
        let hello = GuestMsg::Hello {
            invite,
            name: me_as.name,
            addr: hint,
            avatar: me_as.avatar,
            listen_only: me_as.listen_only,
            pass: me_as.pass,
        };
        write(&mut send, &hello, version).await?;
        Ok::<_, ()>((send, recv))
    })
    .await;
    let Ok(Ok((send, mut recv))) = opened else {
        return Err(why_closed(&conn).await);
    };
    let mut dec = FrameDecoder::<HostMsg>::speaking(version);
    let mut knocking = Some(knocking);
    loop {
        let next = tokio::select! {
            msg = read(&mut recv, &mut dec) => msg,
            _ = sleep_until(deadline) => return Err(match knocking {
                Some(_) => DialError::Failed,
                None => DialError::KnockUnanswered,
            }),
        };
        match next {
            Ok(Some(HostMsg::Welcome { you, state }))
                if state.members.contains_key(&you) && state.host != you =>
            {
                leave.0 = None;
                return Ok(Link {
                    conn,
                    send,
                    recv,
                    dec,
                    version,
                    me: you,
                    state,
                });
            }
            Ok(Some(HostMsg::Rejected(r))) => return Err(DialError::Rejected(r)),
            Ok(Some(HostMsg::Knocking)) if knocking.is_some() => {
                deadline = Instant::now() + KNOCK_WAIT;
                if let Some(knocking) = knocking.take() {
                    knocking();
                }
            }
            Ok(Some(_)) => return Err(DialError::OutOfTurn),
            Ok(None) | Err(()) => return Err(why_closed(&conn).await),
        }
    }
}

fn dial_error(e: &(dyn std::error::Error + 'static)) -> DialError {
    std::iter::successors(Some(e), |e| e.source())
        .find_map(|e| e.downcast_ref::<ConnectionError>())
        .map_or(DialError::Failed, DialError::of_connection)
}

async fn why_closed(conn: &Connection) -> DialError {
    let _ = timeout(CLOSE_WAIT, conn.closed()).await;
    conn.close_reason()
        .map_or(DialError::Failed, |e| DialError::of_connection(&e))
}

fn own_hint(endpoint: &Endpoint) -> PeerAddr {
    let hint = PeerAddr {
        relay: endpoint.addr().relay_urls().next().map(|u| u.to_string()),
        direct: Vec::new(),
    };
    if valid_addr(&hint) {
        hint
    } else {
        PeerAddr::default()
    }
}

async fn write(send: &mut SendStream, msg: &GuestMsg, version: Version) -> Result<(), ()> {
    match encode_frame_for(msg, version) {
        Some(frame) => send.write_all(&frame).await.map_err(|_| ()),
        None => Ok(()),
    }
}

/// Cancel safe, as noq's `RecvStream::read` is.
async fn read(
    recv: &mut RecvStream,
    dec: &mut FrameDecoder<HostMsg>,
) -> Result<Option<HostMsg>, ()> {
    let mut buf = [0u8; 8192];
    loop {
        if let Some(msg) = dec.next_msg().map_err(|_| ())? {
            return Ok(Some(msg));
        }
        match recv.read(&mut buf).await.map_err(|_| ())? {
            Some(n) => dec.push(&buf[..n]),
            None => return Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ticket::RoomTicket;
    use iroh::RelayMode;
    use iroh::endpoint::presets;
    use mosh_core::pass::KeyId;
    use mosh_core::room::join as add_member;
    use mosh_core::wire::{ALPN_30, ALPN_31, CLOSE_MOVED, CLOSE_ROOM_ENDED};
    use std::cell::RefCell;
    use std::future::pending;

    #[derive(Default)]
    struct Heard(RefCell<Vec<serde_json::Value>>);

    impl Page for &Heard {
        fn event(&self, event: Event<'_>) {
            self.0.borrow_mut().push(event.to_json());
        }

        fn audio(&self, _: u32, _: u32, _: &[u8]) {}
    }

    /// The join fails on the first poll, so it needs no runtime, no relay and no network.
    fn refused_at_once(invite: &str, relays: &[String]) -> (Reason, Vec<serde_json::Value>) {
        let heard = Heard::default();
        let joined = n0_future::future::block_on(join(
            invite,
            "web".into(),
            &[],
            &[],
            relays,
            &heard,
            pending(),
        ));
        let Err(reason) = joined else {
            panic!("joined");
        };
        (reason, heard.0.into_inner())
    }

    async fn endpoint(alpns: &[&[u8]]) -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(alpns.iter().map(|a| a.to_vec()).collect())
            .bind()
            .await
            .unwrap()
    }

    fn local_addr(endpoint: &Endpoint) -> EndpointAddr {
        let port = endpoint.bound_sockets()[0].port();
        EndpointAddr::new(endpoint.id()).with_ip_addr(([127, 0, 0, 1], port).into())
    }

    /// The page's session over loopback, and what it heard.
    async fn dialing(heard: &Heard) -> Session<&Heard> {
        Session {
            endpoint: endpoint(&ALPNS).await.into(),
            me_as: Profile::listener("web", Avatar::default()),
            relays: Vec::new(),
            page: heard,
            control: Arc::new(Control::new()),
        }
    }

    /// Members 0 ("ann") and 1, the page.
    fn two() -> RoomState {
        let mut s = RoomState::default();
        for (key, name) in [(1, "ann"), (2, "web")] {
            add_member(&mut s, PeerId([key; 32]), name.into(), PeerAddr::default()).unwrap();
        }
        s
    }

    /// Takes one join on `host` and reads its `Hello`.
    async fn hello(host: &Endpoint) -> (Connection, SendStream, RecvStream, Version) {
        let (conn, send, recv, version, said) = hello_message(host).await;
        let GuestMsg::Hello {
            listen_only, pass, ..
        } = said
        else {
            panic!("the page's first message is not a Hello");
        };
        // `audiomosh/30` carries neither field.
        if version >= Version::V31 {
            assert!(
                listen_only && pass.is_none(),
                "the page joins to listen, with no pass"
            );
        }
        (conn, send, recv, version)
    }

    async fn hello_message(
        host: &Endpoint,
    ) -> (Connection, SendStream, RecvStream, Version, GuestMsg) {
        let conn = host.accept().await.unwrap().await.unwrap();
        let version = Version::from_alpn(conn.alpn()).unwrap();
        let (send, mut recv) = conn.accept_bi().await.unwrap();
        let mut dec = FrameDecoder::<GuestMsg>::speaking(version);
        let mut buf = [0; 1024];
        let said = loop {
            if let Some(msg) = dec.next_msg().unwrap() {
                break msg;
            }
            let n = recv.read(&mut buf).await.unwrap().unwrap();
            dec.push(&buf[..n]);
        };
        (conn, send, recv, version, said)
    }

    /// The pass in the `Hello` of a page that was handed `pass`.
    async fn pass_in_hello(pass: &[u8]) -> Option<Pass> {
        let host = endpoint(&[ALPN]).await;
        let heard = Heard::default();
        let mut session = dialing(&heard).await;
        session.me_as = page_profile("web".into(), pass);
        let entering = enter(session, local_addr(&host), Door::Link(ON_KEY), pending());
        let hosting = async {
            let (conn, mut send, _recv, version, said) = hello_message(&host).await;
            let rejected = HostMsg::Rejected(Reject::NotHosting);
            say(&mut send, &rejected, version).await;
            conn.closed().await;
            said
        };
        let (_, said) = within(async { tokio::join!(entering, hosting) }).await;
        let GuestMsg::Hello {
            pass, listen_only, ..
        } = said
        else {
            panic!("not a Hello");
        };
        assert!(
            listen_only,
            "a pass does not make the page more than a listener"
        );
        pass
    }

    #[tokio::test]
    async fn the_pages_pass_reaches_the_host_in_its_hello() {
        let device = PeerId([7; 32]);
        let pass = Pass::sign_with(KeyId(1), 42, device, 1_000, 2_000, |_| [9; 64]).unwrap();
        assert_eq!(pass_in_hello(&pass.to_bytes()).await, Some(pass));
    }

    #[tokio::test]
    async fn bytes_that_are_no_pass_arrive_as_none() {
        let pass = Pass::sign_with(KeyId(1), 42, PeerId([7; 32]), 1_000, 2_000, |_| [9; 64])
            .unwrap()
            .to_bytes();
        let mut wrong_domain = pass;
        wrong_domain[0] ^= 1;
        for junk in [&[][..], b"junk", &pass[..141], &wrong_domain] {
            assert_eq!(pass_in_hello(junk).await, None, "{} bytes", junk.len());
        }
    }

    /// A join on a key sends no invite, and reads the host's silent close as a no.
    #[tokio::test]
    async fn a_join_on_a_key_reads_a_silent_close_as_no_walk_in() {
        let host = endpoint(&[ALPN]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = enter(session, local_addr(&host), Door::Key, pending());
        let hosting = async {
            let (conn, _send, _recv, _, said) = hello_message(&host).await;
            conn.close(CLOSE_UNKNOWN_INVITE.into(), b"");
            said
        };
        let (entered, said) = within(async { tokio::join!(entering, hosting) }).await;
        let GuestMsg::Hello {
            invite,
            listen_only,
            ..
        } = said
        else {
            panic!("not a Hello");
        };
        assert_eq!((invite, listen_only), (ON_KEY, true));
        let Err(Reason::Refused { sentence, .. }) = entered else {
            panic!("not refused");
        };
        assert_eq!(sentence, "This room is not letting friends walk in.");
        assert_eq!(names(&heard), ["ended"]);
    }

    #[test]
    fn a_join_on_a_key_needs_a_device_key_and_a_relay() {
        let refused = |host: &str, relays: &[String]| {
            let heard = Heard::default();
            let joined = n0_future::future::block_on(join_friend(
                host,
                "web".into(),
                &[],
                &[],
                relays,
                &heard,
                pending(),
            ));
            joined.err().expect("joined")
        };
        let relay = ["https://relay.example.net/".to_owned()];
        for bad in ["", "ab", "zz", &"0A".repeat(32)] {
            let Reason::Refused { again: false, .. } = refused(bad, &relay) else {
                panic!("{bad}");
            };
        }
        assert_eq!(
            refused(&"05".repeat(32), &[]),
            Reason::Relay { again: false }
        );
    }

    async fn say(send: &mut SendStream, msg: &HostMsg, version: Version) {
        let frame = encode_frame_for(msg, version).unwrap();
        send.write_all(&frame).await.unwrap();
    }

    fn names(heard: &Heard) -> Vec<String> {
        let of = |e: &serde_json::Value| e["type"].as_str().unwrap().to_owned();
        heard.0.borrow().iter().map(of).collect()
    }

    /// A page that waits for what never comes would hang the test.
    async fn within<T>(f: impl Future<Output = T>) -> T {
        timeout(Duration::from_secs(5), f).await.expect("hung")
    }

    /// An older host would line the page up to host the room, so the page speaks to none.
    #[tokio::test]
    async fn a_host_older_than_the_listen_only_flag_is_refused() {
        let host = endpoint(&[ALPN_30]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = enter(session, local_addr(&host), Door::Link(ON_KEY), pending());
        let accepting = async { host.accept().await.unwrap().await };
        let (entered, accepted) = within(async { tokio::join!(entering, accepting) }).await;
        assert!(accepted.is_err(), "the handshake fails");
        let Err(Reason::Refused { sentence, .. }) = entered else {
            panic!("not refused");
        };
        assert!(
            sentence.contains("newer version of AudioMosh"),
            "{sentence}"
        );
    }

    /// The release before `audiomosh/32` speaks `/31` alone, and lets the page in.
    #[tokio::test]
    async fn a_host_that_speaks_only_31_lets_the_page_in() {
        let host = endpoint(&[ALPN_31]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = async {
            let welcomed = enter(session, local_addr(&host), Door::Link(ON_KEY), pending()).await;
            welcomed.unwrap().run().await;
        };
        let hosting = async {
            let (conn, mut send, _recv, version) = hello(&host).await;
            assert_eq!(version, Version::V31);
            let welcome = HostMsg::Welcome {
                you: MemberIdx(1),
                state: two(),
            };
            say(&mut send, &welcome, version).await;
            n0_future::time::sleep(Duration::from_millis(300)).await;
            conn.close(CLOSE_ROOM_ENDED.into(), b"ended");
        };
        within(async { tokio::join!(entering, hosting) }).await;
        assert_eq!(names(&heard).first().map(String::as_str), Some("joined"));
        assert_eq!(heard.0.borrow().last().unwrap()["reason"], "room-ended");
    }

    #[tokio::test]
    async fn a_welcome_that_names_the_page_as_host_ends_the_visit() {
        let host = endpoint(&[ALPN]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = async {
            match enter(session, local_addr(&host), Door::Link(ON_KEY), pending()).await {
                Ok(welcomed) => {
                    welcomed.run().await;
                    None
                }
                Err(reason) => Some(reason),
            }
        };
        let hosting = async {
            let (conn, mut send, _recv, version) = hello(&host).await;
            let mut state = two();
            state.host = MemberIdx(1);
            let you = MemberIdx(1);
            say(&mut send, &HostMsg::Welcome { you, state }, version).await;
            // A host that then goes: the page must not search a room it "hosts".
            n0_future::time::sleep(Duration::from_millis(300)).await;
            conn.close(0u32.into(), b"gone");
        };
        let (reason, ()) = within(async { tokio::join!(entering, hosting) }).await;
        assert_eq!(reason, Some(Reason::Lost));
        assert_eq!(names(&heard), ["ended"]);
    }

    #[tokio::test]
    async fn a_state_that_names_the_page_as_host_ends_the_visit() {
        let host = endpoint(&[ALPN]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = async {
            let welcomed = enter(session, local_addr(&host), Door::Link(ON_KEY), pending()).await;
            welcomed.unwrap().run().await;
        };
        let hosting = async {
            let (conn, mut send, _recv, version) = hello(&host).await;
            let mut state = two();
            let you = MemberIdx(1);
            let welcome = HostMsg::Welcome {
                you,
                state: state.clone(),
            };
            say(&mut send, &welcome, version).await;
            state.host = you;
            say(&mut send, &HostMsg::State(state), version).await;
            conn.closed().await
        };
        within(async { tokio::join!(entering, hosting) }).await;
        assert_eq!(names(&heard), ["joined", "room", "ended"]);
        assert_eq!(heard.0.borrow().last().unwrap()["reason"], "lost");
    }

    #[tokio::test]
    async fn leaving_while_knocking_closes_as_a_leave() {
        let host = endpoint(&[ALPN]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
        let cancelled = async {
            let _ = cancelled.await;
        };
        let entering = enter(session, local_addr(&host), Door::Link(ON_KEY), cancelled);
        let hosting = async {
            let (conn, mut send, _recv, version) = hello(&host).await;
            say(&mut send, &HostMsg::Knocking, version).await;
            while heard.0.borrow().is_empty() {
                n0_future::time::sleep(Duration::from_millis(10)).await;
            }
            cancel.send(()).unwrap();
            conn.closed().await
        };
        let (entered, closed) = within(async { tokio::join!(entering, hosting) }).await;
        assert!(matches!(entered, Err(Reason::Left)));
        let ConnectionError::ApplicationClosed(c) = closed else {
            panic!("{closed:?}");
        };
        assert_eq!(c.error_code, CLOSE_LEFT.into());
        assert_eq!(names(&heard), ["knocking", "ended"]);
    }

    /// A `/30` host that leaves with no app member left names the page, which it cannot know only
    /// listens, and closes with `CLOSE_MOVED`.
    #[tokio::test]
    async fn an_older_host_that_hands_the_page_the_room_ends_it() {
        let host = endpoint(&[ALPN_30]).await;
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let entering = async {
            let addr = local_addr(&host);
            let me_as = session.me_as.clone();
            let oldest = Version::V20;
            let dialed = dial(
                &session.endpoint,
                addr,
                ON_KEY,
                me_as,
                oldest,
                CONNECT_TIMEOUT,
                || {},
            );
            let link = dialed.await.unwrap();
            *session.control.conn() = Some(link.conn.clone());
            session.follow(link).await
        };
        let hosting = async {
            let (conn, mut send, _recv, version) = hello(&host).await;
            let mut state = two();
            let you = MemberIdx(1);
            let welcome = HostMsg::Welcome {
                you,
                state: state.clone(),
            };
            say(&mut send, &welcome, version).await;
            state.host = you;
            state.term += 1;
            say(&mut send, &HostMsg::State(state), version).await;
            n0_future::time::sleep(Duration::from_millis(300)).await;
            conn.close(CLOSE_MOVED.into(), &[you.0]);
            conn.closed().await
        };
        let (reason, _) = within(async { tokio::join!(entering, hosting) }).await;
        assert_eq!(reason, Reason::RoomEnded);
    }

    /// A `/30` member hosts for the page a turn sooner when its own dial is answered.
    #[tokio::test]
    async fn a_searching_page_tells_a_member_that_it_does_not_host() {
        let heard = Heard::default();
        let session = dialing(&heard).await;
        let ann = endpoint(&[]).await;
        let mut trusted = RoomState::default();
        for (key, name) in [
            (PeerId([9; 32]), "host"),
            (PeerId(*ann.id().as_bytes()), "ann"),
            (PeerId(*session.endpoint.id().as_bytes()), "web"),
        ] {
            add_member(&mut trusted, key, name.into(), PeerAddr::default()).unwrap();
        }
        let dialing = async {
            let conn = ann.connect(local_addr(&session.endpoint), ALPN_30).await;
            let conn = conn.unwrap();
            let (mut send, mut recv) = conn.open_bi().await.unwrap();
            let hello = GuestMsg::Hello {
                invite: ON_KEY,
                name: "ann".into(),
                addr: PeerAddr::default(),
                avatar: Avatar::default(),
                listen_only: false,
                pass: None,
            };
            write(&mut send, &hello, Version::V30).await.unwrap();
            let mut dec = FrameDecoder::<HostMsg>::speaking(Version::V30);
            read(&mut recv, &mut dec).await
        };
        let answer = within(async {
            tokio::select! {
                answer = dialing => answer,
                _ = session.search(&trusted, MemberIdx(2), false) => panic!("the search ended"),
            }
        })
        .await;
        assert_eq!(answer, Ok(Some(HostMsg::Rejected(Reject::NotHosting))));
    }

    #[test]
    fn a_ticket_whose_relay_is_not_listed_fails_before_any_connection() {
        let host = SecretKey::from_bytes(&[5; 32]).public();
        let relay: RelayUrl = "https://evil.example.net/".parse().unwrap();
        let ticket = RoomTicket {
            addr: EndpointAddr::new(host).with_relay_url(relay),
            invite: InviteToken([9; 16]),
        };
        let listed = ["https://relay.example.net/".to_owned()];
        let (reason, events) = refused_at_once(&ticket.to_string(), &listed);
        assert_eq!(reason, Reason::Relay { again: false });
        assert_eq!(
            events,
            [serde_json::json!({ "type": "ended", "reason": "relay", "again": false })]
        );
    }

    #[test]
    fn a_bad_ticket_ends_without_quoting_it() {
        let (reason, _) = refused_at_once("mosh2secretjunk", &[]);
        assert_eq!(
            reason,
            Reason::refused("That is not a valid AudioMosh invite.", false)
        );
    }
}

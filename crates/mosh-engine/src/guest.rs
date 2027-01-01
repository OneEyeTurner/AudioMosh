//! Guest side: connect, handshake, and the task that keeps the local view in sync.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream, TransportErrorCode};
use iroh::{Endpoint, EndpointAddr, EndpointId};
use mosh_core::busy::{Menu, RESTATE_MS};
use mosh_core::chatter::{Feeling, Said, Say, feeling_of};
use mosh_core::ids::{MemberIdx, PeerId, StreamKey};
use mosh_core::invite::{InviteToken, KNOCK_TIMEOUT_MS};
use mosh_core::love::Loves;
use mosh_core::migrate::Answer;
use mosh_core::playing::{self, Playing, Shown};
use mosh_core::progress::Progress;
use mosh_core::room::{Profile, Reject, RoomState, accept_turns};
use mosh_core::shot::{Shot, Target};
use mosh_core::turns::TurnsAt;
use mosh_core::wire::{
    CLOSE_KICKED, CLOSE_LEFT, CLOSE_MOVED, CLOSE_PROTOCOL, CLOSE_REPLACED, CLOSE_ROOM_ENDED,
    CLOSE_UNKNOWN_INVITE, DATAGRAM_HEADER_LEN, FrameDecoder, GuestMsg, HostMsg, NO_ALPN,
    ProfileJoinCode, Version, parse_datagram,
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::looks;
use crate::room::{Press, Shared};
use crate::{
    AtWork, AudioIn, Bubble, Delays, LooksTable, Progresses, RoomEvent, RoomTicket, Timed,
    parse_join_code, turns_clock_ms,
};

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a knocking guest waits for the host: the host's own knock timeout, and a margin so
/// that the host's `KnockTimeout` arrives first.
pub(crate) const KNOCK_WAIT: Duration = Duration::from_millis(KNOCK_TIMEOUT_MS + 10_000);
/// How long a guest whose control stream ended waits to learn the host's close code.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// How long a member whose host hands off waits for the turns the old host writes right behind the
/// moved state.
const TURNS_AFTER_MOVE: Duration = Duration::from_millis(500);
const BYE_TIMEOUT: Duration = Duration::from_secs(1);
/// A host closed the control stream without a close code that says why.
const CLOSED: &str = "The host closed the connection.";

pub(crate) struct Connected {
    pub conn: Connection,
    pub me: MemberIdx,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<HostMsg>,
    pub state: RoomState,
    /// The protocol the connection negotiated.
    pub version: Version,
}

/// Joins the room a ticket names. If the host puts us in its waiting list, `knocking` hears of
/// it, and the wait grows to [`KNOCK_WAIT`].
pub(crate) async fn connect(
    endpoint: &Endpoint,
    ticket: &RoomTicket,
    me: Profile,
    knocking: Option<oneshot::Sender<()>>,
) -> Result<Connected> {
    let addr = ticket.addr.clone();
    dial(endpoint, addr, ticket.invite, me, CONNECT_TIMEOUT, knocking).await
}

/// Joins the host at `addr`: connect within `connect_timeout`, send `Hello`, and wait for the
/// host's answer. The caller checks a Welcome from a new host against its trusted state.
pub(crate) async fn dial(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    invite: InviteToken,
    me: Profile,
    connect_timeout: Duration,
    mut knocking: Option<oneshot::Sender<()>>,
) -> Result<Connected> {
    let connecting = crate::net::connect(endpoint, addr);
    let conn = match tokio::time::timeout(connect_timeout, connecting)
        .await
        .context("timed out connecting to the host")?
    {
        Ok(conn) => conn,
        Err(e) if other_version(&e) => return Err(OtherVersion.into()),
        Err(e) => return Err(anyhow::Error::new(e).context("could not connect to the host")),
    };
    let version = crate::net::version(&conn);
    let mut leave = LeaveOnDrop(Some(conn.clone()));
    // Taken once the connection is up, so a freshly bound endpoint has found its home relay.
    let hint = crate::addr::own_hint(endpoint);
    let mut deadline = Instant::now() + WELCOME_TIMEOUT;
    let opened = tokio::time::timeout_at(deadline, async {
        let (mut send, recv) = conn.open_bi().await?;
        let hello = GuestMsg::Hello {
            invite,
            name: me.name,
            addr: hint,
            avatar: me.avatar,
            listen_only: me.listen_only,
            pass: me.pass,
        };
        write_msg(&mut send, &hello, version).await?;
        anyhow::Ok((send, recv))
    })
    .await;
    let (send, mut recv) = match opened {
        Ok(Ok(streams)) => streams,
        Ok(Err(e)) => return Err(why_closed(&conn).await.unwrap_or(e)),
        Err(_) => bail!("timed out waiting for the host to welcome us"),
    };
    let mut dec = FrameDecoder::<HostMsg>::speaking(version);
    let mut knocked = false;
    loop {
        let Ok(msg) = tokio::time::timeout_at(deadline, read_msg(&mut recv, &mut dec)).await else {
            if knocked {
                bail!("The host did not answer. Try again.");
            }
            bail!("timed out waiting for the host to welcome us");
        };
        match msg {
            Ok(Some(HostMsg::Welcome { you, state })) if state.members.contains_key(&you) => {
                leave.0 = None;
                return Ok(Connected {
                    conn,
                    me: you,
                    send,
                    recv,
                    dec,
                    state,
                    version,
                });
            }
            Ok(Some(HostMsg::Rejected(r))) => {
                return Err(anyhow::Error::new(r).context("host refused the join"));
            }
            Ok(Some(HostMsg::Knocking)) if !knocked => {
                knocked = true;
                deadline = Instant::now() + KNOCK_WAIT;
                if let Some(tx) = knocking.take() {
                    let _ = tx.send(());
                }
            }
            Ok(Some(_)) => bail!("host sent an unexpected message while we joined"),
            Ok(None) => {
                return Err(why_closed(&conn)
                    .await
                    .unwrap_or_else(|| anyhow!("host closed the connection")));
            }
            Err(e) => return Err(why_closed(&conn).await.unwrap_or(e)),
        }
    }
}

/// Closes a join's connection as a leave when the join fails or is dropped. The host may have
/// let the guest in already, and any other close would keep it in the room as away.
struct LeaveOnDrop(Option<Connection>);

impl Drop for LeaveOnDrop {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            conn.close(CLOSE_LEFT.into(), b"left");
        }
    }
}

/// What a join that the host closed tells the person, from the host's close code. A joiner
/// with no room state has nowhere to follow a host that handed off.
async fn why_closed(conn: &Connection) -> Option<anyhow::Error> {
    let _ = tokio::time::timeout(CLOSE_WAIT, conn.closed()).await;
    let Some(ConnectionError::ApplicationClosed(c)) = conn.close_reason() else {
        return None;
    };
    let code = c.error_code;
    let text = if code == CLOSE_UNKNOWN_INVITE.into() {
        "The host did not accept this invite. The room may have closed, or the link was cut short. Ask for a new link."
    } else if code == CLOSE_MOVED.into() {
        MOVED_BEFORE_WELCOME
    } else if code == CLOSE_ROOM_ENDED.into() {
        "The room closed."
    } else if code == CLOSE_REPLACED.into() {
        "Another join from this device took over."
    } else {
        return None;
    };
    Some(anyhow::Error::new(HostClosed {
        code: code.into_inner() as u32,
        text,
    }))
}

/// A host closed a join before its Welcome, with one of the codes that tell the person why.
#[derive(Debug, thiserror::Error)]
#[error("{text}")]
pub(crate) struct HostClosed {
    pub code: u32,
    text: &'static str,
}

#[cfg(test)]
impl HostClosed {
    pub(crate) fn with_code(code: u32) -> HostClosed {
        HostClosed {
            code,
            text: "closed",
        }
    }
}

/// Whether the host closed a join on this device's key without a word, as it closes one with no
/// invite that it will not take. A friend's walk-in it turns away ends so.
pub fn turned_away(e: &anyhow::Error) -> bool {
    e.downcast_ref::<HostClosed>()
        .is_some_and(|c| c.code == CLOSE_UNKNOWN_INVITE)
}

/// Whether a join failed because the host runs another version of AudioMosh.
pub fn runs_another_version(e: &anyhow::Error) -> bool {
    e.downcast_ref::<OtherVersion>().is_some()
}

/// The host speaks another ALPN, so another version of AudioMosh.
#[derive(Debug, thiserror::Error)]
#[error("the host runs another version of AudioMosh")]
pub(crate) struct OtherVersion;

pub(crate) const MOVED_BEFORE_WELCOME: &str = "The host changed. Ask for a new link.";

/// The member a host that handed off named in its close, if it closed with `CLOSE_MOVED`.
fn moved_to(conn: &Connection) -> Option<MemberIdx> {
    match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_MOVED.into() => {
            match c.reason[..] {
                [idx] => Some(MemberIdx(idx)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// What a failed dial in a search came to. A member that is a guest refuses the connection, and a
/// searcher answers `NotHosting`.
pub(crate) fn answer_of(e: &anyhow::Error) -> Answer {
    let refused = e.chain().any(|e| {
        matches!(
            e.downcast_ref::<ConnectionError>(),
            Some(ConnectionError::ConnectionClosed(c))
                if c.error_code == TransportErrorCode::CONNECTION_REFUSED
        )
    });
    if refused {
        Answer::Refused
    } else if e.downcast_ref::<Reject>() == Some(&Reject::NotHosting) {
        Answer::NotHosting
    } else {
        Answer::Failed
    }
}

fn other_version(e: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(e), |e| e.source()).any(|e| {
        matches!(
            e.downcast_ref::<ConnectionError>(),
            Some(ConnectionError::ConnectionClosed(c))
                if c.error_code == TransportErrorCode::crypto(NO_ALPN)
        )
    })
}

/// Forwards host datagrams to `audio` until the connection closes. Drops when the consumer lags.
pub(crate) async fn datagram_reader(conn: Connection, audio: mpsc::Sender<AudioIn>) {
    while let Ok(dg) = conn.read_datagram().await {
        let Ok((h, _)) = parse_datagram(&dg) else {
            continue;
        };
        let audio_in = AudioIn {
            stream: StreamKey {
                member: h.member,
                source: h.source,
            },
            seq: h.seq,
            payload: dg.slice(DATAGRAM_HEADER_LEN..),
        };
        let _ = audio.try_send(audio_in);
    }
}

/// How a guest's time with one host ended.
pub(crate) enum GuestEnd {
    /// Left, kicked, or the room ended. The task already sent the event.
    Done,
    /// The host handed the room to `to`. `trusted` is the last state it sent, `from` its name,
    /// and `old_host` its key, which a hand-off removes from the state.
    Moved {
        trusted: RoomState,
        to: MemberIdx,
        from: String,
        old_host: Option<PeerId>,
    },
    /// The connection failed without a word from the host: search for the room.
    Lost { trusted: RoomState, from: String },
}

pub(crate) struct Task<'a> {
    pub c: Connected,
    pub endpoint: &'a Endpoint,
    pub state_tx: &'a watch::Sender<RoomState>,
    pub playing_tx: &'a watch::Sender<Shown>,
    pub progress_tx: &'a watch::Sender<Progresses>,
    pub bubbles_tx: &'a broadcast::Sender<Bubble>,
    pub looks_tx: &'a watch::Sender<LooksTable>,
    pub shots_tx: &'a broadcast::Sender<Shot>,
    pub at_work_tx: &'a watch::Sender<AtWork>,
    pub delays_tx: &'a watch::Sender<Delays>,
    pub profile_join_tx: &'a watch::Sender<Option<ProfileJoinCode>>,
    pub member_invite_tx: &'a watch::Sender<Option<ProfileJoinCode>>,
    /// For the menu this member works in, which the task says again every `RESTATE_MS`.
    pub shared: &'a Shared,
    pub cmd_rx: mpsc::Receiver<GuestMsg>,
    pub events: &'a mpsc::Sender<RoomEvent>,
    pub presses: &'a mpsc::Sender<Press>,
    /// Who loved my plays, so a host cannot show one love twice: the driver's, so that a love a
    /// host says again after a reconnect or a host change shows nothing a second time.
    pub heard: &'a mut Loves,
}

impl Task<'_> {
    pub async fn run(self, stop: &mut oneshot::Receiver<()>) -> GuestEnd {
        let Task {
            c,
            endpoint,
            state_tx,
            playing_tx,
            progress_tx,
            bubbles_tx,
            looks_tx,
            shots_tx,
            at_work_tx,
            delays_tx,
            profile_join_tx,
            member_invite_tx,
            shared,
            mut cmd_rx,
            events,
            presses,
            heard,
        } = self;
        let Connected {
            conn,
            me,
            mut send,
            mut recv,
            mut dec,
            version,
            ..
        } = c;
        // The looks carried over from the last host, by key, and this host's last table.
        let mut carried = looks::carry(&state_tx.borrow(), &looks_tx.borrow());
        let mut hosted = LooksTable::new();
        // The host forgets a menu nobody restates. The first restate comes a period after the
        // one the driver queued with the link.
        let every = Duration::from_millis(RESTATE_MS);
        let mut restate = tokio::time::interval_at(Instant::now() + every, every);
        let end = loop {
            tokio::select! {
                // Writes stay bounded by `stop`, so a host that withholds stream credit cannot
                // keep this task and its endpoint alive after `leave`.
                _ = &mut *stop => {
                    let _ = tokio::time::timeout(BYE_TIMEOUT, async {
                        let _ = write_msg(&mut send, &GuestMsg::Bye, version).await;
                        finish_flush(&mut send).await;
                    })
                    .await;
                    break None;
                }
                cmd = cmd_rx.recv() => {
                    let Some(msg) = cmd else { break None };
                    tokio::select! {
                        written = write_msg(&mut send, &msg, version) => if let Err(e) = written {
                            break Some(lost(&conn, state_tx, e));
                        },
                        _ = &mut *stop => break None,
                    }
                }
                _ = restate.tick() => {
                    let Some(menu) = shared.busy() else { continue };
                    let msg = GuestMsg::Busy(Some(menu.to_byte()));
                    tokio::select! {
                        written = write_msg(&mut send, &msg, version) => if let Err(e) = written {
                            break Some(lost(&conn, state_tx, e));
                        },
                        _ = &mut *stop => break None,
                    }
                }
                // A guest serves nothing of the room, so a dial from another member is refused
                // at once. With a friend link it answers friends, and nobody else.
                Some(incoming) = endpoint.accept() => crate::friend::answer_or_refuse(endpoint, incoming),
                msg = read_msg(&mut recv, &mut dec) => match msg {
                    Ok(Some(HostMsg::State(mut s))) => {
                        // A host that took the room back after a failed transfer sends a
                        // higher term under the same host: an update, not a move.
                        let (moved, turns_follow) = {
                            let old = state_tx.borrow();
                            s.keep_turns_of(&old, turns_clock_ms());
                            let lost = old.members.keys().any(|i| !s.members.contains_key(i));
                            (
                                (s.host != old.host).then(|| (host_name(&old), host_key(&old))),
                                s.host != old.host && lost && s.turns.is_some() && version >= Version::V27,
                            )
                        };
                        // The old host writes this state's turns right behind it, and they are
                        // its own, which know each member's build: the new host starts the turn
                        // they name, and the others show it until they rejoin.
                        if turns_follow
                            && let Some(turns) = turns_after_move(read_msg(&mut recv, &mut dec)).await
                        {
                            accept_turns(&mut s, turns, turns_clock_ms());
                        }
                        let to = s.host;
                        state_tx.send_replace(s.clone());
                        // A share the state no longer lists shows nothing.
                        playing_tx.send_if_modified(|shown| {
                            let before = shown.len();
                            shown.retain(|k, _| s.is_published(*k));
                            shown.len() != before
                        });
                        progress_tx.send_if_modified(|shown| {
                            let before = shown.len();
                            shown.retain(|k, _| s.is_published(*k));
                            shown.len() != before
                        });
                        // A carried entry goes with its member, which no table of this host says.
                        if !carried.is_empty() {
                            show_looks(looks_tx, looks::shown(&s, &hosted, &mut carried));
                        }
                        if let Some((from, old_host)) = moved {
                            // Closing tells the old host that the hand-off was read.
                            conn.close(0u32.into(), b"moved");
                            return GuestEnd::Moved { trusted: s, to, from, old_host };
                        }
                    }
                    Ok(Some(HostMsg::Playing(key, song))) => {
                        show(playing_tx, &state_tx.borrow(), key, song);
                    }
                    Ok(Some(HostMsg::Loved { by, play })) => {
                        let state = state_tx.borrow();
                        let shown = playing_tx.borrow();
                        if let Some(l) = heard.heard(&state, &shown, me, by, play) {
                            let _ = events.try_send(RoomEvent::Loved { name: l.name, title: l.title });
                        }
                    }
                    // Nobody may be listening, which is fine: a bubble is of the moment.
                    Ok(Some(HostMsg::Said(said))) => {
                        let feeling = feeling_of(&said.say, Feeling::Plain);
                        let _ = bubbles_tx.send(Bubble { said, feeling });
                    }
                    Ok(Some(HostMsg::SaidFelt { id, from, words, feeling })) => {
                        let said = Said { id, from, say: Say::Typed(words) };
                        let _ = bubbles_tx.send(Bubble { said, feeling });
                    }
                    // The whole table: what the host shows replaces what this member showed, but for
                    // the looks carried over for a member it does not list yet.
                    Ok(Some(HostMsg::Looks(table))) => {
                        hosted = table.into_iter().collect();
                        let table = looks::shown(&state_tx.borrow(), &hosted, &mut carried);
                        show_looks(looks_tx, table);
                    }
                    // A target this build does not know is a newer host's: skipped.
                    Ok(Some(HostMsg::Shot { from, aim })) => {
                        if let Some(target) = Target::parse(aim) {
                            let _ = shots_tx.send(Shot { from, target });
                        }
                    }
                    Ok(Some(HostMsg::Busy(at_work))) => {
                        show_at_work(at_work_tx, at_work);
                    }
                    Ok(Some(HostMsg::Delays(table))) => {
                        delays_tx.send_if_modified(|d| {
                            let changed = *d != table;
                            *d = table;
                            changed
                        });
                    }
                    Ok(Some(HostMsg::ProfileJoin(code))) => {
                        show_code(profile_join_tx, code, conn.remote_id());
                    }
                    Ok(Some(HostMsg::MemberInvite(code))) => {
                        show_code(member_invite_tx, code, conn.remote_id());
                    }
                    Ok(Some(HostMsg::Progress(key, progress))) => {
                        show_progress(progress_tx, &state_tx.borrow(), key, progress);
                    }
                    Ok(Some(HostMsg::Turns(turns))) => {
                        state_tx.send_if_modified(|s| accept_turns(s, turns, turns_clock_ms()));
                    }
                    Ok(Some(HostMsg::Rejected(r))) => { let _ = events.try_send(RoomEvent::Rejected(r)); }
                    // Full, it is dropped, and the host answers `NoAnswer` when it gives up.
                    Ok(Some(HostMsg::Press { id, from, source, action })) => {
                        let received = std::time::Instant::now();
                        let _ = presses.try_send(Press { id, from, source, action, received });
                    }
                    Ok(Some(HostMsg::Answer { key, action, result })) => {
                        let _ = events.try_send(RoomEvent::Pressed { key, action, result });
                    }
                    Ok(Some(HostMsg::Kicked)) => break Some(Lost::Event(RoomEvent::Kicked)),
                    Ok(Some(HostMsg::Ended)) => break Some(Lost::Event(RoomEvent::Ended)),
                    Ok(Some(HostMsg::Welcome { .. })) => break Some(Lost::Event(RoomEvent::Disconnected("host sent a second Welcome".into()))),
                    Ok(Some(HostMsg::Knocking)) => break Some(Lost::Event(RoomEvent::Disconnected("host sent Knocking after its Welcome".into()))),
                    Ok(Some(HostMsg::Claim { .. })) => break Some(Lost::Event(RoomEvent::Disconnected("host sent an unexpected message".into()))),
                    Ok(None) => {
                        // Only a host that removed us ends the stream. Its close says why.
                        let _ = tokio::time::timeout(BYE_TIMEOUT, conn.closed()).await;
                        break Some(match lost(&conn, state_tx, CLOSED) {
                            Lost::End(end) if matches!(*end, GuestEnd::Lost { .. }) => {
                                Lost::Event(RoomEvent::Disconnected(CLOSED.into()))
                            }
                            end => end,
                        });
                    }
                    Err(e) => break Some(lost(&conn, state_tx, e)),
                },
            }
        };
        match end {
            // Left: the code tells the host even when this close overtakes the Bye.
            None => conn.close(CLOSE_LEFT.into(), b"left"),
            Some(_) => conn.close(0u32.into(), b"bye"),
        }
        match end {
            None => GuestEnd::Done,
            Some(Lost::End(end)) => *end,
            Some(Lost::Event(ev)) => {
                let _ = events.send(ev).await;
                GuestEnd::Done
            }
        }
    }
}

/// The join code a host sent, written again from what it parses to, or `None` unless it names
/// `host`, the key the connection proved. The host writes the room state, so the state is no
/// proof: a host could make its members, and their profiles, send people to another computer.
fn own_code(code: &ProfileJoinCode, host: EndpointId) -> Option<ProfileJoinCode> {
    let ticket = parse_join_code(code.as_str()).ok()?;
    if ticket.addr.id != host {
        return None;
    }
    ProfileJoinCode::new(ticket.join_code()).ok()
}

/// Shows the join code the host sent when [`own_code`] believes it, and `None` otherwise.
fn show_code(
    shown: &watch::Sender<Option<ProfileJoinCode>>,
    code: Option<ProfileJoinCode>,
    host: EndpointId,
) {
    let code = code.and_then(|c| own_code(&c, host));
    shown.send_if_modified(|shown| {
        let changed = *shown != code;
        *shown = code;
        changed
    });
}

/// Records what the host says `key` plays. The host sends a share's state before its song, so a
/// song for a live share the state does not list is dropped, which keeps the record within what
/// the state allows.
fn show(shown: &watch::Sender<Shown>, state: &RoomState, key: StreamKey, song: Option<Playing>) {
    shown.send_if_modified(|m| match song {
        Some(p) if playing::may_carry(key.source) && state.is_published(key) => {
            m.insert(key, p.into());
            true
        }
        Some(_) => false,
        None => m.remove(&key).is_some(),
    });
}

/// Records how far the host says `key` has played, as of now on this machine's clock. As with
/// songs, a progress for a share the state does not list is dropped.
fn show_progress(
    shown: &watch::Sender<Progresses>,
    state: &RoomState,
    key: StreamKey,
    progress: Option<Progress>,
) {
    shown.send_if_modified(|m| match progress {
        Some(progress) if state.is_published(key) => {
            let at = std::time::Instant::now();
            m.insert(key, Timed { progress, at });
            true
        }
        Some(_) => false,
        None => m.remove(&key).is_some(),
    });
}

/// Shows `table` when it differs from the table shown.
pub(crate) fn show_looks(shown: &watch::Sender<LooksTable>, table: LooksTable) {
    shown.send_if_modified(|shown| {
        let changed = *shown != table;
        *shown = table;
        changed
    });
}

/// Records who the host says works in which menu, every member it names. The board right after a
/// Welcome can name a member who joined after the state the Welcome carried; the next state brings
/// it, and the page draws a member only once the state lists it.
fn show_at_work(shown: &watch::Sender<AtWork>, at_work: Vec<(MemberIdx, u8)>) {
    let now: AtWork = at_work
        .into_iter()
        .map(|(m, b)| (m, Menu::from_byte(b)))
        .collect();
    shown.send_if_modified(|a| {
        let changed = *a != now;
        *a = now;
        changed
    });
}

enum Lost {
    Event(RoomEvent),
    End(Box<GuestEnd>),
}

fn host_name(s: &RoomState) -> String {
    s.members
        .get(&s.host)
        .map(|m| m.name.clone())
        .unwrap_or_default()
}

pub(crate) fn host_key(s: &RoomState) -> Option<PeerId> {
    s.members.get(&s.host).map(|m| m.peer)
}

/// The turns an old host writes right behind the state that hands off the room, when they come
/// next and within [`TURNS_AFTER_MOVE`]. Otherwise the turns `keep_turns_of` stepped stand. The
/// guest reads nothing else meanwhile, so a Leave pressed then waits up to that long.
async fn turns_after_move(
    next: impl Future<Output = Result<Option<HostMsg>>>,
) -> Option<Option<TurnsAt>> {
    match tokio::time::timeout(TURNS_AFTER_MOVE, next).await {
        Ok(Ok(Some(HostMsg::Turns(turns)))) => Some(turns),
        _ => None,
    }
}

/// What a failed connection means. A host that handed off closes with `CLOSE_MOVED` and the new
/// host's index, so a guest that missed the snapshot still follows. The host closes a removed
/// guest after a grace period, and on a slow link that close can arrive before `Kicked` does, so
/// the close code decides. A host that ended the room, removed us or refused us says so with its
/// close code. Anything else, a timeout above all, means the host is gone: search.
fn lost(conn: &Connection, state: &watch::Sender<RoomState>, e: impl std::fmt::Display) -> Lost {
    let trusted = state.borrow().clone();
    if let Some(to) = moved_to(conn)
        && to != trusted.host
        && trusted.members.contains_key(&to)
    {
        let from = host_name(&trusted);
        let old_host = host_key(&trusted);
        return Lost::End(Box::new(GuestEnd::Moved {
            trusted,
            to,
            from,
            old_host,
        }));
    }
    let ended = matches!(
        conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(c)) if [
            CLOSE_UNKNOWN_INVITE,
            CLOSE_PROTOCOL,
            CLOSE_KICKED,
            CLOSE_ROOM_ENDED,
            CLOSE_REPLACED,
        ]
        .iter()
        .any(|&code| c.error_code == code.into())
    );
    if ended {
        return Lost::Event(ended_by(conn, e));
    }
    let from = host_name(&trusted);
    Lost::End(Box::new(GuestEnd::Lost { trusted, from }))
}

/// What a close with one of the codes that end the room says: kicked, the room ended for
/// everyone (its `Ended` was lost), or a refusal.
fn ended_by(conn: &Connection, e: impl std::fmt::Display) -> RoomEvent {
    match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_KICKED.into() => {
            RoomEvent::Kicked
        }
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_ROOM_ENDED.into() => {
            RoomEvent::Ended
        }
        _ => RoomEvent::Disconnected(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::{PeerAddr, SourceId};
    use mosh_core::room::{Intent, SourceInfo, SourceKind, apply, join};

    #[tokio::test]
    async fn a_new_host_takes_the_turns_written_behind_the_moved_state_or_none() {
        let next = |msg: HostMsg| async move { Ok(Some(msg)) };
        assert!(matches!(
            turns_after_move(next(HostMsg::Turns(None))).await,
            Some(None)
        ));
        assert!(
            turns_after_move(next(HostMsg::Ended)).await.is_none(),
            "another message first"
        );
        assert!(
            turns_after_move(async { Ok(None) }).await.is_none(),
            "the stream ended"
        );
        let started = Instant::now();
        assert!(
            turns_after_move(std::future::pending()).await.is_none(),
            "nothing in time"
        );
        assert!(started.elapsed() >= TURNS_AFTER_MOVE);
    }

    #[test]
    fn a_song_for_a_share_the_state_does_not_list_is_dropped() {
        let mut state = RoomState::default();
        let me = join(
            &mut state,
            PeerId([1; 32]),
            "ann".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let info = SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(
            &mut state,
            me,
            Intent::Publish(SourceId(0), info.clone()),
            0,
        )
        .unwrap();
        apply(&mut state, me, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        let song = Playing {
            title: "Song".into(),
            artist: String::new(),
            art: None,
            paused: false,
        };
        let key = |s: u8| StreamKey {
            member: me,
            source: SourceId(s),
        };
        let (tx, rx) = watch::channel(Shown::new());
        show(&tx, &state, key(3), Some(song.clone()));
        show(&tx, &state, key(255), Some(song.clone()));
        assert!(
            rx.borrow().is_empty(),
            "unlisted and queued shares carry no song"
        );
        show(&tx, &state, key(0), Some(song.clone()));
        assert_eq!(rx.borrow().get(&key(0)).map(|p| &**p), Some(&song));
        show(&tx, &state, key(0), None);
        assert!(rx.borrow().is_empty());
    }
}

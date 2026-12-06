//! Guest side: connect, handshake, and the task that keeps the local view in sync.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream, TransportErrorCode};
use iroh::{Endpoint, EndpointAddr};
use mosh_core::ids::{MemberIdx, StreamKey};
use mosh_core::room::RoomState;
use mosh_core::wire::{
    ALPN, DATAGRAM_HEADER_LEN, FrameDecoder, GuestMsg, HostMsg, RoomSecret, parse_datagram,
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::host::{CLOSE_KICKED, CLOSE_MOVED};
use crate::{AudioIn, RoomEvent, RoomTicket};

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);
const BYE_TIMEOUT: Duration = Duration::from_secs(1);
/// TLS alert 120, `no_application_protocol`: the host speaks another ALPN, so another version.
const OTHER_VERSION: u8 = 120;

pub(crate) struct Connected {
    pub conn: Connection,
    pub me: MemberIdx,
    send: SendStream,
    recv: RecvStream,
    dec: FrameDecoder<HostMsg>,
    pub state: RoomState,
}

pub(crate) async fn connect(
    endpoint: &Endpoint,
    ticket: &RoomTicket,
    name: String,
) -> Result<Connected> {
    dial(
        endpoint,
        ticket.addr.clone(),
        ticket.secret,
        name,
        CONNECT_TIMEOUT,
    )
    .await
}

/// Joins the host at `addr`: connect within `connect_timeout`, send `Hello`, and wait for the
/// first answer. The caller checks a Welcome from a new host against its trusted state.
pub(crate) async fn dial(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    secret: RoomSecret,
    name: String,
    connect_timeout: Duration,
) -> Result<Connected> {
    let connecting = endpoint.connect(addr, ALPN);
    let conn = match tokio::time::timeout(connect_timeout, connecting)
        .await
        .context("timed out connecting to the host")?
    {
        Ok(conn) => conn,
        Err(e) if other_version(&e) => bail!("the host runs another version of AudioMosh"),
        Err(e) => return Err(anyhow::Error::new(e).context("could not connect to the host")),
    };
    // Taken once the connection is up, so a freshly bound endpoint has found its home relay.
    let hint = crate::addr::own_hint(endpoint);
    let welcome = tokio::time::timeout(WELCOME_TIMEOUT, async {
        let (mut send, mut recv) = conn.open_bi().await?;
        write_msg(
            &mut send,
            &GuestMsg::Hello {
                secret,
                name,
                addr: hint,
            },
        )
        .await?;
        let mut dec = FrameDecoder::<HostMsg>::new();
        match read_msg(&mut recv, &mut dec).await? {
            Some(HostMsg::Welcome { you, state }) if state.members.contains_key(&you) => {
                Ok(Connected {
                    conn: conn.clone(),
                    me: you,
                    send,
                    recv,
                    dec,
                    state,
                })
            }
            Some(HostMsg::Rejected(r)) => {
                Err(anyhow::Error::new(r).context("host refused the join"))
            }
            Some(_) => bail!("host sent an unexpected first message"),
            None if moved_to(&conn).is_some() => bail!(MOVED_BEFORE_WELCOME),
            None => bail!("host closed the connection"),
        }
    })
    .await;
    match welcome {
        Ok(Ok(c)) => Ok(c),
        // A joiner with no room state has nowhere to follow the host to.
        Ok(Err(_)) if moved_to(&conn).is_some() => Err(anyhow!(MOVED_BEFORE_WELCOME)),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(anyhow!("timed out waiting for the host to welcome us")),
    }
}

const MOVED_BEFORE_WELCOME: &str = "the host changed, so ask for a new ticket";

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

fn other_version(e: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(e), |e| e.source()).any(|e| {
        matches!(
            e.downcast_ref::<ConnectionError>(),
            Some(ConnectionError::ConnectionClosed(c))
                if c.error_code == TransportErrorCode::crypto(OTHER_VERSION)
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
    /// Left, kicked or lost. The task already sent the event.
    Done,
    /// The host handed the room to `to`. `trusted` is the last state it sent, and `from` its
    /// name.
    Moved {
        trusted: RoomState,
        to: MemberIdx,
        from: String,
    },
}

pub(crate) struct Task<'a> {
    pub c: Connected,
    pub endpoint: &'a Endpoint,
    pub state_tx: &'a watch::Sender<RoomState>,
    pub cmd_rx: mpsc::Receiver<GuestMsg>,
    pub events: &'a mpsc::Sender<RoomEvent>,
}

impl Task<'_> {
    pub async fn run(self, stop: &mut oneshot::Receiver<()>) -> GuestEnd {
        let Task {
            c,
            endpoint,
            state_tx,
            mut cmd_rx,
            events,
        } = self;
        let Connected {
            conn,
            mut send,
            mut recv,
            mut dec,
            ..
        } = c;
        let end = loop {
            tokio::select! {
                // Writes stay bounded by `stop`, so a host that withholds stream credit cannot
                // keep this task and its endpoint alive after `leave`.
                _ = &mut *stop => {
                    let _ = tokio::time::timeout(BYE_TIMEOUT, async {
                        let _ = write_msg(&mut send, &GuestMsg::Bye).await;
                        finish_flush(&mut send).await;
                    })
                    .await;
                    break None;
                }
                cmd = cmd_rx.recv() => {
                    let Some(msg) = cmd else { break None };
                    tokio::select! {
                        written = write_msg(&mut send, &msg) => if let Err(e) = written {
                            break Some(lost(&conn, state_tx, e));
                        },
                        _ = &mut *stop => break None,
                    }
                }
                // Guests serve nothing, so a dial from another member is refused at once.
                Some(incoming) = endpoint.accept() => incoming.refuse(),
                msg = read_msg(&mut recv, &mut dec) => match msg {
                    Ok(Some(HostMsg::State(s))) => {
                        let moved = {
                            let old = state_tx.borrow();
                            (s.term != old.term || s.host != old.host).then(|| host_name(&old))
                        };
                        let to = s.host;
                        state_tx.send_replace(s.clone());
                        if let Some(from) = moved {
                            // Closing tells the old host that the hand-off was read.
                            conn.close(0u32.into(), b"moved");
                            return GuestEnd::Moved { trusted: s, to, from };
                        }
                    }
                    Ok(Some(HostMsg::Rejected(r))) => { let _ = events.try_send(RoomEvent::Rejected(r)); }
                    Ok(Some(HostMsg::Kicked)) => break Some(Lost::Event(RoomEvent::Kicked)),
                    Ok(Some(HostMsg::Welcome { .. })) => break Some(Lost::Event(RoomEvent::Disconnected("host sent a second Welcome".into()))),
                    Ok(None) => break Some(lost(&conn, state_tx, "host ended the room")),
                    Err(e) => break Some(lost(&conn, state_tx, e)),
                },
            }
        };
        conn.close(0u32.into(), b"bye");
        match end {
            None => GuestEnd::Done,
            Some(Lost::Moved(m)) => m,
            Some(Lost::Event(ev)) => {
                let _ = events.send(ev).await;
                GuestEnd::Done
            }
        }
    }
}

enum Lost {
    Event(RoomEvent),
    Moved(GuestEnd),
}

fn host_name(s: &RoomState) -> String {
    s.members
        .get(&s.host)
        .map(|m| m.name.clone())
        .unwrap_or_default()
}

/// What a failed connection means. A host that handed off closes with `CLOSE_MOVED` and the new
/// host's index, so a guest that missed the snapshot still follows. The host closes a removed
/// guest after a grace period, and on a slow link that close can arrive before `Kicked` does, so
/// the close code decides.
fn lost(conn: &Connection, state: &watch::Sender<RoomState>, e: impl std::fmt::Display) -> Lost {
    if let Some(to) = moved_to(conn) {
        let trusted = state.borrow().clone();
        if to != trusted.host && trusted.members.contains_key(&to) {
            let from = host_name(&trusted);
            return Lost::Moved(GuestEnd::Moved { trusted, to, from });
        }
    }
    Lost::Event(kicked_or(conn, e))
}

fn kicked_or(conn: &Connection, e: impl std::fmt::Display) -> RoomEvent {
    match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_KICKED.into() => {
            RoomEvent::Kicked
        }
        _ => RoomEvent::Disconnected(e.to_string()),
    }
}

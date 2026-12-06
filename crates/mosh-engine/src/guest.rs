//! Guest side: connect, handshake, and the task that keeps the local view in sync.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use iroh::Endpoint;
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream, TransportErrorCode};
use mosh_core::ids::{MemberIdx, StreamKey};
use mosh_core::room::RoomState;
use mosh_core::wire::{DATAGRAM_HEADER_LEN, FrameDecoder, GuestMsg, HostMsg, parse_datagram};
use tokio::sync::{mpsc, oneshot, watch};

use crate::ctl::{finish_flush, read_msg, write_msg};
use crate::host::CLOSE_KICKED;
use crate::{AudioIn, RoomEvent, RoomTicket};
use mosh_core::wire::ALPN;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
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
    let connecting = endpoint.connect(ticket.addr.clone(), ALPN);
    let conn = match tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .context("timed out connecting to the host")?
    {
        Ok(conn) => conn,
        Err(e) if other_version(&e) => bail!("the host runs another version of AudioMosh"),
        Err(e) => return Err(anyhow::Error::new(e).context("could not connect to the host")),
    };
    let welcome = tokio::time::timeout(WELCOME_TIMEOUT, async {
        let (mut send, mut recv) = conn.open_bi().await?;
        write_msg(
            &mut send,
            &GuestMsg::Hello {
                secret: ticket.secret,
                name,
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
            None => bail!("host closed the connection"),
        }
    })
    .await;
    match welcome {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(anyhow!("timed out waiting for the host to welcome us")),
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

pub(crate) struct Task {
    pub c: Connected,
    pub endpoint: Endpoint,
    pub state_tx: watch::Sender<RoomState>,
    pub cmd_rx: mpsc::Receiver<GuestMsg>,
    pub events: mpsc::Sender<RoomEvent>,
}

impl Task {
    pub async fn run(self, mut stop: oneshot::Receiver<()>) {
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
                _ = &mut stop => {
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
                            break Some(lost(&conn, e));
                        },
                        _ = &mut stop => break None,
                    }
                }
                // Guests serve nothing, so a dial from another member is refused at once.
                Some(incoming) = endpoint.accept() => incoming.refuse(),
                msg = read_msg(&mut recv, &mut dec) => match msg {
                    Ok(Some(HostMsg::State(s))) => { state_tx.send_replace(s); }
                    Ok(Some(HostMsg::Rejected(r))) => { let _ = events.try_send(RoomEvent::Rejected(r)); }
                    Ok(Some(HostMsg::Kicked)) => break Some(RoomEvent::Kicked),
                    Ok(Some(HostMsg::Welcome { .. })) => break Some(RoomEvent::Disconnected("host sent a second Welcome".into())),
                    Ok(None) => break Some(RoomEvent::Disconnected("host ended the room".into())),
                    Err(e) => break Some(lost(&conn, e)),
                },
            }
        };
        if let Some(ev) = end {
            let _ = events.send(ev).await;
        }
        conn.close(0u32.into(), b"bye");
        endpoint.close().await;
    }
}

/// The event for a connection that failed. The host closes a removed guest after a grace period,
/// and on a slow link that close can arrive before `Kicked` does, so the close code decides.
fn lost(conn: &Connection, e: impl std::fmt::Display) -> RoomEvent {
    match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_KICKED.into() => {
            RoomEvent::Kicked
        }
        _ => RoomEvent::Disconnected(e.to_string()),
    }
}

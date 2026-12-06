//! The `Room` handle.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bytes::Bytes;
use iroh::Endpoint;
use iroh::endpoint::Connection;
use mosh_core::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use mosh_core::room::{HOST_IDX, Intent, Reject, RoomState, join};
use mosh_core::wire::{AudioHeader, GuestMsg, MAX_SUBSCRIPTIONS, RoomSecret, encode_datagram};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::host::{Actor, HostCmd, LOCAL_SESSION};
use crate::router::{DropStats, Out, Router, Sink};
use crate::{RoomTicket, guest};

const AUDIO_QUEUE: usize = 256;
const EVENT_QUEUE: usize = 16;
const CMD_QUEUE: usize = 256;
const HOME_RELAY_WAIT: Duration = Duration::from_secs(5);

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
    Kicked,
    Disconnected(String),
}

enum Backend {
    Host {
        cmd: mpsc::UnboundedSender<HostCmd>,
        router: Arc<Router>,
    },
    Guest {
        cmd: mpsc::Sender<GuestMsg>,
        conn: Connection,
    },
}

pub struct Room {
    me: MemberIdx,
    state: watch::Receiver<RoomState>,
    // Async mutexes so one task can receive through `&Room` while other threads call `send_audio`.
    audio: tokio::sync::Mutex<mpsc::Receiver<AudioIn>>,
    events: tokio::sync::Mutex<mpsc::Receiver<RoomEvent>>,
    backend: Backend,
    /// Dropping this stops the actor, so a dropped `Room` also tears down.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Room {
    pub async fn host(endpoint: Endpoint, name: String) -> Result<(Room, RoomTicket)> {
        let mut state = RoomState::default();
        let host = PeerId(*endpoint.id().as_bytes());
        let me = join(&mut state, host, name)?;
        // The reducer grants the host's powers to this index, so the host must hold it.
        debug_assert_eq!(me, HOST_IDX);
        // A ticket without a relay only works on a LAN, so give the home relay a moment to connect.
        // A loopback-only endpoint (`Relays::Disabled`) has no relay to wait for.
        if !endpoint
            .bound_sockets()
            .iter()
            .all(|a| a.ip().is_loopback())
        {
            let _ = tokio::time::timeout(HOME_RELAY_WAIT, endpoint.online()).await;
        }
        let secret = RoomSecret(rand::random());
        let ticket = RoomTicket {
            addr: endpoint.addr(),
            secret,
        };

        let router = Arc::new(Router::new(state.clone()));
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        router.sinks.write().unwrap().insert(
            me,
            Sink {
                out: Out::Local(audio_tx),
                ctrl: None,
                subs: Default::default(),
                session: LOCAL_SESSION,
            },
        );
        let (cmd_tx, cmd_rx) = mpsc::channel(CMD_QUEUE);
        let (local_tx, local_rx) = mpsc::unbounded_channel();
        let (events_tx, events) = mpsc::channel(EVENT_QUEUE);
        let (stop, stop_rx) = oneshot::channel();
        let actor = Actor {
            endpoint,
            router: router.clone(),
            secret,
            host,
            me,
            state,
            cmd_tx,
            cmd_rx,
            local_rx,
            events: events_tx,
            started: Instant::now(),
            next_session: LOCAL_SESSION,
            intent_buckets: Default::default(),
        };
        let room = Room {
            me,
            state: router.state.subscribe(),
            audio: audio.into(),
            events: events.into(),
            backend: Backend::Host {
                cmd: local_tx,
                router,
            },
            stop: Some(stop),
            task: tokio::spawn(actor.run(stop_rx)),
        };
        Ok((room, ticket))
    }

    pub async fn join(endpoint: Endpoint, ticket: &RoomTicket, name: String) -> Result<Room> {
        let c = guest::connect(&endpoint, ticket, name).await?;
        let (state_tx, state) = watch::channel(c.state.clone());
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        let (events_tx, events) = mpsc::channel(EVENT_QUEUE);
        let (cmd, cmd_rx) = mpsc::channel(CMD_QUEUE);
        let (stop, stop_rx) = oneshot::channel();
        tokio::spawn(guest::datagram_reader(c.conn.clone(), audio_tx));
        let backend = Backend::Guest {
            cmd,
            conn: c.conn.clone(),
        };
        let me = c.me;
        let task = guest::Task {
            c,
            endpoint,
            state_tx,
            cmd_rx,
            events: events_tx,
        };
        Ok(Room {
            me,
            state,
            audio: audio.into(),
            events: events.into(),
            backend,
            stop: Some(stop),
            task: tokio::spawn(task.run(stop_rx)),
        })
    }

    pub fn me(&self) -> MemberIdx {
        self.me
    }

    pub fn state(&self) -> watch::Receiver<RoomState> {
        self.state.clone()
    }

    /// Fire and forget. A guest drops the intent when its command queue is full, and the host drops
    /// a guest's intents over their rate limit, both silently. A refusal arrives as
    /// [`RoomEvent::Rejected`].
    pub fn intent(&self, intent: Intent) {
        match &self.backend {
            Backend::Host { cmd, .. } => {
                let _ = cmd.send(HostCmd::Intent {
                    who: self.me,
                    session: LOCAL_SESSION,
                    intent,
                });
            }
            Backend::Guest { cmd, .. } => {
                let _ = cmd.try_send(GuestMsg::Intent(intent));
            }
        }
    }

    /// Replaces the set of streams the host forwards to us. Extra keys beyond the protocol limit are cut.
    /// Returns false, with nothing queued, when the command queue is full or the room has closed.
    pub fn subscribe(&self, mut keys: Vec<StreamKey>) -> bool {
        keys.truncate(MAX_SUBSCRIPTIONS);
        match &self.backend {
            Backend::Host { cmd, .. } => cmd
                .send(HostCmd::Subscribe {
                    who: self.me,
                    session: LOCAL_SESSION,
                    keys,
                })
                .is_ok(),
            Backend::Guest { cmd, .. } => cmd.try_send(GuestMsg::Subscribe(keys)).is_ok(),
        }
    }

    /// Never blocks. Drops the packet when the link or the host router refuses it.
    pub fn send_audio(&self, source: SourceId, seq: u32, payload: &[u8]) {
        match &self.backend {
            Backend::Host { router, .. } => {
                router.forward(self.me, LOCAL_SESSION, source, seq, payload)
            }
            Backend::Guest { conn, .. } => {
                // The host overwrites `member` with our real index, so any value works here.
                let header = AudioHeader {
                    member: self.me,
                    source,
                    seq,
                };
                let mut buf =
                    Vec::with_capacity(payload.len() + mosh_core::wire::DATAGRAM_HEADER_LEN);
                if encode_datagram(&header, payload, &mut buf).is_ok() {
                    let _ = conn.send_datagram(buf.into());
                }
            }
        }
    }

    /// One receiver at a time: a second concurrent call waits for the first.
    pub async fn recv_audio(&self) -> Option<AudioIn> {
        self.audio.lock().await.recv().await
    }

    pub async fn next_event(&self) -> Option<RoomEvent> {
        self.events.lock().await.recv().await
    }

    /// Host only: remove a member and close its connection.
    pub fn kick(&self, who: MemberIdx) -> Result<()> {
        match &self.backend {
            Backend::Host { cmd, .. } if who != self.me => {
                cmd.send(HostCmd::Kick(who))?;
                Ok(())
            }
            Backend::Host { .. } => bail!("the host cannot kick itself"),
            Backend::Guest { .. } => bail!("only the host can kick"),
        }
    }

    /// Packets and intents the host dropped. All zero on a guest.
    pub fn drops(&self) -> DropStats {
        match &self.backend {
            Backend::Host { router, .. } => router.drops(),
            Backend::Guest { .. } => DropStats::default(),
        }
    }

    /// Says goodbye and waits for the connection and endpoint to close.
    pub async fn leave(mut self) {
        drop(self.stop.take());
        let _ = tokio::time::timeout(Duration::from_secs(5), &mut self.task).await;
    }
}

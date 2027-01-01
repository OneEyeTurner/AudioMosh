//! Shared helpers for the integration tests.
#![allow(dead_code)]

pub mod freeze;
pub mod stalls;
pub mod wavcheck;

use std::net::Ipv4Addr;
use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, QuicTransportConfig, RecvStream, SendStream, presets};
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::invite::{InvitePolicy, InviteToken};
use mosh_core::room::{Intent, RoomState, SourceInfo, SourceKind, join};
use mosh_core::wire::{
    ALPN, ALPN_20, ALPN_21, AudioHeader, FrameDecoder, GuestMsg, HostMsg, Version, encode_datagram,
    encode_frame, encode_frame_for,
};
use mosh_engine::{Relays, Room, RoomEvent, RoomTicket, bind};

pub const WAIT: Duration = Duration::from_secs(5);

pub async fn endpoint() -> Endpoint {
    bind(SecretKey::generate(), Relays::Disabled).await.unwrap()
}

/// A loopback endpoint that grants each peer stream only `window` bytes of credit, like a peer
/// that withholds flow-control credit.
pub async fn stingy_endpoint(window: u32) -> Endpoint {
    let cfg = QuicTransportConfig::builder()
        .stream_receive_window(window.into())
        .build();
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .transport_config(cfg)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap()
}

/// A host with one open invite, as the CLI hosts.
pub async fn host() -> (Room, RoomTicket) {
    let room = Room::host(endpoint().await, "host".into()).await.unwrap();
    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    (room, ticket)
}

pub async fn guest(ticket: &RoomTicket, name: &str) -> Room {
    Room::join(endpoint().await, ticket, name.into())
        .await
        .unwrap()
}

/// The join code of a ticket for `host`.
pub fn code(host: PeerId, token: u8) -> String {
    let ticket = RoomTicket {
        invite: InviteToken([token; 16]),
        ..RoomTicket::on_key(host).unwrap()
    };
    ticket.join_code()
}

/// A device nobody knows.
pub fn stranger() -> PeerId {
    PeerId(*SecretKey::generate().public().as_bytes())
}

/// A host whose state says `named` hosts the room, which the connection's key does not. It takes
/// the one guest that dials it and gives back the stream to send that guest more.
pub async fn lying_host(ep: Endpoint, named: PeerId) -> (Connection, SendStream) {
    let conn = ep.accept().await.unwrap().accept().unwrap().await.unwrap();
    assert_eq!(conn.alpn(), ALPN);
    let (mut send, recv) = conn.accept_bi().await.unwrap();
    let mut state = RoomState::default();
    join(&mut state, named, "host".into(), PeerAddr::default()).unwrap();
    let guest = PeerId(*conn.remote_id().as_bytes());
    let you = join(&mut state, guest, "ann".into(), PeerAddr::default()).unwrap();
    assert_eq!(you, MemberIdx(1));
    let welcome = encode_frame(&HostMsg::Welcome { you, state });
    send.write_all(&welcome).await.unwrap();
    // Kept open, so the guest's `Hello` finds a reader.
    tokio::spawn(async move {
        let _keep = (ep, recv);
        std::future::pending::<()>().await
    });
    (conn, send)
}

pub fn info() -> Intent {
    Intent::Publish(
        SourceId(1),
        SourceInfo {
            label: "tone".into(),
            kind: SourceKind::System,
            remote: Default::default(),
        },
    )
}

pub fn key(member: MemberIdx, source: u8) -> StreamKey {
    StreamKey {
        member,
        source: SourceId(source),
    }
}

pub async fn wait_state(room: &Room, pred: impl FnMut(&RoomState) -> bool) -> RoomState {
    wait_within(room, WAIT, pred).await
}

/// The first state `pred` accepts, within `within`.
pub async fn wait_within(
    room: &Room,
    within: Duration,
    mut pred: impl FnMut(&RoomState) -> bool,
) -> RoomState {
    let mut rx = room.state();
    tokio::time::timeout(within, rx.wait_for(|s| pred(s)))
        .await
        .expect("state never matched")
        .unwrap()
        .clone()
}

/// The next love toast `room` shows, skipping other events, or None within `wait`.
pub async fn loved(room: &Room, wait: Duration) -> Option<(String, String)> {
    tokio::time::timeout(wait, async {
        loop {
            match room.next_event().await {
                Some(RoomEvent::Loved { name, title }) => return Some((name, title)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// A hand-rolled guest that can send forged datagrams and drop its connection abruptly.
pub struct RawGuest {
    pub conn: Connection,
    pub me: MemberIdx,
    pub state: RoomState,
    _ep: Endpoint,
    _send: iroh::endpoint::SendStream,
    _recv: RecvStream,
    dec: FrameDecoder<HostMsg>,
}

impl RawGuest {
    pub async fn join(ticket: &RoomTicket, name: &str) -> RawGuest {
        RawGuest::join_on(endpoint().await, ticket, name).await
    }

    pub async fn join_on(ep: Endpoint, ticket: &RoomTicket, name: &str) -> RawGuest {
        RawGuest::join_with(ep, ticket, name, PeerAddr::default()).await
    }

    /// Joins with `addr` as the address hint in its `Hello`.
    pub async fn join_with(
        ep: Endpoint,
        ticket: &RoomTicket,
        name: &str,
        addr: PeerAddr,
    ) -> RawGuest {
        RawGuest::join_as(ep, ticket, name, addr, Default::default()).await
    }

    /// Joins with `addr` as the address hint and `avatar` as the alien in its `Hello`.
    pub async fn join_as(
        ep: Endpoint,
        ticket: &RoomTicket,
        name: &str,
        addr: PeerAddr,
        avatar: mosh_core::avatar::Avatar,
    ) -> RawGuest {
        RawGuest::join_offering(ep, ticket, name, addr, avatar, ALPN).await
    }

    /// Joins as AudioMosh 0.4.0 does, offering only `audiomosh/20`. It still decodes every
    /// message this build knows, so a test sees any message 0.4.0 could not read.
    pub async fn join_old(ticket: &RoomTicket, name: &str) -> RawGuest {
        RawGuest::join_old_on(endpoint().await, ticket, name).await
    }

    /// Joins as AudioMosh 0.4.0 does, on `ep`, so a test can bring the same device back.
    pub async fn join_old_on(ep: Endpoint, ticket: &RoomTicket, name: &str) -> RawGuest {
        let (addr, avatar) = (PeerAddr::default(), Default::default());
        RawGuest::join_offering(ep, ticket, name, addr, avatar, ALPN_20).await
    }

    /// Joins as a build that speaks only `alpn` does. Like [`RawGuest::join_old`], it decodes
    /// every message this build knows.
    pub async fn join_speaking(ticket: &RoomTicket, name: &str, alpn: &[u8]) -> RawGuest {
        let (addr, avatar) = (PeerAddr::default(), Default::default());
        RawGuest::join_offering(endpoint().await, ticket, name, addr, avatar, alpn).await
    }

    /// Joins as a dev build before `audiomosh/27` does, offering only `audiomosh/21`. It decodes
    /// as `join_old` does.
    pub async fn join_21(ticket: &RoomTicket, name: &str) -> RawGuest {
        let (addr, avatar) = (PeerAddr::default(), Default::default());
        RawGuest::join_offering(endpoint().await, ticket, name, addr, avatar, ALPN_21).await
    }

    async fn join_offering(
        ep: Endpoint,
        ticket: &RoomTicket,
        name: &str,
        addr: PeerAddr,
        avatar: mosh_core::avatar::Avatar,
        alpn: &[u8],
    ) -> RawGuest {
        let conn = ep.connect(ticket.addr.clone(), alpn).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let hello = GuestMsg::Hello {
            invite: ticket.invite,
            name: name.into(),
            addr,
            avatar,
            listen_only: false,
            pass: None,
        };
        let version = Version::from_alpn(alpn).expect("a version this build speaks");
        let frame = encode_frame_for(&hello, version).expect("every version knows Hello");
        send.write_all(&frame).await.unwrap();
        let mut dec = FrameDecoder::<HostMsg>::speaking(version);
        let mut buf = [0u8; 4096];
        loop {
            if let Some(msg) = dec.next_msg().unwrap() {
                let HostMsg::Welcome { you, state } = msg else {
                    panic!("not a welcome")
                };
                return RawGuest {
                    conn,
                    me: you,
                    state,
                    _ep: ep,
                    _send: send,
                    _recv: recv,
                    dec,
                };
            }
            let n = recv
                .read(&mut buf)
                .await
                .unwrap()
                .expect("closed before welcome");
            dec.push(&buf[..n]);
        }
    }

    /// The next message on the control stream, or `None` once the stream or connection ends.
    pub async fn next_msg(&mut self) -> Option<HostMsg> {
        let mut buf = [0u8; 4096];
        loop {
            if let Some(msg) = self.dec.next_msg().ok()? {
                return Some(msg);
            }
            let n = self._recv.read(&mut buf).await.ok()??;
            self.dec.push(&buf[..n]);
        }
    }

    pub async fn send_msg(&mut self, msg: &GuestMsg) {
        assert!(
            self.try_send(&encode_frame(msg)).await,
            "control stream write failed"
        );
    }

    /// Writes raw bytes to the control stream. False once the host has closed it.
    pub async fn try_send(&mut self, bytes: &[u8]) -> bool {
        self._send.write_all(bytes).await.is_ok()
    }

    pub fn send_raw_audio(&self, claimed: MemberIdx, source: u8, seq: u32, payload: &[u8]) {
        let header = AudioHeader {
            member: claimed,
            source: SourceId(source),
            seq,
        };
        let mut buf = Vec::new();
        encode_datagram(&header, payload, &mut buf).unwrap();
        self.conn.send_datagram(Bytes::from(buf)).unwrap();
    }
}

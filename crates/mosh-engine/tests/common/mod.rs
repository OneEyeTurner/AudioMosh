//! Shared helpers for the integration tests.
#![allow(dead_code)]

pub mod wavcheck;

use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream};
use iroh::{Endpoint, SecretKey};
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::room::{Intent, RoomState, SourceInfo, SourceKind};
use mosh_core::wire::{
    ALPN, AudioHeader, FrameDecoder, GuestMsg, HostMsg, encode_datagram, encode_frame,
};
use mosh_engine::{Relays, Room, RoomTicket, bind};

pub const WAIT: Duration = Duration::from_secs(5);

pub async fn endpoint() -> Endpoint {
    bind(SecretKey::generate(), Relays::Disabled).await.unwrap()
}

pub async fn host() -> (Room, RoomTicket) {
    Room::host(endpoint().await, "host".into()).await.unwrap()
}

pub async fn guest(ticket: &RoomTicket, name: &str) -> Room {
    Room::join(endpoint().await, ticket, name.into())
        .await
        .unwrap()
}

pub fn info() -> Intent {
    Intent::Publish(
        SourceId(1),
        SourceInfo {
            label: "tone".into(),
            kind: SourceKind::System,
        },
    )
}

pub fn key(member: MemberIdx, source: u8) -> StreamKey {
    StreamKey {
        member,
        source: SourceId(source),
    }
}

pub async fn wait_state(room: &Room, mut pred: impl FnMut(&RoomState) -> bool) -> RoomState {
    let mut rx = room.state();
    tokio::time::timeout(WAIT, rx.wait_for(|s| pred(s)))
        .await
        .expect("state never matched")
        .unwrap()
        .clone()
}

/// A hand-rolled guest that can send forged datagrams and drop its connection abruptly.
pub struct RawGuest {
    pub conn: Connection,
    pub me: MemberIdx,
    pub state: RoomState,
    _ep: Endpoint,
    _send: iroh::endpoint::SendStream,
    _recv: RecvStream,
}

impl RawGuest {
    pub async fn join(ticket: &RoomTicket, name: &str) -> RawGuest {
        let ep = endpoint().await;
        let conn = ep.connect(ticket.addr.clone(), ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let hello = GuestMsg::Hello {
            secret: ticket.secret,
            name: name.into(),
        };
        send.write_all(&encode_frame(&hello)).await.unwrap();
        let mut dec = FrameDecoder::<HostMsg>::new();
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

    pub async fn send_msg(&mut self, msg: &GuestMsg) {
        self._send.write_all(&encode_frame(msg)).await.unwrap();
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

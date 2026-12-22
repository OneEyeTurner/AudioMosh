//! A listen-only AudioMosh member for a web page. Throwaway spike code: it joins with a ticket,
//! subscribes to the stage, and hands each audio datagram's Opus frame to JavaScript, which decodes
//! and plays it. It never shares, queues or hosts.
//!
//! It reuses `mosh-core`'s wire types and the engine's own ticket parser, compiled for the browser.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use iroh::endpoint::{
    ConnectOptions, Connection, IdleTimeout, QuicTransportConfig, RecvStream, SendStream, presets,
};
use iroh::{Endpoint, RelayMap, RelayMode, RelayUrl, SecretKey};
use js_sys::{Function, Uint8Array};
use mosh_core::avatar::Avatar;
use mosh_core::ids::{PeerAddr, StreamKey};
use mosh_core::room::RoomState;
use mosh_core::wire::{
    ALPN, ALPNS, FrameDecoder, GuestMsg, HostMsg, Version, encode_frame_for, parse_datagram,
};
use wasm_bindgen::prelude::*;

#[allow(dead_code)]
#[path = "../../../crates/mosh-engine/src/ticket.rs"]
mod ticket;

/// A guest that leaves closes with this code (`mosh-engine`'s `CLOSE_LEFT`).
const CLOSE_LEFT: u32 = 7;

/// A joined room. Drop it, or call `leave`, to go.
#[wasm_bindgen]
pub struct Listener {
    conn: Connection,
    endpoint: Endpoint,
}

#[wasm_bindgen]
impl Listener {
    /// Leaves the room as a guest does: close code 7.
    pub fn leave(&self) {
        self.conn.close(CLOSE_LEFT.into(), b"left");
    }

    /// The round trip of the selected path in ms, as the host reads it for its latency table.
    pub fn rtt_ms(&self) -> f64 {
        self.conn
            .paths()
            .iter()
            .find(|p| p.is_selected())
            .map_or(f64::NAN, |p| p.rtt().as_secs_f64() * 1e3)
    }

    /// The host's id, short form, for the page's status line.
    pub fn host(&self) -> String {
        self.conn.remote_id().fmt_short().to_string()
    }

    /// The relay this page uses as its home.
    pub fn home_relay(&self) -> String {
        self.endpoint
            .addr()
            .relay_urls()
            .next()
            .map(|u| u.to_string())
            .unwrap_or_default()
    }

    /// The protocol the connection negotiated, such as `audiomosh/30`.
    pub fn alpn(&self) -> String {
        String::from_utf8_lossy(self.conn.alpn()).into_owned()
    }
}

/// Joins the room `invite` names (a bare ticket or an invite link) as `name`.
///
/// `secret` is the page's 32-byte identity. `relay` is empty for n0's public relays, or one
/// `https` relay URL to use instead. `on_frame(member, source, seq, opus)` gets every audio
/// datagram; `on_event(kind, detail)` gets `bound`, `connected`, `welcome`, `state` and `closed`.
#[wasm_bindgen]
pub async fn join(
    invite: String,
    name: String,
    secret: Vec<u8>,
    relay: String,
    on_frame: Function,
    on_event: Function,
) -> Result<Listener, JsError> {
    console_error_panic_hook::set_once();
    join_inner(invite, name, secret, relay, on_frame, on_event)
        .await
        .map_err(|e| JsError::new(&format!("{e:#}")))
}

async fn join_inner(
    invite: String,
    name: String,
    secret: Vec<u8>,
    relay: String,
    on_frame: Function,
    on_event: Function,
) -> Result<Listener> {
    let ticket = ticket::parse_invite(&invite).map_err(|e| anyhow!("{e}"))?;
    let secret: [u8; 32] = secret
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("the identity must be 32 bytes"))?;
    let event = move |kind: &str, detail: &str| {
        let _ = on_event.call2(&JsValue::NULL, &kind.into(), &detail.into());
    };

    let builder = if relay.is_empty() {
        Endpoint::builder(presets::N0)
    } else {
        let url: RelayUrl = relay.parse().context("relay URL")?;
        Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(RelayMap::from(url)))
    };
    let endpoint = builder
        .secret_key(SecretKey::from_bytes(&secret))
        .transport_config(transport())
        .bind()
        .await?;
    event("bound", "");

    let older = ALPNS.iter().filter(|a| **a != ALPN).map(|a| a.to_vec());
    let opts = ConnectOptions::new().with_additional_alpns(older.collect());
    let conn = endpoint
        .connect_with_opts(ticket.addr.clone(), ALPN, opts)
        .await?
        .await
        .context("could not connect to the host")?;
    let version = Version::from_alpn(conn.alpn()).unwrap_or(Version::V20);
    event("connected", &String::from_utf8_lossy(conn.alpn()));

    let (mut send, mut recv) = conn.open_bi().await?;
    let hint = PeerAddr {
        relay: endpoint.addr().relay_urls().next().map(|u| u.to_string()),
        direct: Vec::new(),
    };
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name,
        addr: hint,
        avatar: Avatar::default(),
    };
    write(&mut send, &hello, version).await?;

    let mut dec = FrameDecoder::<HostMsg>::speaking(version);
    let state = loop {
        match read(&mut recv, &mut dec).await? {
            Some(HostMsg::Welcome { you, state }) if state.members.contains_key(&you) => {
                break state;
            }
            Some(HostMsg::Knocking) => event("knocking", ""),
            Some(HostMsg::Rejected(r)) => bail!("the host refused the join: {r}"),
            Some(_) => bail!("the host sent an unexpected message while we joined"),
            None => bail!("the host closed the connection"),
        }
    };
    event("welcome", &stage_text(&state));

    // Audio: every datagram goes to the page as it arrives.
    let dgram_conn = conn.clone();
    wasm_bindgen_futures::spawn_local(async move {
        while let Ok(dg) = dgram_conn.read_datagram().await {
            let Ok((h, opus)) = parse_datagram(&dg) else {
                continue;
            };
            let args = js_sys::Array::of4(
                &h.member.0.into(),
                &h.source.0.into(),
                &h.seq.into(),
                &Uint8Array::from(opus),
            );
            let _ = on_frame.apply(&JsValue::NULL, &args);
        }
    });

    // Control: follow the stage, as `Listen::Stage` does, until the host closes.
    let ctl_conn = conn.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let mut subs = stage_keys(&state);
        let _ = write(&mut send, &GuestMsg::Subscribe(subs.clone()), version).await;
        loop {
            match read(&mut recv, &mut dec).await {
                Ok(Some(HostMsg::State(s))) => {
                    let keys = stage_keys(&s);
                    if keys != subs {
                        subs = keys;
                        let _ = write(&mut send, &GuestMsg::Subscribe(subs.clone()), version).await;
                    }
                    event("state", &stage_text(&s));
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        let why = ctl_conn
            .close_reason()
            .map(|r| r.to_string())
            .unwrap_or_default();
        event("closed", &why);
    });

    Ok(Listener { conn, endpoint })
}

fn stage_keys(state: &RoomState) -> Vec<StreamKey> {
    state.stage.iter().map(|seat| seat.key).collect()
}

fn stage_text(state: &RoomState) -> String {
    let names: Vec<String> = state
        .stage
        .iter()
        .map(|seat| {
            state
                .members
                .get(&seat.key.member)
                .map_or_else(|| "?".to_owned(), |m| m.name.clone())
        })
        .collect();
    format!(
        "{} members, on stage: {}",
        state.members.len(),
        if names.is_empty() {
            "nobody".to_owned()
        } else {
            names.join(", ")
        }
    )
}

async fn write(send: &mut SendStream, msg: &GuestMsg, version: Version) -> Result<()> {
    if let Some(frame) = encode_frame_for(msg, version) {
        send.write_all(&frame).await?;
    }
    Ok(())
}

async fn read(recv: &mut RecvStream, dec: &mut FrameDecoder<HostMsg>) -> Result<Option<HostMsg>> {
    let mut buf = [0u8; 8192];
    loop {
        if let Some(msg) = dec.next_msg()? {
            return Ok(Some(msg));
        }
        match recv.read(&mut buf).await? {
            Some(n) => dec.push(&buf[..n]),
            None => return Ok(None),
        }
    }
}

/// The engine's transport limits that matter to a guest: one control stream, a bounded datagram
/// buffer, and the 8 s idle timeout with keep-alives.
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(0u32.into())
        .max_concurrent_bidi_streams(1u32.into())
        .datagram_receive_buffer_size(Some(64 * 1024))
        .max_idle_timeout(Some(
            IdleTimeout::try_from(Duration::from_secs(8)).expect("8 s fits"),
        ))
        .keep_alive_interval(Duration::from_secs(2))
        .build()
}

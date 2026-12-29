//! The page's endpoint on the relays, which a visit and a round of asks share.
//!
//! A relay hands a key's packets to the newest connection of that key alone. A second endpoint
//! with the page's key would cut the first one off, so a room would fall silent for as long as the
//! second one lived.

use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::time::Duration;

use iroh::endpoint::{IdleTimeout, QuicTransportConfig, presets};
use iroh::{Endpoint, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey};
use mosh_core::wire::ALPNS;

/// The endpoint opened last, with what it was bound with.
struct Open {
    id: EndpointId,
    relays: Vec<RelayUrl>,
    endpoint: Weak<Endpoint>,
}

thread_local! {
    /// Held across a bind, so that two callers at once get one endpoint.
    static OPEN: Rc<tokio::sync::Mutex<RefCell<Option<Open>>>> = Rc::default();
}

/// A hold on an endpoint. The last one to close it closes the endpoint.
pub(crate) struct Uplink(Rc<Endpoint>);

impl Uplink {
    /// The endpoint of `secret` on `relays`: the open one, else a new one. `None` when it does not
    /// bind.
    pub(crate) async fn open(secret: SecretKey, relays: &[RelayUrl]) -> Option<Uplink> {
        let slot = OPEN.with(Rc::clone);
        let open = slot.lock().await;
        let id = secret.public();
        let shared = open
            .borrow()
            .as_ref()
            .filter(|o| o.id == id && o.relays == relays)
            .and_then(|o| o.endpoint.upgrade());
        if let Some(endpoint) = shared {
            return Some(Uplink(endpoint));
        }
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(
                relays.iter().cloned().collect::<RelayMap>(),
            ))
            .secret_key(secret)
            .alpns(ALPNS.iter().map(|a| a.to_vec()).collect())
            .transport_config(transport())
            .bind()
            .await
            .ok()?;
        let endpoint = Rc::new(endpoint);
        open.replace(Some(Open {
            id,
            relays: relays.to_vec(),
            endpoint: Rc::downgrade(&endpoint),
        }));
        Some(Uplink(endpoint))
    }

    pub(crate) async fn close(self) {
        if let Some(endpoint) = Rc::into_inner(self.0) {
            endpoint.close().await;
        }
    }
}

impl Deref for Uplink {
    type Target = Endpoint;

    fn deref(&self) -> &Endpoint {
        &self.0
    }
}

#[cfg(test)]
impl From<Endpoint> for Uplink {
    fn from(endpoint: Endpoint) -> Uplink {
        Uplink(Rc::new(endpoint))
    }
}

fn transport() -> QuicTransportConfig {
    const WINDOW: u32 = 320 * 1024;
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(0u32.into())
        .max_concurrent_bidi_streams(1u32.into())
        .stream_receive_window(WINDOW.into())
        .receive_window(WINDOW.into())
        .datagram_receive_buffer_size(Some(128 * 1024))
        .max_idle_timeout(Some(
            IdleTimeout::try_from(Duration::from_secs(8)).expect("8 s fits a QUIC idle timeout"),
        ))
        .keep_alive_interval(Duration::from_secs(1))
        .build()
}

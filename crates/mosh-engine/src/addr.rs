//! Address hints between members. iroh authenticates every endpoint by its key, so a hint only
//! tells a dialer where to look. See "Addresses" in `docs/design/host-migration.md`.

use std::str::FromStr;

use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::wire::{MAX_DIRECT_ADDRS, valid_addr};

/// An endpoint bound without relays (`Relays::Disabled`, tests on loopback) has nothing but
/// direct addresses. `bind` gives every other endpoint n0's default relays.
pub(crate) fn relay_less(endpoint: &Endpoint) -> bool {
    endpoint
        .bound_sockets()
        .iter()
        .all(|a| a.ip().is_loopback())
}

/// The relays this endpoint uses: n0's default relays, or none.
fn knows_relay(endpoint: &Endpoint, url: &RelayUrl) -> bool {
    !relay_less(endpoint) && RelayMode::Default.relay_map().contains(url)
}

/// The hint this endpoint reports in its `Hello`: its home relay, and nothing else, so members
/// never learn each other's IP addresses. Only a relay-less endpoint sends direct addresses.
pub(crate) fn own_hint(endpoint: &Endpoint) -> PeerAddr {
    let addr = endpoint.addr();
    let hint = if relay_less(endpoint) {
        PeerAddr {
            relay: None,
            direct: addr.ip_addrs().copied().take(MAX_DIRECT_ADDRS).collect(),
        }
    } else {
        PeerAddr {
            relay: addr.relay_urls().next().map(|u| u.to_string()),
            direct: Vec::new(),
        }
    };
    if valid_addr(&hint) {
        hint
    } else {
        PeerAddr::default()
    }
}

/// Where to dial the member `peer`. A relay hint counts only if this endpoint's own relay map has
/// that URL, so a member cannot send others to a server it runs. Direct hints count only on a
/// relay-less endpoint. `None` when `peer` is not a valid key.
pub(crate) fn dial_addr(
    endpoint: &Endpoint,
    peer: PeerId,
    hint: &PeerAddr,
) -> Option<EndpointAddr> {
    let id = EndpointId::from_bytes(&peer.0).ok()?;
    let relay = hint
        .relay
        .as_deref()
        .and_then(|u| RelayUrl::from_str(u).ok())
        .filter(|u| knows_relay(endpoint, u))
        .map(TransportAddr::Relay);
    let direct = relay_less(endpoint)
        .then(|| hint.direct.iter().copied().map(TransportAddr::Ip))
        .into_iter()
        .flatten();
    Some(EndpointAddr::from_parts(
        id,
        relay.into_iter().chain(direct),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Relays, bind};
    use iroh::SecretKey;

    #[tokio::test]
    async fn a_relay_less_endpoint_hints_and_dials_direct_addresses_only() {
        let ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let hint = own_hint(&ep);
        assert!(hint.relay.is_none());
        assert!(!hint.direct.is_empty());
        assert!(hint.direct.iter().all(|a| a.ip().is_loopback()));
        let peer = PeerId(*ep.id().as_bytes());
        let addr = dial_addr(&ep, peer, &hint).unwrap();
        assert_eq!(addr.id, ep.id());
        assert_eq!(addr.ip_addrs().count(), hint.direct.len());
    }

    #[tokio::test]
    async fn a_relay_outside_the_relay_map_is_never_dialed() {
        let ep = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let peer = PeerId(*SecretKey::generate().public().as_bytes());
        let hint = PeerAddr {
            relay: Some("https://relay.attacker.example".into()),
            direct: Vec::new(),
        };
        let addr = dial_addr(&ep, peer, &hint).unwrap();
        assert_eq!(addr.relay_urls().count(), 0);
        assert_eq!(addr.ip_addrs().count(), 0);
    }
}

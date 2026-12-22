//! Which relays the page may connect to. A browser reaches a peer only through a relay, and a
//! ticket or a member's address hint names one, so both are held to the page's list.

use iroh::{EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr};
use mosh_core::ids::{PeerAddr, PeerId};

/// n0's public relays, as `iroh`'s N0 preset lists them.
pub(crate) fn default_relays() -> Vec<String> {
    let urls: Vec<RelayUrl> = RelayMode::Default.relay_map().urls();
    let mut urls: Vec<String> = urls.iter().map(RelayUrl::to_string).collect();
    urls.sort();
    urls
}

/// The page's list, without what is no URL.
pub(crate) fn parse(relays: &[String]) -> Vec<RelayUrl> {
    relays.iter().filter_map(|r| r.parse().ok()).collect()
}

/// Where the page dials a ticket's host: its allowed relays alone. `None` when the ticket names
/// no relay the page allows.
pub(crate) fn ticket_addr(addr: &EndpointAddr, allowed: &[RelayUrl]) -> Option<EndpointAddr> {
    let relays: Vec<TransportAddr> = addr
        .relay_urls()
        .filter(|u| allowed.contains(u))
        .cloned()
        .map(TransportAddr::Relay)
        .collect();
    (!relays.is_empty()).then(|| EndpointAddr::from_parts(addr.id, relays))
}

/// Where the page dials the member `peer`, from its address hint. `None` when the hint names no
/// relay the page allows, or `peer` is no key.
pub(crate) fn member_addr(
    peer: PeerId,
    hint: &PeerAddr,
    allowed: &[RelayUrl],
) -> Option<EndpointAddr> {
    let id = EndpointId::from_bytes(&peer.0).ok()?;
    let relay = hint.relay.as_deref()?.parse::<RelayUrl>().ok()?;
    allowed
        .contains(&relay)
        .then(|| EndpointAddr::from_parts(id, [TransportAddr::Relay(relay)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn id() -> EndpointId {
        SecretKey::from_bytes(&[5; 32]).public()
    }

    fn url(s: &str) -> RelayUrl {
        s.parse().unwrap()
    }

    #[test]
    fn a_ticket_is_dialed_only_through_an_allowed_relay() {
        let allowed = parse(&["https://relay.example.net".into(), "not a url".into()]);
        let ip = TransportAddr::Ip("198.51.100.4:4433".parse().unwrap());
        let ours = TransportAddr::Relay(url("https://relay.example.net/"));
        let theirs = TransportAddr::Relay(url("https://evil.example.net/"));
        let both = EndpointAddr::from_parts(id(), [ip.clone(), ours.clone(), theirs.clone()]);
        assert_eq!(
            ticket_addr(&both, &allowed),
            Some(EndpointAddr::from_parts(id(), [ours])),
            "neither the other relay nor an IP address is dialed"
        );
        let other = EndpointAddr::from_parts(id(), [ip, theirs]);
        assert_eq!(ticket_addr(&other, &allowed), None);
        assert_eq!(
            ticket_addr(&EndpointAddr::from_parts(id(), []), &allowed),
            None
        );
    }

    #[test]
    fn a_member_is_dialed_only_through_an_allowed_relay() {
        let allowed = parse(&["https://relay.example.net/".into()]);
        let peer = PeerId(*id().as_bytes());
        let hint = |relay: &str| PeerAddr {
            relay: Some(relay.into()),
            direct: Vec::new(),
        };
        assert!(member_addr(peer, &hint("https://relay.example.net"), &allowed).is_some());
        assert!(member_addr(peer, &hint("https://evil.example.net/"), &allowed).is_none());
        assert!(member_addr(peer, &PeerAddr::default(), &allowed).is_none());
    }

    #[test]
    fn the_default_relays_are_https_urls() {
        let relays = default_relays();
        assert!(!relays.is_empty());
        assert!(
            relays.iter().all(|r| r.starts_with("https://")),
            "{relays:?}"
        );
        assert_eq!(parse(&relays).len(), relays.len());
    }
}

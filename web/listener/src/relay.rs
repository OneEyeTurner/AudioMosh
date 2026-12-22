//! iroh's browser build has no IP transport, so the page reaches every peer through a relay.
//!
//! The page's relays have no trailing dot: n0's URLs end in one, and Firefox drops a CSP source
//! that does, so it would block the relay. The relay signs and checks the dotless form
//! (`RelayUrl::signature_canonical`), so it accepts either.

use iroh::{EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr};
use mosh_core::ids::{PeerAddr, PeerId};

/// `url` as the page dials it. `None` for one that is no relay URL.
fn canonical(url: &RelayUrl) -> Option<RelayUrl> {
    url.signature_canonical()?.parse().ok()
}

/// n0's public relays, as `iroh`'s N0 preset lists them.
pub(crate) fn default_relays() -> Vec<String> {
    let urls: Vec<RelayUrl> = RelayMode::Default.relay_map().urls();
    let mut urls: Vec<String> = urls
        .iter()
        .filter_map(canonical)
        .map(|u| u.to_string())
        .collect();
    urls.sort();
    urls
}

/// The page's list, without what is no URL.
pub(crate) fn parse(relays: &[String]) -> Vec<RelayUrl> {
    relays
        .iter()
        .filter_map(|r| canonical(&r.parse().ok()?))
        .collect()
}

/// The allowed relay that is `url`, however `url` spells it.
fn allowed_as(url: &RelayUrl, allowed: &[RelayUrl]) -> Option<RelayUrl> {
    let url = canonical(url)?;
    allowed.iter().find(|a| **a == url).cloned()
}

/// Where the page dials a ticket's host: its allowed relays alone. `None` when the ticket names
/// no relay the page allows.
pub(crate) fn ticket_addr(addr: &EndpointAddr, allowed: &[RelayUrl]) -> Option<EndpointAddr> {
    let relays: Vec<TransportAddr> = addr
        .relay_urls()
        .filter_map(|u| allowed_as(u, allowed))
        .map(TransportAddr::Relay)
        .collect();
    (!relays.is_empty()).then(|| EndpointAddr::from_parts(addr.id, relays))
}

/// Where the page dials the member `peer`: the relay its hint names, when the page allows it,
/// else every relay it allows. A member says no relay when it joined before its endpoint had a
/// home relay. The app then finds it by key through n0's address lookup, which the page does not
/// use. `None` when `peer` is no key.
pub(crate) fn member_addr(
    peer: PeerId,
    hint: &PeerAddr,
    allowed: &[RelayUrl],
) -> Option<EndpointAddr> {
    let id = EndpointId::from_bytes(&peer.0).ok()?;
    let hinted = hint
        .relay
        .as_deref()
        .and_then(|r| allowed_as(&r.parse().ok()?, allowed));
    let relays = hinted.map_or_else(|| allowed.to_vec(), |r| vec![r]);
    Some(EndpointAddr::from_parts(
        id,
        relays.into_iter().map(TransportAddr::Relay),
    ))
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
    fn a_member_is_dialed_only_through_allowed_relays() {
        let allowed = parse(&[
            "https://one.example.net/".into(),
            "https://two.example.net/".into(),
        ]);
        let peer = PeerId(*id().as_bytes());
        let dialed = |relay: Option<&str>| {
            let hint = PeerAddr {
                relay: relay.map(str::to_owned),
                direct: Vec::new(),
            };
            let addr = member_addr(peer, &hint, &allowed).unwrap();
            addr.relay_urls().cloned().collect::<Vec<_>>()
        };
        assert_eq!(
            dialed(Some("https://two.example.net")),
            [url("https://two.example.net/")]
        );
        assert_eq!(dialed(None), allowed, "no hint");
        assert_eq!(dialed(Some("https://evil.example.net/")), allowed);
    }

    /// Firefox drops a CSP source that ends in a dot, so the page dials no relay with one.
    #[test]
    fn a_relay_named_with_a_trailing_dot_is_dialed_without_it() {
        let allowed = parse(&["https://x.example./".into()]);
        assert_eq!(allowed, [url("https://x.example/")]);
        let named = TransportAddr::Relay(url("https://x.example./"));
        let addr = ticket_addr(&EndpointAddr::from_parts(id(), [named]), &allowed).unwrap();
        assert_eq!(addr.relay_urls().cloned().collect::<Vec<_>>(), allowed);
        let hint = PeerAddr {
            relay: Some("https://x.example./".into()),
            direct: Vec::new(),
        };
        let two = parse(&["https://x.example".into(), "https://y.example".into()]);
        let addr = member_addr(PeerId(*id().as_bytes()), &hint, &two).unwrap();
        assert_eq!(addr.relay_urls().cloned().collect::<Vec<_>>(), allowed);
        assert!(default_relays().iter().all(|r| !r.ends_with("./")));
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

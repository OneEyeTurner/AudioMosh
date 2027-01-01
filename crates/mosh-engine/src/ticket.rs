//! Room tickets and invite links.
//!
//! A ticket is the host's address plus one invite token, as `mosh2` and lowercase base32. A link
//! carries a ticket: `https://audiomosh.party/join/#mosh2...` for Discord, which the page turns
//! into `audiomosh://join/mosh2...`. [`parse_invite`] takes any of the three, and the page link
//! at its first address, `https://oneeyeturner.github.io/AudioMosh/join/`, for good. A
//! ticket decides what the friend's computer dials, so its address is bounded.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use data_encoding::BASE32_NOPAD;
use iroh::{EndpointAddr, TransportAddr};
use mosh_core::friend::MemberCode;
use mosh_core::invite::InviteToken;
use thiserror::Error;

/// The longest ticket, `mosh2` included.
pub const MAX_TICKET_CHARS: usize = 1024;
const PREFIX: &str = "mosh2";
const OLD_PREFIX: &str = "mosh1";
/// Addresses a ticket may hold, of which relays.
const MAX_ADDRS: usize = 16;
const MAX_RELAYS: usize = 2;
const MAX_RELAY_CHARS: usize = 256;
/// IP addresses the host puts in its own tickets.
const MAX_HOST_IPS: usize = 12;

/// The invite page. Links put the ticket in the fragment, which browsers never send.
pub const JOIN_PAGE: &str = "https://audiomosh.party/join/";
/// The sites whose pages may carry a ticket in the fragment, as an origin and the folder a page
/// must be under. Links are written for the second. Builds through 0.5.1 wrote the first, and
/// those links stay in chat history, so it is never removed.
const SITES: [(&str, &str); 2] = [
    ("https://oneeyeturner.github.io", "/AudioMosh/"),
    ("https://audiomosh.party", "/join/"),
];
/// The deep links each app registers. AudioMosh Dev registers only the second.
pub const SCHEME: &str = "audiomosh";
pub const DEV_SCHEME: &str = "audiomosh-dev";
/// The longest wrapper around a ticket that the parser accepts, measured on top of it.
const MAX_WRAPPER_CHARS: usize = 512;
pub use mosh_core::wire::MAX_JOIN_CODE_CHARS;

#[derive(Clone)]
pub struct RoomTicket {
    pub addr: EndpointAddr,
    pub invite: InviteToken,
}

/// Why an invite does not parse. The messages quote no part of the input, which may hold a
/// token.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum InviteParseError {
    #[error(
        "This invite is from AudioMosh 0.2 or older. Ask the host to update AudioMosh and send a new link."
    )]
    OldVersion,
    #[error("That is not a valid AudioMosh invite.")]
    Invalid,
}

impl RoomTicket {
    /// A ticket for the host's own address, trimmed to fit: no link-local, unspecified,
    /// multicast or port-0 addresses, only its home relay, and IP addresses with IPv4 first, at
    /// most 12, while the ticket stays within [`MAX_TICKET_CHARS`].
    pub fn for_host(addr: &EndpointAddr, invite: InviteToken) -> RoomTicket {
        let relay = addr
            .addrs
            .iter()
            .find(|a| matches!(a, TransportAddr::Relay(_)) && addr_ok(a))
            .cloned();
        let mut ips: Vec<SocketAddr> = addr
            .ip_addrs()
            .copied()
            .filter(|ip| ip_ok(ip) && !is_link_local(ip))
            .collect();
        ips.sort_by_key(|ip| ip.is_ipv6());
        let mut ticket = RoomTicket {
            addr: EndpointAddr::from_parts(addr.id, relay),
            invite,
        };
        for ip in ips.into_iter().take(MAX_HOST_IPS) {
            let mut wider = ticket.clone();
            wider.addr.addrs.insert(TransportAddr::Ip(ip));
            if wider.to_string().len() > MAX_TICKET_CHARS {
                break;
            }
            ticket = wider;
        }
        ticket
    }

    /// What a friend with no link dials: the host's device key, no address and the token of
    /// no invite. The friend's app finds the host by its id, as with a join code, and the
    /// host's gate lets the friend in on its pass or closes without a word. `None` when `host`
    /// is no public key.
    pub fn on_key(host: mosh_core::ids::PeerId) -> Option<RoomTicket> {
        let id = iroh::EndpointId::from_bytes(&host.0).ok()?;
        Some(RoomTicket {
            addr: EndpointAddr::from_parts(id, None),
            invite: InviteToken([0; 16]),
        })
    }

    /// What a friend dials when a person asks to join a room the lobby shows: [`Self::on_key`]
    /// with the token that says so ([`ASKING`](mosh_core::invite::ASKING)). The host's gate
    /// lets the friend walk in, has them wait for the host, or closes without a word.
    pub fn asking(host: mosh_core::ids::PeerId) -> Option<RoomTicket> {
        let mut ticket = RoomTicket::on_key(host)?;
        ticket.invite = mosh_core::invite::ASKING;
        Some(ticket)
    }

    /// What a friend dials with the code a member gave them: [`RoomTicket::on_key`] of the
    /// host, with the member invite's token.
    pub fn of_member_code(code: MemberCode) -> Option<RoomTicket> {
        Some(RoomTicket {
            invite: code.token,
            ..RoomTicket::on_key(code.host)?
        })
    }

    /// The join code a host hands Discord as its join secret: this ticket with no addresses, so
    /// no IP address or relay goes to Discord, and the friend's app finds the host by its id.
    pub fn join_code(&self) -> String {
        RoomTicket {
            addr: EndpointAddr::from_parts(self.addr.id, None),
            invite: self.invite,
        }
        .to_string()
    }

    /// The link to post in Discord. `dev` makes the page open AudioMosh Dev.
    pub fn page_link(&self, dev: bool) -> String {
        let query = if dev { "?dev" } else { "" };
        format!("{JOIN_PAGE}{query}#{self}")
    }
}

impl fmt::Display for RoomTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let body = postcard::to_stdvec(&(&self.addr, &self.invite)).map_err(|_| fmt::Error)?;
        write!(f, "{PREFIX}{}", BASE32_NOPAD.encode(&body).to_lowercase())
    }
}

// The token must not reach logs, so Debug shows the host id only.
impl fmt::Debug for RoomTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoomTicket(host {})", self.addr.id.fmt_short())
    }
}

/// A bare ticket, in either case.
impl FromStr for RoomTicket {
    type Err = InviteParseError;

    fn from_str(s: &str) -> Result<Self, InviteParseError> {
        if s.len() > MAX_TICKET_CHARS {
            return Err(InviteParseError::Invalid);
        }
        if strip_prefix_ci(s, OLD_PREFIX).is_some() {
            return Err(InviteParseError::OldVersion);
        }
        let body = strip_prefix_ci(s, PREFIX).ok_or(InviteParseError::Invalid)?;
        let bytes = BASE32_NOPAD
            .decode(body.to_ascii_uppercase().as_bytes())
            .map_err(|_| InviteParseError::Invalid)?;
        let ((addr, invite), rest) =
            postcard::take_from_bytes::<(EndpointAddr, InviteToken)>(&bytes)
                .map_err(|_| InviteParseError::Invalid)?;
        if !rest.is_empty() || !addr_bounded(&addr) {
            return Err(InviteParseError::Invalid);
        }
        Ok(RoomTicket { addr, invite })
    }
}

/// Reads what a friend pasted, or what a deep link or the page handed over: a bare ticket, a
/// deep link (`audiomosh://join/<ticket>` or `audiomosh-dev://join/<ticket>`, with one optional
/// trailing `/`), or a link to a page under one of [`SITES`] with the ticket as its fragment.
/// Scheme and host compare in either case. Anything else, including another host, a port or
/// credentials in the URL, and trailing bytes, is [`InviteParseError::Invalid`].
pub fn parse_invite(input: &str) -> Result<RoomTicket, InviteParseError> {
    let s = input.trim();
    if s.len() > MAX_TICKET_CHARS + MAX_WRAPPER_CHARS {
        return Err(InviteParseError::Invalid);
    }
    for scheme in [SCHEME, DEV_SCHEME] {
        if let Some(rest) = strip_prefix_ci(s, scheme).and_then(|r| r.strip_prefix("://"))
            && let Some(ticket) = strip_prefix_ci(rest, "join/")
        {
            return ticket.strip_suffix('/').unwrap_or(ticket).parse();
        }
    }
    for (origin, folder) in SITES {
        if let Some(rest) = strip_prefix_ci(s, origin) {
            let (path, fragment) = rest.split_once('#').ok_or(InviteParseError::Invalid)?;
            // The folder's leading `/` ends the host: a longer host, a port or credentials fail.
            if !path.starts_with(folder) || !path.chars().all(|c| c.is_ascii_graphic()) {
                return Err(InviteParseError::Invalid);
            }
            return fragment.parse();
        }
    }
    s.parse()
}

/// Reads a join code that Discord handed back: a bare ticket with no addresses, in either case,
/// at most [`MAX_JOIN_CODE_CHARS`]. Nothing around it is accepted, not even spaces.
pub fn parse_join_code(code: &str) -> Result<RoomTicket, InviteParseError> {
    if code.len() > MAX_JOIN_CODE_CHARS {
        return Err(InviteParseError::Invalid);
    }
    let ticket: RoomTicket = code.parse()?;
    if !ticket.addr.addrs.is_empty() {
        return Err(InviteParseError::Invalid);
    }
    Ok(ticket)
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

fn addr_bounded(addr: &EndpointAddr) -> bool {
    addr.addrs.len() <= MAX_ADDRS
        && addr.relay_urls().count() <= MAX_RELAYS
        && addr.addrs.iter().all(addr_ok)
}

fn addr_ok(a: &TransportAddr) -> bool {
    match a {
        TransportAddr::Relay(url) => {
            url.scheme() == "https" && url.as_str().len() <= MAX_RELAY_CHARS
        }
        TransportAddr::Ip(ip) => ip_ok(ip),
        _ => false,
    }
}

fn ip_ok(ip: &SocketAddr) -> bool {
    ip.port() != 0 && !ip.ip().is_unspecified() && !ip.ip().is_multicast()
}

/// Link-local IPv6 (`fe80::/10`) never works across machines without a zone.
fn is_link_local(ip: &SocketAddr) -> bool {
    match ip.ip() {
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
        IpAddr::V4(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{RelayUrl, SecretKey};
    use proptest::prelude::*;

    fn addr(extra: impl IntoIterator<Item = TransportAddr>) -> EndpointAddr {
        let id = SecretKey::from_bytes(&[3; 32]).public();
        EndpointAddr::from_parts(id, extra)
    }
    #[test]
    fn a_ticket_on_a_key_names_the_host_and_carries_no_address_and_no_invite() {
        let host = addr([]).id;
        let ticket = RoomTicket::on_key(mosh_core::ids::PeerId(*host.as_bytes())).unwrap();
        assert_eq!(ticket.addr.id, host);
        assert_eq!(ticket.addr.addrs.len(), 0);
        assert_eq!(ticket.invite, InviteToken([0; 16]));
    }

    fn ip(s: &str) -> TransportAddr {
        TransportAddr::Ip(s.parse().unwrap())
    }
    fn relay(s: &str) -> TransportAddr {
        TransportAddr::Relay(s.parse::<RelayUrl>().unwrap())
    }
    fn ticket() -> RoomTicket {
        RoomTicket {
            addr: addr([ip("192.0.2.7:4433"), relay("https://relay.example.net./")]),
            invite: InviteToken([9; 16]),
        }
    }
    /// Encodes any address, past the bounds the parser enforces.
    fn encode(addr: &EndpointAddr) -> String {
        let body = postcard::to_stdvec(&(addr, InviteToken([1; 16]))).unwrap();
        format!("mosh2{}", BASE32_NOPAD.encode(&body).to_lowercase())
    }

    #[test]
    fn a_join_code_is_the_ticket_without_addresses_and_fits_discord() {
        let t = ticket();
        let code = t.join_code();
        assert!(code.starts_with("mosh2"));
        assert!(code.len() <= MAX_JOIN_CODE_CHARS, "{} chars", code.len());
        let back = parse_join_code(&code).unwrap();
        assert_eq!(back.addr.id, t.addr.id);
        assert!(back.addr.addrs.is_empty(), "no address goes to Discord");
        assert_eq!(back.invite, t.invite);
        let upper = parse_join_code(&code.to_uppercase()).unwrap();
        assert_eq!(upper.invite, t.invite, "either case parses");
    }

    #[test]
    fn a_join_code_with_addresses_or_anything_around_it_is_refused() {
        let code = ticket().join_code();
        let bad = [
            ticket().to_string(),
            format!("audiomosh://join/{code}"),
            format!("{JOIN_PAGE}#{code}"),
            format!(" {code}"),
            format!("{code}\n"),
            format!("{code}a"),
            format!("mosh1{}", &code[5..]),
            String::new(),
            "a".repeat(MAX_JOIN_CODE_CHARS + 1),
            format!("mosh2{}", "a".repeat(MAX_JOIN_CODE_CHARS)),
        ];
        for s in bad {
            assert!(parse_join_code(&s).is_err(), "accepted {} chars", s.len());
        }
    }

    #[test]
    fn a_ticket_round_trips_and_never_prints_its_token() {
        let t = ticket();
        let s = t.to_string();
        assert!(s.starts_with("mosh2"));
        assert_eq!(s, s.to_lowercase());
        let back: RoomTicket = s.parse().unwrap();
        assert_eq!(back.addr, t.addr);
        assert_eq!(back.invite, t.invite);
        let back: RoomTicket = s.to_uppercase().parse().unwrap();
        assert_eq!(back.invite, t.invite, "either case parses");
        assert!(!format!("{t:?}").contains(&s[5..20]));
    }

    #[test]
    fn every_form_of_an_invite_parses_to_the_same_ticket() {
        let t = ticket().to_string();
        for input in [
            t.clone(),
            format!("  {t}\n"),
            format!("audiomosh://join/{t}"),
            format!("audiomosh://join/{t}/"),
            format!("AudioMosh://join/{t}"),
            format!("audiomosh-dev://join/{t}"),
            format!("https://oneeyeturner.github.io/AudioMosh/join/#{t}"),
            format!("https://oneeyeturner.github.io/AudioMosh/join/?dev#{t}"),
            format!("HTTPS://OneEyeTurner.GitHub.io/AudioMosh/join/index.html#{t}"),
            format!("https://oneeyeturner.github.io/AudioMosh/#{t}"),
            format!("https://audiomosh.party/join/#{t}"),
            format!("https://audiomosh.party/join/?dev#{t}"),
            format!("HTTPS://AudioMosh.Party/join/index.html#{t}"),
            format!("  https://audiomosh.party/join/#{t}\n"),
            ticket().page_link(false),
            ticket().page_link(true),
        ] {
            let parsed = parse_invite(&input).unwrap_or_else(|e| panic!("{e}: {input}"));
            assert_eq!(parsed.invite, InviteToken([9; 16]));
        }
    }

    #[test]
    fn a_new_link_is_on_audiomosh_party_with_the_ticket_only_in_the_fragment() {
        let t = ticket().to_string();
        assert_eq!(
            ticket().page_link(false),
            format!("https://audiomosh.party/join/#{t}")
        );
        assert_eq!(
            ticket().page_link(true),
            format!("https://audiomosh.party/join/?dev#{t}")
        );
        for link in [ticket().page_link(false), ticket().page_link(true)] {
            let (before, fragment) = link.split_once('#').unwrap();
            assert_eq!(fragment, t);
            assert!(!before.contains("mosh2"), "a server would see the ticket");
        }
    }

    #[test]
    fn junk_and_other_places_are_refused_without_quoting_the_input() {
        let t = ticket().to_string();
        let bad = [
            String::new(),
            "mosh2".into(),
            "hello".into(),
            format!("{t}x"),
            format!("{t}aa"),
            format!("x{t}"),
            format!("{t} {t}"),
            format!("audiomosh://join/{t}//"),
            format!("audiomosh://{t}"),
            format!("audiomosh:join/{t}"),
            format!("audiomosh://join/?t={t}"),
            format!("audiomoshx://join/{t}"),
            format!("file:///tmp/{t}"),
            format!("https://example.com/AudioMosh/join/#{t}"),
            format!("https://oneeyeturner.github.io.example.com/AudioMosh/#{t}"),
            format!("https://oneeyeturner.github.io:8443/AudioMosh/join/#{t}"),
            format!("https://user@oneeyeturner.github.io/AudioMosh/join/#{t}"),
            format!("https://oneeyeturner.github.io/OtherRepo/#{t}"),
            // Only pages under the site's folder carry invites.
            format!("https://oneeyeturner.github.io/AudioMosh#{t}"),
            "https://oneeyeturner.github.io/AudioMosh/join/".to_string(),
            format!("https://oneeyeturner.github.io/AudioMosh/join /#{t}"),
            format!("http://oneeyeturner.github.io/AudioMosh/join/#{t}"),
            format!("https://oneeyeturner.github.io/AudioMosh/join/#{t}#"),
            // On audiomosh.party only pages under /join/ carry invites.
            format!("https://audiomosh.party/#{t}"),
            format!("https://audiomosh.party#{t}"),
            format!("https://audiomosh.party/join#{t}"),
            format!("https://audiomosh.party/Join/#{t}"),
            format!("https://audiomosh.party/AudioMosh/join/#{t}"),
            format!("https://audiomosh.party/other/join/#{t}"),
            format!("https://audiomosh.party//join/#{t}"),
            format!("https://audiomosh.party/join /#{t}"),
            "https://audiomosh.party/join/".to_string(),
            format!("https://audiomosh.party/join/{t}"),
            format!("https://audiomosh.party/join/?t={t}"),
            format!("https://audiomosh.party/join/#{t}#"),
            format!("https://audiomosh.party/join/#{t}x"),
            format!("http://audiomosh.party/join/#{t}"),
            format!("audiomosh.party/join/#{t}"),
            format!("//audiomosh.party/join/#{t}"),
            format!("https://www.audiomosh.party/join/#{t}"),
            format!("https://storybook.audiomosh.party/join/#{t}"),
            format!("https://audiomosh.party.evil.com/join/#{t}"),
            format!("https://audiomosh.party.:443/join/#{t}"),
            format!("https://audiomosh.party./join/#{t}"),
            format!("https://audiomosh.party:443/join/#{t}"),
            format!("https://audiomosh.party:8443/join/#{t}"),
            format!("https://user@audiomosh.party/join/#{t}"),
            format!("https://user:pw@audiomosh.party/join/#{t}"),
            format!("https://audiomosh.party@evil.com/join/#{t}"),
            format!("https://evil.com/https://audiomosh.party/join/#{t}"),
            format!("https://evil.com/#https://audiomosh.party/join/#{t}"),
            format!("https://audiomosh.party\\@evil.com/join/#{t}"),
            format!("https://audiomosh.partyy/join/#{t}"),
            format!("https://audiomosh-party/join/#{t}"),
            format!("https://xaudiomosh.party/join/#{t}"),
            // A Cyrillic "a" in the host.
            format!("https://audiomosh.p\u{430}rty/join/#{t}"),
            format!("https://oneeyeturner.github.io/join/#{t}"),
            "a".repeat(10_000),
            format!("mosh2{}", "a".repeat(MAX_TICKET_CHARS)),
        ];
        for input in bad {
            let e = parse_invite(&input)
                .err()
                .unwrap_or_else(|| panic!("accepted {input}"));
            assert_eq!(e, InviteParseError::Invalid, "{input}");
        }
    }

    #[test]
    fn an_old_ticket_says_to_update() {
        for input in [
            "mosh1abcdef",
            "MOSH1abcdef",
            "audiomosh://join/mosh1abcdef",
            "https://oneeyeturner.github.io/AudioMosh/join/#mosh1abcdef",
            "https://audiomosh.party/join/#mosh1abcdef",
        ] {
            let e = parse_invite(input).err().unwrap();
            assert_eq!(e, InviteParseError::OldVersion);
            assert!(e.to_string().contains("0.2 or older"));
        }
    }

    #[test]
    fn a_ticket_over_the_address_bounds_is_refused() {
        let many: Vec<_> = (1..=17).map(|p| ip(&format!("192.0.2.1:{p}"))).collect();
        let too_many = addr(many.clone());
        assert_eq!(
            encode(&too_many).parse::<RoomTicket>().err(),
            Some(InviteParseError::Invalid)
        );
        assert!(
            encode(&addr(many[..16].to_vec()))
                .parse::<RoomTicket>()
                .is_ok()
        );
        let relays = addr([
            relay("https://a.example.net./"),
            relay("https://b.example.net./"),
            relay("https://c.example.net./"),
        ]);
        let long = format!("https://{}.example.net./", "a".repeat(240));
        for refused in [
            relays,
            addr([relay("http://plain.example.net./")]),
            addr([relay(&long)]),
            addr([ip("0.0.0.0:4433")]),
            addr([ip("[::]:4433")]),
            addr([ip("224.0.0.1:4433")]),
            addr([ip("192.0.2.1:0")]),
        ] {
            assert_eq!(
                encode(&refused).parse::<RoomTicket>().err(),
                Some(InviteParseError::Invalid),
                "{:?}",
                refused.addrs
            );
        }
    }

    #[test]
    fn the_host_trims_its_own_address_to_fit() {
        let mut addrs: Vec<_> = (1..=20)
            .map(|i| ip(&format!("[2001:db8::{i:x}]:4433")))
            .collect();
        addrs.push(ip("[fe80::1]:4433"));
        addrs.push(ip("0.0.0.0:4433"));
        addrs.push(ip("198.51.100.4:4433"));
        addrs.push(relay("https://home.example.net./"));
        addrs.push(relay("https://other.example.net./"));
        let t = RoomTicket::for_host(&addr(addrs), InviteToken([5; 16]));
        let s = t.to_string();
        assert!(s.len() <= MAX_TICKET_CHARS);
        let back: RoomTicket = s.parse().unwrap();
        assert_eq!(back.addr.relay_urls().count(), 1, "the home relay only");
        let ips: Vec<_> = back.addr.ip_addrs().collect();
        assert!(ips.len() <= MAX_HOST_IPS);
        assert!(ips.iter().all(|ip| !is_link_local(ip) && ip_ok(ip)));
        assert!(
            ips.iter().any(|ip| ip.is_ipv4()),
            "IPv4 goes in before IPv6"
        );
    }

    proptest! {
        #[test]
        fn parsing_never_panics(input in "\\PC{0,1600}") {
            let _ = parse_invite(&input);
            let _ = parse_join_code(&input);
        }

        #[test]
        fn parsing_never_panics_near_a_ticket(cut in 0usize..400, junk in "[a-z2-7#/:?]{0,8}") {
            let t = ticket().to_string();
            let cut = cut.min(t.len());
            let _ = parse_invite(&format!("{}{junk}", &t[..cut]));
            let _ = parse_invite(&format!("audiomosh://join/{}{junk}", &t[..cut]));
        }
    }
}

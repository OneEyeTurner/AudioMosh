//! The friend link from the command line, to prove it between `mosh` peers. No build pins a pass
//! service that `mosh` can sign for, so each peer is given a test service's key file, signs its
//! own pass with it and pins it.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Args;
use mosh_core::friend::Seen;
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::pass::{KeyId, ServiceKey};
use mosh_engine::{
    Endpoint, FriendBook, FriendLink, Lobby, Relays, SecretKey, load_or_create_identity, test_pass,
};

#[derive(Args, Debug, Default)]
pub struct FriendArgs {
    /// The key file of a test pass service, made when missing. With it this peer signs itself a
    /// pass and answers friends over the friend link. Every peer of one test shares the file.
    #[arg(long, value_name = "FILE", requires = "discord")]
    pub pass_service: Option<PathBuf>,
    /// The Discord id the test pass names for this peer.
    #[arg(long, value_name = "ID", requires = "pass_service")]
    pub discord: Option<u64>,
    /// A friend: `<discord id>`, `<discord id>:<device key in hex>`, or with `@<ip:port>` after
    /// the key to dial it without relays. Repeatable.
    #[arg(long, value_name = "FRIEND", value_parser = parse_friend, requires = "pass_service")]
    pub friend: Vec<Friend>,
}

#[derive(Debug, Clone)]
pub struct Friend {
    discord: u64,
    device: Option<(PeerId, PeerAddr)>,
}

fn parse_friend(text: &str) -> Result<Friend, String> {
    let (discord, device) = match text.split_once(':') {
        Some((discord, device)) => (discord, Some(device)),
        None => (text, None),
    };
    let discord = discord.parse().map_err(|_| "the Discord id is a number")?;
    let device = device.map(parse_device).transpose()?;
    Ok(Friend { discord, device })
}

fn parse_device(text: &str) -> Result<(PeerId, PeerAddr), String> {
    let (key, at) = match text.split_once('@') {
        Some((key, at)) => (key, Some(at)),
        None => (text, None),
    };
    let key = unhex(key).ok_or("the device key is 64 hex characters")?;
    let direct: Option<SocketAddr> = match at {
        Some(at) => Some(at.parse().map_err(|_| "the address is ip:port")?),
        None => None,
    };
    let hint = PeerAddr {
        relay: None,
        direct: direct.into_iter().collect(),
    };
    Ok((PeerId(key), hint))
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut key = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (byte, pair) in key.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(key)
}

fn hex(key: &PeerId) -> String {
    key.0.iter().map(|b| format!("{b:02x}")).collect()
}

impl FriendArgs {
    /// This peer's friend link, when the arguments ask for one. It answers while it lives.
    fn link(&self, secret: &SecretKey) -> Result<Option<FriendLink>> {
        let (Some(path), Some(discord)) = (&self.pass_service, self.discord) else {
            return Ok(None);
        };
        let service = load_or_create_identity(path)?;
        let device = PeerId(*secret.public().as_bytes());
        let key = KeyId(1);
        let pass = test_pass(&service, key, discord, device)?;
        let pinned = ServiceKey {
            id: key,
            public: *service.public().as_bytes(),
        };
        let link = FriendLink::new(vec![pinned], pass, device).context("the test pass")?;
        let mut book = FriendBook::default();
        for friend in &self.friend {
            book.befriend(friend.discord);
            if let Some((device, hint)) = &friend.device {
                book.note_device(friend.discord, *device, hint.clone());
            }
        }
        link.set_book(book);
        Ok(Some(link))
    }
}

/// The link of a peer in a room, kept for the life of the process so the room answers friends.
static IN_ROOMS: std::sync::OnceLock<FriendLink> = std::sync::OnceLock::new();

impl FriendArgs {
    pub fn answer_from_rooms(&self, secret: &SecretKey) -> Result<()> {
        if let Some(link) = self.link(secret)? {
            IN_ROOMS.get_or_init(|| link);
        }
        Ok(())
    }
}

/// Where to reach this peer, for another peer's `--friend`. Device keys are public.
pub fn announce(device: PeerId, direct: &[SocketAddr]) {
    match direct.first() {
        Some(at) => println!("friend-link: {}@{at}", hex(&device)),
        None => println!("friend-link: {}", hex(&device)),
    }
}

/// A room's side: says where friends reach this endpoint. Loopback only without relays.
pub fn announce_endpoint(endpoint: &Endpoint) {
    let addr = endpoint.addr();
    let direct: Vec<SocketAddr> = addr
        .ip_addrs()
        .filter(|a| a.ip().is_loopback())
        .copied()
        .collect();
    announce(PeerId(*endpoint.id().as_bytes()), &direct);
}

/// `mosh friends`: sits in the lobby, answers friends, and prints who answered after each round.
pub async fn lobby(
    args: &FriendArgs,
    secret: SecretKey,
    relays: Relays,
    duration: Option<Duration>,
) -> Result<()> {
    let Some(link) = args.link(&secret)? else {
        bail!("friends needs --pass-service and --discord");
    };
    let lobby = Lobby::open(link, secret.clone(), relays).await?;
    announce(PeerId(*secret.public().as_bytes()), &lobby.hint().direct);
    let mut seen = lobby.seen();
    let stay = async {
        while seen.changed().await.is_ok() {
            print(&seen.borrow_and_update());
        }
    };
    match duration {
        Some(d) => drop(tokio::time::timeout(d, stay).await),
        None => tokio::select! {
            _ = stay => {}
            _ = tokio::signal::ctrl_c() => {}
        },
    }
    lobby.close().await;
    Ok(())
}

/// One line per friend who answered, by device key. A Discord id is never printed.
fn print(seen: &[Seen]) {
    println!("friends: {}", seen.len());
    for friend in seen {
        let device = hex(&friend.device);
        match friend.room {
            None => println!("friend {device} open"),
            Some(room) => println!(
                "friend {device} room host={} {}/{} walk-in={}",
                room.host.as_ref().map_or("not-a-friend".into(), hex),
                room.headcount,
                room.capacity,
                if room.walk_in { "yes" } else { "no" },
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_friend_parses_with_or_without_a_device_and_an_address() {
        let key = "ab".repeat(32);
        assert!(parse_friend("42").unwrap().device.is_none());
        let (device, hint) = parse_friend(&format!("42:{key}")).unwrap().device.unwrap();
        assert_eq!((device, hint.direct.len()), (PeerId([0xab; 32]), 0));
        let with = parse_friend(&format!("42:{key}@127.0.0.1:9")).unwrap();
        assert_eq!(
            with.device.unwrap().1.direct,
            ["127.0.0.1:9".parse().unwrap()]
        );
        for bad in [
            "x",
            "42:abc",
            &format!("42:{key}@nowhere"),
            &format!("42:{}", "zz".repeat(32)),
        ] {
            assert!(parse_friend(bad).is_err(), "{bad}");
        }
        assert_eq!(hex(&PeerId([0xab; 32])), key);
    }
}

//! The friend link from the command line, to prove it between `mosh` peers. No build pins a pass
//! service that `mosh` can sign for, so each peer is given a test service's key file, signs its
//! own pass with it and pins it.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Args;
use mosh_core::avatar::Avatar;
use mosh_core::friend::Seen;
use mosh_core::friend_invite::{Pending, Via};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::pass::{KeyId, ServiceKey};
use mosh_core::room::Profile;
use mosh_engine::{
    Endpoint, FriendBook, FriendLink, Lobby, Relays, Room, RoomEvent, RoomTicket, SecretKey, bind,
    load_or_create_identity, test_pass,
};
use tokio::sync::{oneshot, watch};

/// The app's policy for a code it hands out (`presence/offer.rs`): everyone knocks, and all who
/// wait on it share one invite's places. This CLI does not replace it when it runs out.
const MEMBER_INVITE: InvitePolicy = InvitePolicy {
    ttl_ms: Some(15 * 60_000),
    max_uses: None,
    approval: true,
    always_ask: true,
    shared_knocks: true,
};
/// How long `--invite-friend` waits for the friend to answer from the room.
const ANSWERS_WITHIN: Duration = Duration::from_secs(30);
/// How long it then waits on a guest for the host's code, which follows the welcome.
const CODE_WITHIN: Duration = Duration::from_secs(5);

/// `--member-invites`: hands the members the code their friends knock with.
pub async fn let_members_invite(room: &Room) -> Result<()> {
    let label = Some("Member invite".into());
    let (_, ticket) = room.invite(MEMBER_INVITE, label).await?;
    room.set_member_invite(Some(ticket.join_code()))
}

/// `--invite-friend`: invites the friend once they answer from this room, as the app lists whom
/// to invite, and on a guest once the host's code is here.
pub async fn invite(room: &Room, friend: u64) -> Result<()> {
    let mut seen = room
        .friends_seen()
        .context("needs --pass-service and --discord")?;
    let answered = |s: &Vec<Seen>| s.iter().find(|f| f.discord.get() == friend).copied();
    let found = seen.wait_for(|s| answered(s).is_some());
    let found = tokio::time::timeout(ANSWERS_WITHIN, found)
        .await
        .context("that friend has not answered")??;
    let id = answered(&found)
        .context("that friend has not answered")?
        .discord;
    drop(found);
    if !room.is_host() {
        let mut code = room.member_invite();
        // Without one, the invite below says why.
        let _ = tokio::time::timeout(CODE_WITHIN, code.wait_for(Option::is_some)).await;
    }
    room.invite_friend(id).await
}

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

/// `mosh friends`: sits in the lobby, answers friends, and prints who answered after each round
/// and each invite that arrives. With `join_invites` it leaves for the first one's room.
pub async fn lobby(
    args: &FriendArgs,
    secret: SecretKey,
    relays: Relays,
    duration: Option<Duration>,
    join_invites: bool,
) -> Result<()> {
    let Some(link) = args.link(&secret)? else {
        bail!("friends needs --pass-service and --discord");
    };
    let lobby = Lobby::open(link.clone(), secret.clone(), relays).await?;
    announce(PeerId(*secret.public().as_bytes()), &lobby.hint().direct);
    let mut stop = std::pin::pin!(async {
        let time_up = async {
            match duration {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = time_up => {}
            () = crate::stop_signal() => {}
        }
    });
    let seen = lobby.seen();
    let invite = tokio::select! {
        invite = watch_lobby(seen, link.invites(), join_invites) => invite,
        () = &mut stop => None,
    };
    let Some(invite) = invite else {
        lobby.close().await;
        return Ok(());
    };
    let room = tokio::select! {
        room = join(&link, lobby, secret, relays, invite) => room?,
        () = &mut stop => return Ok(()),
    };
    let ended = tokio::select! {
        ended = ended(&room) => ended,
        () = &mut stop => Ok(()),
    };
    room.leave().await;
    ended
}

/// Prints what the lobby hears, until an invite arrives that `join_invites` takes.
async fn watch_lobby(
    mut seen: watch::Receiver<Vec<Seen>>,
    mut invites: watch::Receiver<Vec<Pending>>,
    join_invites: bool,
) -> Option<Pending> {
    let mut printed: Vec<Pending> = Vec::new();
    loop {
        tokio::select! {
            changed = seen.changed() => {
                changed.ok()?;
                print(&seen.borrow_and_update());
            }
            changed = invites.changed() => {
                changed.ok()?;
                let standing = invites.borrow_and_update().clone();
                for invite in standing.iter().filter(|i| !printed.contains(i)) {
                    print_invite(invite);
                }
                if join_invites && let Some(first) = standing.first() {
                    return Some(*first);
                }
                printed = standing;
            }
        }
    }
}

/// Who invited, as what and into how full a room. An invite holds no token.
fn print_invite(invite: &Pending) {
    let via = match invite.via {
        Via::Host => "host",
        Via::Member { .. } => "member",
    };
    println!(
        "invite from {} via {via} {}/{}",
        invite.from.get(),
        invite.invite.headcount,
        invite.invite.capacity,
    );
}

/// Joins an invite's room as the app does: a host's on the host's key, a member's with the code
/// fetched from that member.
async fn join(
    link: &FriendLink,
    lobby: Lobby,
    secret: SecretKey,
    relays: Relays,
    invite: Pending,
) -> Result<Room> {
    let ticket = match invite.via {
        Via::Host => RoomTicket::on_key(invite.host),
        Via::Member { .. } => {
            let code = lobby.fetch_code(&invite).await;
            RoomTicket::of_member_code(code.context("that invite is no longer good")?)
        }
    };
    let ticket = ticket.context("that invite is no longer good")?;
    // Frees this device's key for the room's endpoint.
    lobby.close().await;
    let endpoint = bind(secret, relays).await?;
    let ticket = link.with_hint(&endpoint, ticket);
    let (knocking, knocked) = oneshot::channel();
    tokio::spawn(async move {
        if knocked.await.is_ok() {
            eprintln!("waiting for the host to let you in");
        }
    });
    let me = Profile::new(crate::default_name(), Avatar::default());
    let room = Room::join_knocking(endpoint, &ticket, me, Some(knocking)).await?;
    let line = crate::describe(&room.state().borrow());
    eprintln!("joined as member {}: {line}", room.me().0);
    Ok(room)
}

/// Returns once the room is over for this member.
async fn ended(room: &Room) -> Result<()> {
    loop {
        match room.next_event().await {
            Some(RoomEvent::Kicked) => bail!("kicked from the room"),
            Some(RoomEvent::Ended) => bail!("the host ended the room"),
            Some(RoomEvent::Disconnected(why)) => bail!("disconnected: {why}"),
            Some(_) => {}
            None => return Ok(()),
        }
    }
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

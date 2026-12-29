//! How long a friend's change takes to show in the lobby, between two real endpoints on
//! loopback. The measurement waits on the lobby's own clock, so it is ignored by default:
//! `cargo test -p mosh-engine --test friend_status -- --ignored --nocapture`.

mod common;

use std::time::{Duration, Instant};

use iroh::SecretKey;
use mosh_core::friend::Seen;
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::pass::{KeyId, ServiceKey};
use mosh_engine::{FriendBook, FriendLink, Lobby, Relays, Room, bind, test_pass};
use tokio::sync::watch;

const ADA: u64 = 80_351_110_224_678_912;
const BIX: u64 = 80_351_110_224_678_913;
/// Longer than any change may take to show, on any build measured.
const LIMIT: Duration = Duration::from_secs(240);

struct Person {
    discord: u64,
    secret: SecretKey,
    device: PeerId,
    link: FriendLink,
}

fn person(discord: u64) -> Person {
    let service = SecretKey::from_bytes(&[7; 32]);
    let pinned = vec![ServiceKey {
        id: KeyId(1),
        public: *service.public().as_bytes(),
    }];
    let secret = SecretKey::generate();
    let device = PeerId(*secret.public().as_bytes());
    let pass = test_pass(&service, KeyId(1), discord, device).unwrap();
    let link = FriendLink::new(pinned, pass, device).unwrap();
    Person {
        discord,
        secret,
        device,
        link,
    }
}

impl Person {
    fn knows(&self, friend: &Person, hint: PeerAddr) {
        let mut book = FriendBook::default();
        book.note_device(friend.discord, friend.device, hint);
        self.link.set_book(book);
    }

    async fn lobby(&self) -> Lobby {
        Lobby::open(self.link.clone(), self.secret.clone(), Relays::Disabled)
            .await
            .unwrap()
    }
}

/// Seconds until `seen` matches, from now.
async fn secs_until(seen: &mut watch::Receiver<Vec<Seen>>, pred: impl Fn(&[Seen]) -> bool) -> f64 {
    let from = Instant::now();
    let found = seen.wait_for(|s| pred(s));
    let _ = tokio::time::timeout(LIMIT, found)
        .await
        .expect("the lobby showed the change within the limit");
    from.elapsed().as_secs_f64()
}

/// Bix opens a room, closes it and quits, each right after Ada's lobby heard from Bix, which is
/// the longest wait a change can have. Bix's lobby stays open beside the room, on an endpoint of
/// its own, so Ada dials one address throughout: a lobby answers for the room its device is in,
/// as the room's own endpoint does in the app.
#[tokio::test]
#[ignore = "waits on the lobby's own clock, for minutes"]
async fn how_long_a_friends_change_takes_to_show() {
    let (ada, bix) = (person(ADA), person(BIX));
    let (ada_lobby, bix_lobby) = (ada.lobby().await, bix.lobby().await);
    bix.knows(&ada, ada_lobby.hint());
    ada.knows(&bix, bix_lobby.hint());
    let mut seen = ada_lobby.seen();
    secs_until(&mut seen, |s| s.len() == 1).await;

    let endpoint = bind(bix.secret.clone(), Relays::Disabled).await.unwrap();
    let room = Room::host(endpoint, "bix".into()).await.unwrap();
    let opened = secs_until(&mut seen, |s| s.iter().any(|f| f.room.is_some())).await;

    // From the answer that showed the room, so again a whole poll away.
    room.end().await;
    let closed = secs_until(&mut seen, |s| s.iter().all(|f| f.room.is_none())).await;

    bix_lobby.close().await;
    let quit = secs_until(&mut seen, |s| s.is_empty()).await;

    let poll = mosh_engine::POLL_EVERY.as_secs_f64();
    println!("poll every {poll} s");
    println!("room opened -> shown   {opened:6.1} s");
    println!("room closed -> gone    {closed:6.1} s");
    println!("friend quit -> dropped {quit:6.1} s");
    assert!(opened < poll + 2.0 && closed < poll + 2.0);
    // One missed ask hides nobody. The second does, at the latest when its 6 s run out.
    assert!(poll < quit && quit < 2.0 * poll + 8.0);
}

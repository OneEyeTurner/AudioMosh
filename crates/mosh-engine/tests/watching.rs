//! "Show what's playing" from a player to every member: a `Watcher` over a fake player tells a
//! real loopback room, which shows the song to everyone and follows track changes and the switch.

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use mosh_audio::capture::AppMatch;
use mosh_core::ids::SourceId;
use mosh_core::playing::Shown;
use mosh_engine::Room;
use mosh_engine::playing::{Announce, ArtRef, Found, PlayingError, Reader, Target, Watcher};

/// A player that plays, or holds paused, whatever the test says, with art as PNG bytes.
struct Player(Mutex<Option<String>>, AtomicBool);

impl Player {
    fn new(title: &str) -> Player {
        Player(Mutex::new(Some(title.into())), AtomicBool::new(false))
    }
}

impl Reader for Player {
    fn read(&self, _: &Target) -> Result<Option<Found>, PlayingError> {
        Ok(self.0.lock().unwrap().clone().map(|title| Found {
            title,
            artist: "The Artist".into(),
            art: Some(ArtRef::File("cover.png".into())),
            paused: self.1.load(Ordering::SeqCst),
        }))
    }
    fn load_art(&self, art: &ArtRef) -> Result<Vec<u8>, PlayingError> {
        match art {
            ArtRef::File(_) => Ok(png()),
            _ => Err(PlayingError::Unsupported),
        }
    }
    fn fetch(&self, _: String) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send>> {
        Box::pin(async { Err("no network in tests".into()) })
    }
}

fn png() -> Vec<u8> {
    use image::ImageEncoder;
    let img = image::RgbImage::from_pixel(512, 512, image::Rgb([20, 120, 200]));
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&img, 512, 512, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

async fn shows(room: &Room, mut pred: impl FnMut(&Shown) -> bool) -> Shown {
    let mut rx = room.playing();
    tokio::time::timeout(Duration::from_secs(8), rx.wait_for(|s| pred(s)))
        .await
        .expect("never showed")
        .unwrap()
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watched_player_shows_on_every_member_and_follows_the_track_and_the_switch() {
    let (host, ticket) = host().await;
    let ann = Arc::new(guest(&ticket, "ann").await);
    let bo = guest(&ticket, "bo").await;
    ann.intent(info());
    let k = key(ann.me(), 1);
    wait_state(&bo, |s| s.is_published(k)).await;

    let player = Arc::new(Player::new("First"));
    let room = ann.clone();
    let announce: Announce = Arc::new(move |source, song| room.set_playing(source, song));
    let watcher = Watcher::new(player.clone(), announce);
    let spotify = Target::Apps(vec![AppMatch::Binary("spotify".into())]);
    watcher.track(SourceId(1), spotify, true);

    for room in [&host, &bo, &*ann] {
        let shown = shows(room, |s| s.get(&k).is_some_and(|p| p.title == "First")).await;
        let art = shown[&k].art.as_ref().expect("art");
        assert_eq!(mosh_core::playing::jpeg_size(&art.0), Some((128, 128)));
        assert_eq!(shown[&k].artist, "The Artist");
    }
    *player.0.lock().unwrap() = Some("Second".into());
    shows(&bo, |s| s.get(&k).is_some_and(|p| p.title == "Second")).await;
    // Paused: every member sees the same song and art, marked paused. Play: it goes live again.
    player.1.store(true, Ordering::SeqCst);
    for room in [&host, &bo, &*ann] {
        let shown = shows(room, |s| s.get(&k).is_some_and(|p| p.paused)).await;
        assert_eq!(shown[&k].title, "Second");
        assert!(shown[&k].art.is_some());
    }
    player.1.store(false, Ordering::SeqCst);
    let shown = shows(&bo, |s| s.get(&k).is_some_and(|p| !p.paused)).await;
    assert_eq!(shown[&k].title, "Second");
    // Off: the room shows nothing, and the player is no longer read.
    watcher.set_show(SourceId(1), false);
    shows(&bo, |s| !s.contains_key(&k)).await;
    shows(&host, |s| !s.contains_key(&k)).await;
    watcher.close();
}

/// The watcher holds the room only weakly, so a session closed while its watcher lives on still
/// says goodbye: the host lets the member go at once, not after the idle timeout.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_closed_beside_its_watcher_still_says_goodbye() {
    use mosh_engine::{Output, Session};
    let (host, ticket) = host().await;
    let session = Session::start(guest(&ticket, "ann").await, Output::None)
        .await
        .unwrap();
    wait_state(&host, |s| s.members.len() == 2).await;
    let player = Arc::new(Player::new("First"));
    let watcher = Watcher::new(player, session.announce_playing());
    let spotify = Target::Apps(vec![AppMatch::Binary("spotify".into())]);
    watcher.track(SourceId(1), spotify, true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    watcher.close();
    session.close().await;
    let mut rx = host.state();
    let left = tokio::time::timeout(
        Duration::from_secs(3),
        rx.wait_for(|s| s.members.len() == 1),
    );
    assert!(left.await.is_ok(), "the host still lists the member");
    drop(watcher);
}

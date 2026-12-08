//! What each share plays, on real loopback endpoints: forwarded to every member, paused or
//! playing, limited to one change per share every 2 s, cleared with its share, and refused outside
//! the wire's limits.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use mosh_core::ids::{SourceId, StreamKey};
use mosh_core::playing::{Art, MIN_GAP_MS, Playing, Shown};
use mosh_core::room::{Intent, SourceInfo, SourceKind};
use mosh_core::wire::{GuestMsg, encode_frame};
use mosh_engine::Room;

/// A change waits at most 2 s, plus a host tick and the loopback.
const LANDS: Duration = Duration::from_secs(4);

fn song(title: &str) -> Playing {
    Playing {
        title: title.into(),
        artist: "The Artist".into(),
        art: None,
        paused: false,
    }
}

fn paused(title: &str) -> Playing {
    Playing {
        paused: true,
        ..song(title)
    }
}

/// A JPEG frame header of 64 by 64 that `mosh_core::playing::check` accepts.
fn art() -> Art {
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x43, 0x00];
    b.extend([1u8; 64]);
    b.extend([0xFF, 0xC0, 0x00, 0x11, 8, 0, 64, 0, 64, 3]);
    b.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    b.extend([
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x12, 0x34,
    ]);
    b.extend([0xFF, 0xD9]);
    Art(b)
}

async fn wait_playing(room: &Room, mut pred: impl FnMut(&Shown) -> bool) -> Shown {
    let mut rx = room.playing();
    tokio::time::timeout(LANDS, rx.wait_for(|s| pred(s)))
        .await
        .expect("never showed")
        .unwrap()
        .clone()
}

fn title(shown: &Shown, key: StreamKey) -> Option<&str> {
    shown.get(&key).map(|p| p.title.as_str())
}

/// A guest that shares source 1 and is listed by the host.
async fn sharer(host: &Room, ticket: &mosh_engine::RoomTicket, name: &str) -> Room {
    let g = guest(ticket, name).await;
    g.intent(info());
    let k = key(g.me(), 1);
    wait_state(host, |s| s.is_published(k)).await;
    wait_state(&g, |s| s.is_published(k)).await;
    g
}

#[tokio::test]
async fn a_song_reaches_every_member_with_its_art_and_clears() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    wait_state(&b, |s| s.is_published(k)).await;
    let mut with_art = song("One");
    with_art.art = Some(art());
    a.set_playing(SourceId(1), Some(with_art.clone())).unwrap();
    for room in [&host, &a, &b] {
        let shown = wait_playing(room, |s| s.contains_key(&k)).await;
        assert_eq!(*shown[&k], with_art);
    }
    a.set_playing(SourceId(1), None).unwrap();
    for room in [&host, &a, &b] {
        wait_playing(room, |s| s.is_empty()).await;
    }
}

#[tokio::test]
async fn the_hosts_own_song_reaches_its_guests() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    host.intent(info());
    let k = key(host.me(), 1);
    wait_state(&g, |s| s.is_published(k)).await;
    host.set_playing(SourceId(1), Some(song("Mine"))).unwrap();
    let shown = wait_playing(&g, |s| s.contains_key(&k)).await;
    assert_eq!(title(&shown, k), Some("Mine"));
    wait_playing(&host, |s| s.contains_key(&k)).await;
}

#[tokio::test]
async fn one_change_every_two_seconds_and_the_last_one_lands() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    wait_state(&b, |s| s.is_published(k)).await;
    let mut seen = Vec::new();
    let mut rx = b.playing();
    a.set_playing(SourceId(1), Some(song("one"))).unwrap();
    a.set_playing(SourceId(1), Some(song("two"))).unwrap();
    a.set_playing(SourceId(1), Some(song("three"))).unwrap();
    let start = Instant::now();
    tokio::time::timeout(LANDS + Duration::from_secs(1), async {
        loop {
            rx.changed().await.unwrap();
            let t = title(&rx.borrow_and_update(), k).map(str::to_owned);
            if let Some(t) = t {
                seen.push((t.clone(), start.elapsed()));
                if t == "three" {
                    break;
                }
            }
        }
    })
    .await
    .expect("the last song never landed");
    let titles: Vec<&str> = seen.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(titles, ["one", "three"], "the middle one was replaced");
    let gap = seen[1].1 - seen[0].1;
    // The host applies it 2 s after the first on its own clock. Allow for the loopback.
    assert!(
        gap >= Duration::from_millis(MIN_GAP_MS - 400),
        "the second change came {gap:?} after the first"
    );
}

#[tokio::test]
async fn a_paused_song_reaches_every_member_and_playing_again_is_paced() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    wait_state(&b, |s| s.is_published(k)).await;
    let mut held = paused("One");
    held.art = Some(art());
    a.set_playing(SourceId(1), Some(held.clone())).unwrap();
    for room in [&host, &a, &b] {
        let shown = wait_playing(room, |s| s.get(&k).is_some_and(|p| p.paused)).await;
        assert_eq!(*shown[&k], held, "the song, its art and the paused flag");
    }
    // Play, pause, play again at once: the host paces the flips like any change, and the song
    // never leaves the share on the way.
    let mut rx = b.playing();
    rx.borrow_and_update();
    let start = Instant::now();
    let on = Playing {
        paused: false,
        ..held.clone()
    };
    a.set_playing(SourceId(1), Some(on.clone())).unwrap();
    a.set_playing(SourceId(1), Some(held.clone())).unwrap();
    a.set_playing(SourceId(1), Some(on.clone())).unwrap();
    // What b shows each time it changes, from paused, until one more paced change after playing
    // again lands: a host that queued the pause instead of replacing it would show it then.
    let mut seen = Vec::new();
    let mut landed = None;
    let mut until = tokio::time::Instant::now() + LANDS + Duration::from_secs(1);
    while let Ok(changed) = tokio::time::timeout_at(until, rx.changed()).await {
        changed.unwrap();
        let now = rx.borrow_and_update().get(&k).cloned();
        let now = now.expect("the song left the share");
        if now.paused != seen.last().copied().unwrap_or(true) {
            seen.push(now.paused);
        }
        if !now.paused && landed.is_none() {
            landed = Some(start.elapsed());
            until = tokio::time::Instant::now() + Duration::from_millis(MIN_GAP_MS + 750);
        }
    }
    let landed = landed.expect("playing again never landed");
    assert_eq!(seen, [false], "only the last word lands");
    assert_eq!(*b.playing().borrow()[&k], on);
    assert!(
        landed >= Duration::from_millis(MIN_GAP_MS - 400),
        "playing again landed {landed:?} after the pause"
    );
}

#[tokio::test]
async fn unpublishing_a_share_clears_its_song_at_once() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    wait_state(&b, |s| s.is_published(k)).await;
    a.set_playing(SourceId(1), Some(song("One"))).unwrap();
    wait_playing(&b, |s| s.contains_key(&k)).await;
    let start = Instant::now();
    a.intent(Intent::Unpublish(SourceId(1)));
    wait_playing(&b, |s| s.is_empty()).await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    wait_playing(&host, |s| s.is_empty()).await;
    // Published again, it shows nothing until told.
    a.intent(info());
    wait_state(&b, |s| s.is_published(k)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(b.playing().borrow().is_empty());
}

#[tokio::test]
async fn a_member_who_joins_later_gets_every_song() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    host.intent(info());
    let (ka, kh) = (key(a.me(), 1), key(host.me(), 1));
    a.set_playing(SourceId(1), Some(song("Theirs"))).unwrap();
    host.set_playing(SourceId(1), Some(song("Mine"))).unwrap();
    wait_playing(&host, |s| s.len() == 2).await;
    let late = guest(&ticket, "cy").await;
    let shown = wait_playing(&late, |s| s.len() == 2).await;
    assert_eq!(title(&shown, ka), Some("Theirs"));
    assert_eq!(title(&shown, kh), Some("Mine"));
}

#[tokio::test]
async fn a_member_who_leaves_takes_its_songs_along() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    a.set_playing(SourceId(1), Some(song("One"))).unwrap();
    wait_playing(&b, |s| s.contains_key(&k)).await;
    a.leave().await;
    wait_playing(&b, |s| s.is_empty()).await;
    wait_playing(&host, |s| s.is_empty()).await;
}

#[tokio::test]
async fn set_playing_refuses_what_the_host_would_take_for_a_protocol_error() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let mut long = song("x");
    long.title = "x".repeat(129);
    assert!(a.set_playing(SourceId(1), Some(long)).is_err());
    let mut url = song("x");
    url.art = Some(Art(b"https://i.scdn.co/image/abc".to_vec()));
    assert!(a.set_playing(SourceId(1), Some(url)).is_err());
    assert!(a.set_playing(SourceId::QUEUE, Some(song("q"))).is_err());
    assert!(a.set_playing(SourceId::QUEUE, None).is_err());
    // The guest is still in the room.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(host.state().borrow().members.contains_key(&a.me()));
}

#[tokio::test]
async fn a_song_for_an_unlisted_or_queued_share_is_dropped() {
    let (host, ticket) = host().await;
    let mut raw = RawGuest::join(&ticket, "mallory").await;
    // Not published.
    raw.send_msg(&GuestMsg::Playing(SourceId(3), Some(song("x"))))
        .await;
    // Published as the queue source: a queued track carries its title already.
    raw.send_msg(&GuestMsg::Intent(Intent::Publish(
        SourceId::QUEUE,
        mosh_core::room::SourceInfo {
            label: "q".into(),
            kind: mosh_core::room::SourceKind::File,
            remote: Default::default(),
        },
    )))
    .await;
    wait_state(&host, |s| s.is_published(key(raw.me, 255))).await;
    raw.send_msg(&GuestMsg::Playing(SourceId::QUEUE, Some(song("x"))))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(host.playing().borrow().is_empty());
    assert!(host.state().borrow().members.contains_key(&raw.me));
}

#[tokio::test]
async fn a_song_over_the_limits_ends_the_senders_session() {
    let (host, ticket) = host().await;
    for bad in [
        Playing {
            title: "x".repeat(129),
            ..song("x")
        },
        Playing {
            art: Some(Art(b"file:///home/ada/cover.jpg".to_vec())),
            ..song("x")
        },
        Playing {
            art: Some(Art(vec![0xFF; 30 * 1024])),
            ..song("x")
        },
    ] {
        let mut raw = RawGuest::join(&ticket, "mallory").await;
        raw.send_msg(&GuestMsg::Intent(info())).await;
        wait_state(&host, |s| s.is_published(key(raw.me, 1))).await;
        // `encode_frame` checks nothing, so the bad song goes out as it is.
        assert!(
            raw.try_send(&encode_frame(&GuestMsg::Playing(SourceId(1), Some(bad))))
                .await
        );
        let me = raw.me;
        wait_state(&host, |s| !s.members.contains_key(&me)).await;
        assert!(host.playing().borrow().is_empty());
    }
}

#[tokio::test]
async fn a_new_host_hears_every_members_song_again() {
    let (host, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = sharer(&host, &ticket, "bo").await;
    let k = key(b.me(), 1);
    b.set_playing(SourceId(1), Some(song("Still on"))).unwrap();
    wait_playing(&a, |s| s.contains_key(&k)).await;
    wait_playing(&b, |s| s.contains_key(&k)).await;
    // What each showed under the old host. A song heard again is a new allocation.
    let before: Vec<Arc<Playing>> = [&a, &b]
        .iter()
        .map(|r| r.playing().borrow()[&k].clone())
        .collect();
    let old = host.me();
    host.leave().await;
    // ann joined first, so she takes over, and bo restates his share and its song.
    wait_state(&a, |s| s.host == a.me() && !s.members.contains_key(&old)).await;
    for (room, before) in [&a, &b].into_iter().zip(before) {
        let shown = tokio::time::timeout(Duration::from_secs(8), async {
            let mut rx = room.playing();
            let again = |s: &Shown| s.get(&k).is_some_and(|p| !Arc::ptr_eq(p, &before));
            rx.wait_for(again).await.unwrap().clone()
        })
        .await
        .expect("the song did not come back after the host change");
        assert_eq!(title(&shown, k), Some("Still on"));
    }
}

#[tokio::test]
async fn a_flood_of_songs_never_holds_up_the_guests_other_messages() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let me = a.me();
    let k = key(me, 1);
    for n in 0..60 {
        a.set_playing(SourceId(1), Some(song(&format!("song {n}"))))
            .unwrap();
    }
    // An intent behind the flood is read at once.
    let start = Instant::now();
    a.intent(Intent::Publish(
        SourceId(2),
        SourceInfo {
            label: "two".into(),
            kind: SourceKind::System,
            remote: Default::default(),
        },
    ));
    wait_state(&host, |s| s.is_published(key(me, 2))).await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    // The newest song takes the place of those that wait, and lands within the board's limit.
    a.set_playing(SourceId(1), Some(song("last"))).unwrap();
    let shown = wait_playing(&host, |s| title(s, k) == Some("last")).await;
    assert_eq!(title(&shown, k), Some("last"));
    // Leaving behind another flood is seen at once.
    for n in 0..60 {
        a.set_playing(SourceId(1), Some(song(&format!("again {n}"))))
            .unwrap();
    }
    let start = Instant::now();
    a.leave().await;
    wait_state(&host, |s| !s.members.contains_key(&me)).await;
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn a_waiting_song_never_lands_on_a_later_share_with_the_same_id() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let me = a.me();
    let k = key(me, 1);
    // Past the burst, so the last songs wait at the host's reader.
    for n in 0..20 {
        a.set_playing(SourceId(1), Some(song(&format!("spotify {n}"))))
            .unwrap();
    }
    // The share stops, and a new one takes its id, as the app's lowest free id does.
    a.intent(Intent::Unpublish(SourceId(1)));
    a.intent(Intent::Publish(
        SourceId(1),
        SourceInfo {
            label: "firefox".into(),
            kind: SourceKind::System,
            remote: Default::default(),
        },
    ));
    wait_state(&host, |s| {
        s.members[&me]
            .sources
            .get(&SourceId(1))
            .map(|i| i.label.as_str())
            == Some("firefox")
    })
    .await;
    let shown = tokio::time::timeout(Duration::from_secs(4), async {
        let mut rx = host.playing();
        rx.wait_for(|s| title(s, k).is_some())
            .await
            .unwrap()
            .clone()
    })
    .await;
    assert!(shown.is_err(), "the old share's song showed on the new one");
}

#[tokio::test]
async fn a_song_said_after_its_share_stops_never_lands_on_a_later_share() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let me = a.me();
    let k = key(me, 1);
    // Past the burst, so a song that got through would wait at the host's reader.
    for n in 0..20 {
        a.set_playing(SourceId(1), Some(song(&format!("spotify {n}"))))
            .unwrap();
    }
    a.intent(Intent::Unpublish(SourceId(1)));
    // A watcher's read that was under way when the share stopped.
    assert!(a.set_playing(SourceId(1), Some(song("late"))).is_err());
    assert!(
        a.set_playing(SourceId(2), Some(song("never shared")))
            .is_err()
    );
    a.intent(Intent::Publish(
        SourceId(1),
        SourceInfo {
            label: "firefox".into(),
            kind: SourceKind::System,
            remote: Default::default(),
        },
    ));
    wait_state(&host, |s| {
        s.members[&me]
            .sources
            .get(&SourceId(1))
            .map(|i| i.label.as_str())
            == Some("firefox")
    })
    .await;
    let shown = tokio::time::timeout(Duration::from_secs(4), async {
        let mut rx = host.playing();
        rx.wait_for(|s| title(s, k).is_some())
            .await
            .unwrap()
            .clone()
    })
    .await;
    assert!(
        shown.is_err(),
        "a stopped share's song showed on the new one"
    );
}

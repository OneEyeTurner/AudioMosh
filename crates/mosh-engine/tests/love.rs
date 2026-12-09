//! A love for the song on stage, on real loopback endpoints: the host forwards it to the play's
//! owner only, once per member and play, and only for the play on stage. The sender and the rest
//! of the room hear nothing. Each member's `loves_current` flag reaches everyone, clears when the
//! play changes, and a new host sets it again from each member's word.

mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::SourceId;
use mosh_core::love::{Play, song_digest};
use mosh_core::playing::Playing;
use mosh_core::room::{Intent, Mode, ModeKind, SourceInfo, SourceKind};
use mosh_core::wire::GuestMsg;
use mosh_engine::{Room, RoomEvent};

/// A song change waits at most 2 s, plus a host tick and the loopback.
const LANDS: Duration = Duration::from_secs(4);
/// How long a room listens to show that no love reached it.
const QUIET: Duration = Duration::from_millis(800);

fn song(title: &str) -> Playing {
    Playing {
        title: title.into(),
        artist: "The Artist".into(),
        art: None,
        paused: false,
    }
}

/// The next love toast this room shows, skipping other events, or None within `wait`.
async fn loved(room: &Room, wait: Duration) -> Option<(String, String)> {
    tokio::time::timeout(wait, async {
        loop {
            match room.next_event().await {
                Some(RoomEvent::Loved { name, title }) => return Some((name, title)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

fn toast(name: &str, title: &str) -> Option<(String, String)> {
    Some((name.into(), title.into()))
}

/// Waits until `room` sees a play on stage that `pred` accepts.
async fn wait_play(room: &Room, mut pred: impl FnMut(Play) -> bool) -> Play {
    tokio::time::timeout(LANDS, async {
        loop {
            if let Some(p) = room.stage_plays().into_iter().find(|p| pred(*p)) {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the play never reached the stage")
}

#[tokio::test]
async fn a_love_for_a_live_song_reaches_only_its_owner_once() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    ann.intent(info());
    let k = key(ann.me(), 1);
    wait_state(&host, |s| s.is_published(k)).await;
    ann.intent(Intent::TakeStage(k));
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    let live = |p: Play| matches!(p, Play::Live { key, .. } if key == k);
    let play = wait_play(&bo, live).await;
    assert_eq!(wait_play(&host, live).await, play);
    assert_eq!(wait_play(&ann, live).await, play);

    bo.love(play);
    assert_eq!(loved(&ann, LANDS).await, toast("bo", "One"));
    // Once per member and play.
    bo.love(play);
    // The host loves too, and its love reaches the owner like any other.
    host.love(play);
    assert_eq!(loved(&ann, LANDS).await, toast("host", "One"));
    // The owner's own love only stays on its machine.
    ann.love(play);
    assert_eq!(loved(&ann, QUIET).await, None, "a second love, or my own");
    // The sender and the host learn nothing.
    assert_eq!(loved(&bo, QUIET).await, None);
    assert_eq!(loved(&host, QUIET).await, None);

    // A love that names the last song once the next is on stage is dropped.
    ann.set_playing(SourceId(1), Some(song("Two"))).unwrap();
    let next = wait_play(&bo, |p| live(p) && p != play).await;
    bo.love(play);
    assert_eq!(loved(&ann, QUIET).await, None, "not the play on stage");
    bo.love(next);
    assert_eq!(loved(&ann, LANDS).await, toast("bo", "Two"));
}

#[tokio::test]
async fn a_love_for_the_hosts_own_song_shows_on_the_host() {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    host.intent(info());
    let k = key(host.me(), 1);
    wait_state(&bo, |s| s.is_published(k)).await;
    host.intent(Intent::TakeStage(k));
    host.set_playing(SourceId(1), Some(song("Night Drive")))
        .unwrap();
    let play = wait_play(&bo, |p| matches!(p, Play::Live { key, .. } if key == k)).await;
    bo.love(play);
    assert_eq!(loved(&host, LANDS).await, toast("bo", "Night Drive"));
    host.love(play);
    assert_eq!(loved(&host, QUIET).await, None, "my own song");
    assert_eq!(loved(&bo, QUIET).await, None);
}

/// A member who takes the stage away and gives it back cannot love the same play again, neither
/// to the host as owner nor to a guest.
#[tokio::test]
async fn a_play_that_comes_back_is_not_loved_again() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    host.intent(info());
    ann.intent(info());
    let (kh, ka) = (key(host.me(), 1), key(ann.me(), 1));
    wait_state(&bo, |s| s.is_published(kh) && s.is_published(ka)).await;
    host.set_playing(SourceId(1), Some(song("Night Drive")))
        .unwrap();
    let on = |k| move |p: Play| matches!(p, Play::Live { key, .. } if key == k);

    // The host's song: Ann loves it, then takes the stage with a new song each round, which Bo
    // loves, so the host has seen another play on stage, and gives it back.
    host.intent(Intent::TakeStage(kh));
    let hosts = wait_play(&ann, on(kh)).await;
    ann.love(hosts);
    assert_eq!(loved(&host, LANDS).await, toast("ann", "Night Drive"));
    for round in 0..3 {
        let title = format!("Round {round}");
        ann.set_playing(SourceId(1), Some(song(&title))).unwrap();
        ann.intent(Intent::TakeStage(ka));
        let fresh = Play::Live {
            key: ka,
            song: song_digest(&song(&title)),
        };
        let mine = wait_play(&bo, |p| p == fresh).await;
        bo.love(mine);
        assert_eq!(loved(&ann, LANDS).await, toast("bo", &title));
        host.intent(Intent::TakeStage(kh));
        assert_eq!(wait_play(&ann, on(kh)).await, hosts);
        ann.love(hosts);
    }
    assert_eq!(loved(&host, QUIET).await, None, "the same play again");

    // Ann's song: Bo loves it, then takes the stage away and back through the host.
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    ann.intent(Intent::TakeStage(ka));
    let one = Play::Live {
        key: ka,
        song: song_digest(&song("One")),
    };
    let anns = wait_play(&bo, |p| p == one).await;
    bo.love(anns);
    assert_eq!(loved(&ann, LANDS).await, toast("bo", "One"));
    for _ in 0..3 {
        bo.intent(Intent::TakeStage(kh));
        wait_play(&bo, on(kh)).await;
        bo.love(anns);
        bo.intent(Intent::TakeStage(ka));
        assert_eq!(wait_play(&bo, on(ka)).await, anns);
        bo.love(anns);
    }
    assert_eq!(loved(&ann, QUIET).await, None, "the same play again");
}

#[tokio::test]
async fn a_love_for_a_queued_track_names_its_entry() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(&ann, |s| s.mode == Mode::Queue).await;
    ann.intent(Intent::Enqueue {
        title: "Queued Song".into(),
        duration_ms: Some(60_000),
    });
    ann.intent(Intent::Publish(
        SourceId::QUEUE,
        SourceInfo {
            label: "queue".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        },
    ));
    let play = wait_play(&bo, |p| matches!(p, Play::Queued { .. })).await;
    let Play::Queued { entry } = play else {
        unreachable!()
    };
    bo.love(Play::Queued { entry: entry + 1 });
    assert_eq!(loved(&ann, QUIET).await, None, "not the entry on stage");
    bo.love(play);
    assert_eq!(loved(&ann, LANDS).await, toast("bo", "Queued Song"));
    assert_eq!(loved(&bo, QUIET).await, None);
    assert_eq!(loved(&host, QUIET).await, None);
}

#[tokio::test]
async fn a_love_flood_is_dropped_without_ending_the_session() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let mut raw = RawGuest::join(&ticket, "raw").await;
    ann.intent(info());
    let k = key(ann.me(), 1);
    wait_state(&host, |s| s.is_published(k)).await;
    ann.intent(Intent::TakeStage(k));
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    let play = wait_play(&host, |p| matches!(p, Play::Live { .. })).await;
    // The play on stage, then plays that are not, then the one that is, many times over: more
    // than the intent burst of 250, so loves spend the sender's intent tokens.
    let limited = host.drops().intents_rate_limited;
    raw.send_msg(&GuestMsg::Love(play)).await;
    for entry in 0..400 {
        raw.send_msg(&GuestMsg::Love(Play::Queued { entry })).await;
    }
    for _ in 0..50 {
        raw.send_msg(&GuestMsg::Love(play)).await;
    }
    // The one love reaches the owner, and the raw guest is still in the room.
    assert_eq!(loved(&ann, LANDS).await, toast("raw", "One"));
    assert_eq!(loved(&ann, QUIET).await, None);
    assert!(raw.conn.close_reason().is_none());
    let cut = host.drops().intents_rate_limited - limited;
    assert!(cut >= 100, "only {cut} of 451 loves were rate-limited");
    let me = raw.me;
    assert!(host.state().borrow().members.contains_key(&me));
}

#[tokio::test]
async fn a_members_flag_reaches_everyone_and_clears_when_the_play_changes() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    ann.intent(info());
    let k = key(ann.me(), 1);
    wait_state(&host, |s| s.is_published(k)).await;
    ann.intent(Intent::TakeStage(k));
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    let live = |p: Play| matches!(p, Play::Live { key, .. } if key == k);
    let play = wait_play(&bo, live).await;
    wait_play(&host, live).await;
    let b = bo.me();
    let flag =
        move |s: &mosh_core::room::RoomState| s.members.get(&b).is_some_and(|m| m.loves_current);

    assert!(bo.love_current(Some(play)));
    for room in [&host, &ann, &bo] {
        wait_state(room, flag).await;
    }
    // The next song clears every flag, for everyone.
    ann.set_playing(SourceId(1), Some(song("Two"))).unwrap();
    for room in [&host, &ann, &bo] {
        wait_state(room, |s| s.members.values().all(|m| !m.loves_current)).await;
    }
    // Set for the new play, then cleared at the member's word.
    let next = wait_play(&bo, |p| live(p) && p != play).await;
    assert!(bo.love_current(Some(next)));
    wait_state(&ann, flag).await;
    assert!(bo.love_current(None));
    wait_state(&ann, move |s| !flag(s)).await;
}

/// True when the room lists `who` with its flag on.
fn fan(s: &mosh_core::room::RoomState, who: mosh_core::ids::MemberIdx) -> bool {
    s.members.get(&who).is_some_and(|m| m.loves_current)
}

#[tokio::test]
async fn a_new_host_drops_a_flag_for_a_stage_that_left_with_the_old_one() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    host.intent(info());
    let k = key(host.me(), 1);
    wait_state(&host, |s| s.is_published(k)).await;
    host.intent(Intent::TakeStage(k));
    host.set_playing(SourceId(1), Some(song("One"))).unwrap();
    let play = wait_play(&bo, |p| matches!(p, Play::Live { key, .. } if key == k)).await;
    let b = bo.me();
    assert!(bo.love_current(Some(play)));
    wait_state(&ann, move |s| fan(s, b)).await;
    // The host leaves with its share, so ann takes over with nothing on stage.
    host.leave().await;
    let a = ann.me();
    for room in [&ann, &bo] {
        wait_state(room, move |s| {
            s.host == a
                && s.members.len() == 2
                && s.members.values().all(|m| !m.is_away() && !m.loves_current)
        })
        .await;
    }
}

#[tokio::test]
async fn a_new_host_sets_each_flag_again_from_the_members_word() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    bo.intent(info());
    let k = key(bo.me(), 1);
    wait_state(&host, |s| s.is_published(k)).await;
    bo.intent(Intent::TakeStage(k));
    bo.set_playing(SourceId(1), Some(song("One"))).unwrap();
    let live = move |p: Play| matches!(p, Play::Live { key, .. } if key == k);
    let play = wait_play(&ann, live).await;
    wait_play(&bo, live).await;
    let (a, b) = (ann.me(), bo.me());
    // The owner may love its own song too.
    assert!(ann.love_current(Some(play)));
    assert!(bo.love_current(Some(play)));
    wait_state(&host, move |s| fan(s, a) && fan(s, b)).await;
    // Ann takes over. Her own word reaches her before bo reconnects and brings the song back, so
    // it waits for the song.
    host.leave().await;
    for room in [&ann, &bo] {
        wait_state(room, move |s| {
            s.host == a
                && s.members.len() == 2
                && s.members.values().all(|m| !m.is_away())
                && fan(s, a)
                && fan(s, b)
        })
        .await;
    }
    // A word taken back after the hand-off clears the flag.
    assert!(bo.love_current(None));
    wait_state(&ann, move |s| !fan(s, b) && fan(s, a)).await;
}

/// In Open mode a member's queue takes the stage before its owner publishes the queue source. A
/// flag for its track waits for the publish, comes on then from the member's word alone, and
/// clears when the queue runs out and the stage falls free.
#[tokio::test]
async fn a_flag_for_a_personal_queue_waits_for_its_publish_and_clears_when_it_runs_out() {
    let (host, ticket) = host().await;
    let ann = guest(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    let (a, b) = (ann.me(), bo.me());
    // A bare room has no queue task, so nothing publishes the queue source until the test does.
    ann.intent(Intent::Enqueue {
        title: "Queued Song".into(),
        duration_ms: Some(60_000),
    });
    let s = wait_state(&bo, |s| s.has_queued(a)).await;
    let entry = s.queue.iter().find(|e| e.owner == a).unwrap();
    let (id, played) = (entry.id, entry.played);
    let queue = key(a, SourceId::QUEUE.0);
    ann.intent(Intent::TakeStage(queue));
    wait_state(&host, |s| s.first_seat() == Some(queue)).await;
    wait_state(&bo, |s| s.first_seat() == Some(queue)).await;

    assert!(bo.love_current(Some(Play::Queued { entry: id })));
    tokio::time::sleep(QUIET).await;
    assert!(
        !fan(&host.state().borrow(), b),
        "no flag before the publish"
    );
    ann.intent(Intent::Publish(
        SourceId::QUEUE,
        SourceInfo {
            label: "queue".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        },
    ));
    for room in [&host, &ann, &bo] {
        wait_state(room, |s| fan(s, b)).await;
    }
    ann.intent(Intent::TrackEnded { id, play: played });
    for room in [&host, &ann, &bo] {
        wait_state(room, |s| {
            s.queue.is_empty() && s.first_seat().is_none() && !fan(s, b)
        })
        .await;
    }
}

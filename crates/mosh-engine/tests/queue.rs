//! `Session::enqueue` and queue playback against real rooms on loopback. No audio device opens.
mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::wavcheck::{self, write_tone};
use common::*;
use mosh_core::ids::SourceId;
use mosh_core::room::{Intent, ModeKind, SourceInfo, SourceKind};
use mosh_core::wire::MAX_SOURCES_PER_MEMBER;
use mosh_engine::{Listen, Output, RoomTicket, Session, SourceInput};

const QUEUE: SourceId = SourceId(255);

/// A scratch directory that goes away with the test.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("mosh-queue-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn tone(&self, name: &str, hz: f64, secs: f64) -> PathBuf {
        let path = self.0.join(name);
        write_tone(&path, hz, secs);
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn queue_session() -> (Session, RoomTicket) {
    let (room, ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    (s, ticket)
}

async fn sent(s: &Session) -> u64 {
    s.stats().packets_sent
}

#[tokio::test]
async fn entries_play_in_order_on_one_source_that_never_leaves_the_stage() {
    let dir = Dir::new("order");
    let (s, _t) = queue_session().await;
    let me = s.room().me();
    let mut rx = s.room().state();
    // Records every state the room passes through while the queue holds entries.
    let watcher = tokio::spawn(async move {
        let mut seen = Vec::new();
        loop {
            let st = rx.borrow_and_update().clone();
            let label = st
                .members
                .get(&me)
                .and_then(|m| m.sources.get(&QUEUE))
                .map(|i| (i.label.clone(), i.kind));
            seen.push((st.queue.len(), st.stage, label));
            if rx.changed().await.is_err() {
                return seen;
            }
        }
    });
    s.enqueue(dir.tone("first song.wav", 440.0, 0.5))
        .await
        .unwrap();
    s.enqueue(dir.tone("second song.wav", 660.0, 0.5))
        .await
        .unwrap();
    wait_state(s.room(), |st| st.queue.is_empty() && st.next_queue_id == 2).await;
    wait_state(s.room(), |st| !st.members[&me].sources.contains_key(&QUEUE)).await;
    let n = sent(&s).await;
    // 1 s of audio in 20 ms frames, give or take the pacing at both ends.
    assert!((48..=52).contains(&n), "{n} packets for 1 s");
    s.close().await;
    let seen = watcher.await.unwrap();

    let labels: Vec<_> = seen
        .iter()
        .filter_map(|(_, _, l)| l.clone())
        .map(|(l, k)| {
            assert_eq!(k, SourceKind::File);
            l
        })
        .fold(Vec::new(), |mut v, l| {
            if v.last() != Some(&l) {
                v.push(l);
            }
            v
        });
    assert_eq!(labels, ["first song", "second song"]);
    let on_stage = Some(key(me, 255));
    let first = seen
        .iter()
        .position(|s| s.1 == on_stage)
        .expect("never on stage");
    assert!(seen.len() > 6, "{seen:?}");
    let last_nonempty = seen.iter().rposition(|s| s.0 > 0).unwrap();
    assert!(
        seen[first..=last_nonempty].iter().all(|s| s.1 == on_stage),
        "the stage left the queue source between tracks: {:?}",
        &seen[first..=last_nonempty]
    );
}

#[tokio::test]
async fn a_skip_stops_playback_at_once() {
    let dir = Dir::new("skip");
    let (s, _t) = queue_session().await;
    s.enqueue(dir.tone("long.wav", 440.0, 30.0)).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while sent(&s).await < 10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the file never played");
    s.room().intent(Intent::Skip);
    wait_state(s.room(), |st| st.queue.is_empty()).await;
    // A frame already on its way may still count.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let stopped = sent(&s).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        sent(&s).await,
        stopped,
        "packets kept coming after the skip"
    );
    wait_state(s.room(), |st| {
        !st.members[&s.room().me()].sources.contains_key(&QUEUE)
    })
    .await;
    s.close().await;
}

#[tokio::test]
async fn removing_the_playing_entry_plays_my_next_one() {
    let dir = Dir::new("remove");
    let (s, _t) = queue_session().await;
    s.enqueue(dir.tone("one.wav", 440.0, 30.0)).await.unwrap();
    s.enqueue(dir.tone("two.wav", 660.0, 30.0)).await.unwrap();
    let first = wait_state(s.room(), |st| st.queue.len() == 2).await.queue[0].id;
    wait_state(s.room(), |st| st.stage.is_some()).await;
    s.room().intent(Intent::RemoveQueued(first));
    wait_state(s.room(), |st| {
        st.queue.len() == 1
            && st.members[&s.room().me()]
                .sources
                .get(&QUEUE)
                .is_some_and(|i| i.label == "two")
    })
    .await;
    let before = sent(&s).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(sent(&s).await > before + 5, "the second file never played");
    s.close().await;
}

#[tokio::test]
async fn a_queue_outside_queue_mode_waits_and_plays_when_the_mode_changes() {
    let dir = Dir::new("mode");
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    s.enqueue(dir.tone("wait.wav", 440.0, 30.0)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sent(&s).await, 0, "played in Open mode");
    assert!(
        !s.room().state().borrow().members[&s.room().me()]
            .sources
            .contains_key(&QUEUE)
    );
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    wait_state(s.room(), |st| st.stage.is_some()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(sent(&s).await > 3);
    // Leaving Queue mode stops it again.
    s.room().intent(Intent::SetMode(ModeKind::Open));
    wait_state(s.room(), |st| st.stage.is_none()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let n = sent(&s).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sent(&s).await, n);
    s.close().await;
}

#[tokio::test]
async fn a_guests_file_plays_to_the_host_and_the_path_stays_home() {
    let dir = Dir::new("guest");
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None).unwrap();
    let path = dir.tone("guest song.wav", 440.0, 0.6);
    g.enqueue(&path).await.unwrap();
    let st = wait_state(h.room(), |st| st.next_queue_id > 0).await;
    // Nothing in the room state names the path.
    assert!(!format!("{st:?}").contains(path.to_str().unwrap()));
    wait_state(h.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    assert!(h.stats().packets_received > 20, "the host heard nothing");
    assert!(g.stats().packets_sent > 20);
    h.close().await;
    g.close().await;
}

#[tokio::test]
async fn a_file_that_cannot_play_is_refused_before_anything_is_sent() {
    let dir = Dir::new("bad");
    let (s, _t) = queue_session().await;
    let junk = dir.0.join("junk.wav");
    std::fs::write(&junk, b"not audio").unwrap();
    for bad in [junk, dir.0.join("missing.wav")] {
        let e = s.enqueue(bad).await.unwrap_err();
        assert!(e.to_string().contains("cannot queue"), "{e:#}");
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(s.room().state().borrow().queue.is_empty());
    s.close().await;
}

#[tokio::test]
async fn a_member_with_8_sources_skips_its_track_at_once() {
    let dir = Dir::new("full");
    let (s, _t) = queue_session().await;
    for i in 0..MAX_SOURCES_PER_MEMBER as u8 {
        let info = SourceInfo {
            label: format!("tone {i}"),
            kind: SourceKind::System,
        };
        s.publish(SourceId(i), info, SourceInput::Tone { hz: 440.0 })
            .await
            .unwrap();
    }
    let start = Instant::now();
    s.enqueue(dir.tone("full.wav", 440.0, 30.0)).await.unwrap();
    let st = wait_state(s.room(), |st| st.queue.is_empty()).await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "skipped after {:?}",
        start.elapsed()
    );
    assert!(!st.members[&s.room().me()].sources.contains_key(&QUEUE));
    s.close().await;
}

#[tokio::test]
async fn whoever_queued_a_track_hears_it_but_not_their_live_share() {
    let dir = Dir::new("owner");
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let wav = dir.0.join("owner.wav");
    let g = Session::start(guest(&ticket, "guest").await, Output::Wav(wav.clone())).unwrap();
    g.listen(Listen::Mix);
    let live = SourceInfo {
        label: "my apps".into(),
        kind: SourceKind::Apps,
    };
    g.publish(SourceId(0), live, SourceInput::Tone { hz: 660.0 })
        .await
        .unwrap();
    g.enqueue(dir.tone("mine.wav", 440.0, 1.0)).await.unwrap();
    wait_state(h.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    g.close().await;
    h.close().await;
    let w = wavcheck::read(&wav);
    let (song, share) = (w.amplitude_at(440.0), w.amplitude_at(660.0));
    assert!(
        song > 0.05 && share < 0.005,
        "song {song:.4}, live share {share:.4}"
    );
}

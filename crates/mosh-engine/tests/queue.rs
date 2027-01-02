//! `Session::enqueue` and queue playback against real rooms on loopback. No audio device opens.
mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::stalls::Stalls;
use common::wavcheck::{self, write_tone};
use common::*;
use mosh_core::ids::SourceId;
use mosh_core::latency::Buffer;
use mosh_core::room::{
    Effects, Intent, ModeKind, Reject, Repeat, RoomState, SourceInfo, SourceKind,
};
use mosh_core::wire::{MAX_QUEUE, MAX_SOURCES_PER_MEMBER};
use mosh_engine::{Listen, Output, Room, RoomEvent, RoomTicket, Session, SourceInput};

const QUEUE: SourceId = SourceId(255);
/// Packets of silence ahead of the first of a member's tracks in a row, in a room on loopback.
const SILENT: u64 = mosh_audio::codec::JOIN_PACKETS as u64 + 2;

/// Bounds a wait for something that must come, and is no claim about speed. Every play opens its
/// file, and the disk of a Windows CI runner has held that up for 4 s (2026-12-09, 2026-12-29),
/// which with the play itself passes [`WAIT`]. Under nextest's 120 s, so the panic still names
/// the wait.
const PLAY_WAIT: Duration = Duration::from_secs(60);

/// [`common::wait_state`] with room for a play whose file opens late.
async fn wait_state(room: &Room, pred: impl FnMut(&RoomState) -> bool) -> RoomState {
    wait_within(room, PLAY_WAIT, pred).await
}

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
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    (s, ticket)
}

async fn sent(s: &Session) -> u64 {
    s.stats().packets_sent
}

/// Waits until the session has sent more than `n` packets. A slow runner can take hundreds of
/// milliseconds to open a file and send its first frames, so a positive check never uses a fixed sleep.
async fn sent_over(s: &Session, n: u64, what: &str) {
    tokio::time::timeout(PLAY_WAIT, async {
        while sent(s).await <= n {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect(what);
}

#[tokio::test]
async fn entries_play_in_order_on_one_source_that_never_leaves_the_stage() {
    let dir = Dir::new("order");
    let (s, _t) = queue_session().await;
    let me = s.room().me();
    let mut rx = s.room().state();
    let watcher = tokio::spawn(async move {
        let mut seen = Vec::new();
        loop {
            let st = rx.borrow_and_update().clone();
            let label = st
                .members
                .get(&me)
                .and_then(|m| m.sources.get(&QUEUE))
                .map(|i| (i.label.clone(), i.kind));
            seen.push((st.queue.len(), st.first_seat(), label));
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
    // One wait for each track's end, so each covers one track and its round trip, as in
    // `a_track_set_to_repeat_plays_that_many_more_times`.
    wait_state(s.room(), |st| st.queue.first().is_some_and(|e| e.id != 0)).await;
    wait_state(s.room(), |st| st.queue.is_empty() && st.next_queue_id == 2).await;
    wait_state(s.room(), |st| !st.members[&me].sources.contains_key(&QUEUE)).await;
    let n = sent(&s).await - SILENT;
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
    sent_over(&s, 9, "the file never played").await;
    let head = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::Skip(head));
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
    wait_state(s.room(), |st| st.first_seat().is_some()).await;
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
    sent_over(&s, before + 5, "the second file never played").await;
    s.close().await;
}

#[tokio::test]
async fn a_queue_off_stage_waits_and_plays_when_the_mode_changes() {
    let dir = Dir::new("mode");
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.enqueue(dir.tone("wait.wav", 440.0, 30.0)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sent(&s).await, 0, "played in Open mode off stage");
    assert!(
        !s.room().state().borrow().members[&s.room().me()]
            .sources
            .contains_key(&QUEUE)
    );
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    wait_state(s.room(), |st| st.first_seat().is_some()).await;
    sent_over(&s, 3, "never played in Queue mode").await;
    // Back in Open mode my queue holds the stage while it has a track, so the track plays on.
    s.room().intent(Intent::SetMode(ModeKind::Open));
    wait_state(s.room(), |st| st.mode == mosh_core::room::Mode::Open).await;
    let n = sent(&s).await;
    sent_over(&s, n + 3, "stopped when the room went back to Open").await;
    let st = s.room().state().borrow().clone();
    s.room().intent(Intent::RemoveQueued(st.queue[0].id));
    wait_state(s.room(), |st| st.first_seat().is_none() && st.claimable).await;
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
    // `Output::None` subscribes to nothing, so the host would hear nothing.
    let h = Session::start(room, Output::Wav(dir.0.join("host.wav")))
        .await
        .unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let path = dir.tone("guest song.wav", 440.0, 0.6);
    g.enqueue(&path).await.unwrap();
    let st = wait_state(h.room(), |st| st.next_queue_id > 0).await;
    assert!(!format!("{st:?}").contains(path.to_str().unwrap()));
    wait_state(h.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    assert!(h.stats().packets_received > 20, "the host heard nothing");
    assert!(g.stats().packets_sent > 20);
    h.close().await;
    g.close().await;
}

/// A full command queue drops a guest's `TrackEnded`. The owner must send it again, or the
/// finished track holds the head until someone skips.
#[tokio::test]
async fn a_lost_track_end_is_sent_again() {
    let dir = Dir::new("lost-end");
    let (h, ticket) = host().await;
    h.intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(dir.tone("short.wav", 440.0, 0.3)).await.unwrap();
    sent_over(&g, 0, "the file never played").await;
    // The test runtime has one thread, so blocking it stops the guest's control task from
    // draining the full queue while the playback thread, which runs on its own, ends the track.
    // A slow runner can end the track after the block, which only makes the test pass weakly.
    while g.room().subscribe(Vec::new()) {}
    std::thread::sleep(Duration::from_millis(1500));
    wait_state(&h, |st| st.queue.is_empty()).await;
    g.close().await;
}

/// The app queues up to `MAX_QUEUE` files in one go, each once the host lists the one before, and
/// stops at the first refusal. A guest alone with the host has the largest share of the queue,
/// half of it. On loopback that pace is the fastest a batch goes, and the host's intent limit must
/// pass the whole share.
#[tokio::test]
async fn a_full_share_of_files_gets_past_the_intent_limit() {
    let dir = Dir::new("batch");
    let (h, ticket) = host().await;
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let path = dir.tone("tiny.wav", 440.0, 0.05);
    let share = MAX_QUEUE / 2;
    for _ in 0..share {
        g.enqueue(&path).await.unwrap();
    }
    let full = g.enqueue(&path).await.unwrap_err();
    assert_eq!(
        full.downcast_ref(),
        Some(&Reject::QueueShareFull),
        "{full:#}"
    );
    assert_eq!(h.state().borrow().queue.len(), share);
    assert_eq!(h.drops().intents_rate_limited, 0);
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

/// The refusals `room` has shown since the last call. The host shows each before it applies the
/// next intent, so once a state holds an intent, every refusal ahead of it is here.
async fn refusals(room: &Room) -> Vec<Reject> {
    let mut refused = Vec::new();
    // `timeout` polls for an event before it looks at the time, so zero takes only those here.
    while let Ok(Some(event)) = tokio::time::timeout(Duration::ZERO, room.next_event()).await {
        if let RoomEvent::Rejected(reject) = event {
            refused.push(reject);
        }
    }
    refused
}

/// The app knows a ninth source is refused, so it removes the track instead of asking for one and
/// waiting `PUBLISH_WAIT` for a source that never comes.
#[tokio::test]
async fn a_member_with_8_sources_skips_its_track_at_once() {
    let dir = Dir::new("full");
    let (s, _t) = queue_session().await;
    for i in 0..MAX_SOURCES_PER_MEMBER as u8 {
        let info = SourceInfo {
            label: format!("tone {i}"),
            kind: SourceKind::System,
            remote: Default::default(),
        };
        s.publish(SourceId(i), info, SourceInput::Tone { hz: 440.0 })
            .await
            .unwrap();
    }
    s.enqueue(dir.tone("full.wav", 440.0, 30.0)).await.unwrap();
    let st = wait_state(s.room(), |st| st.queue.is_empty()).await;
    assert_eq!(refusals(s.room()).await, [], "asked for a ninth source");
    assert!(!st.members[&s.room().me()].sources.contains_key(&QUEUE));

    // A looping track that cannot play leaves too, rather than coming straight back.
    s.room().intent(Intent::SetMode(ModeKind::Open));
    s.enqueue(dir.tone("loop.wav", 440.0, 30.0)).await.unwrap();
    let id = wait_state(s.room(), |st| st.queue.len() == 1).await.queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Loop,
    });
    wait_state(s.room(), |st| {
        st.queue.first().is_some_and(|e| e.repeat == Repeat::Loop)
    })
    .await;
    let epoch = s.room().state().borrow().epoch;
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let st = wait_state(s.room(), |st| st.queue.is_empty()).await;
    assert_eq!(refusals(s.room()).await, [], "asked for a ninth source");
    assert!(st.epoch - epoch < 10, "{} state changes", st.epoch - epoch);
    s.close().await;
}

#[tokio::test]
async fn whoever_queued_a_track_hears_it_but_not_their_live_share() {
    let dir = Dir::new("owner");
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).await.unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let wav = dir.0.join("owner.wav");
    let g = Session::start(guest(&ticket, "guest").await, Output::Wav(wav.clone()))
        .await
        .unwrap();
    g.listen(Listen::Mix);
    let live = SourceInfo {
        label: "my apps".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    g.publish(SourceId(0), live, SourceInput::Tone { hz: 660.0 })
        .await
        .unwrap();
    g.enqueue(dir.tone("mine.wav", 440.0, 1.0)).await.unwrap();
    wait_state(h.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    g.close().await;
    h.close().await;
    let w = wavcheck::read(&wav);
    // Each tone where it is loudest, over 100 ms windows. The song fills one second of a
    // recording whose length varies, and it plays levelled, at about 0.13.
    let loudest = |hz: f64| {
        let windows = w.samples.as_chunks::<9_600>().0.iter();
        let level = |c: &[f32; 9_600]| {
            wavcheck::Wav {
                samples: c.to_vec(),
            }
            .amplitude_at(hz)
        };
        windows.map(level).fold(0.0, f64::max)
    };
    let (song, share) = (loudest(440.0), loudest(660.0));
    // The 20-cycle blocks leak about 4% of the song into the 660 Hz reading. A share the owner
    // heard would read louder than the song.
    assert!(
        song > 0.05 && share < song / 10.0,
        "song {song:.4}, live share {share:.4}"
    );
}

/// Whether each 10 ms window of the left channel is louder than -26 dBFS.
fn loud_windows(w: &wavcheck::Wav) -> Vec<bool> {
    let l = w.left();
    let loud = |c: &[f32]| c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32 > 0.05f32.powi(2);
    l.as_chunks::<480>()
        .0
        .iter()
        .map(|c| loud(&c[..]))
        .collect()
}

/// Milliseconds of the left channel louder than -26 dBFS, in 10 ms windows.
fn sounding_ms(w: &wavcheck::Wav) -> usize {
    loud_windows(w).iter().filter(|&&l| l).count() * 10
}

/// The frequency of the longest stretch with no quiet 10 ms window, and its length in ms. A
/// slow runner's recording can drop out, and a gap would count as time without crossings.
fn steady_hz(w: &wavcheck::Wav) -> (f64, usize) {
    let (mut best, mut start) = ((0, 0), 0);
    for (i, loud) in loud_windows(w).into_iter().chain([false]).enumerate() {
        if !loud {
            if i - start > best.1 - best.0 {
                best = (start, i);
            }
            start = i + 1;
        }
    }
    // Leave out the edge windows, which hold the fade in or out of a gap.
    let (from, to) = ((best.0 + 1) * 480, best.1.saturating_sub(1) * 480);
    let run = wavcheck::Wav {
        samples: w.samples[from * 2..to.max(from) * 2].to_vec(),
    };
    (run.frequency(0), (best.1 - best.0) * 10)
}

/// A guest's track set to play twice more reaches the host three times: 440 Hz for three times
/// its length, then the entry leaves the queue.
#[tokio::test]
async fn a_track_set_to_repeat_plays_that_many_more_times() {
    let dir = Dir::new("repeat");
    let (room, ticket) = host().await;
    let wav = dir.0.join("host.wav");
    let h = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(dir.tone("song.wav", 440.0, 1.2)).await.unwrap();
    let id = g.room().state().borrow().queue[0].id;
    g.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Times(2),
    });
    // One wait for each play's end, so each covers one play and its round trip. A wait over two
    // plays had too little margin on a slow macOS runner.
    for play in 1..=2 {
        wait_state(h.room(), |st| {
            st.queue.first().is_some_and(|e| e.played == play)
        })
        .await;
    }
    let st = wait_state(h.room(), |st| st.queue.is_empty()).await;
    assert_eq!(st.next_queue_id, 1, "no new entry was queued");
    // 60 packets a play, three plays, and no silence between them.
    let n = sent(&g).await - SILENT;
    assert!(
        (178..=182).contains(&n),
        "{n} packets for three 1.2 s plays"
    );
    // The tail after the last play reaches the host before it closes.
    tokio::time::sleep(Duration::from_millis(400)).await;
    g.close().await;
    h.close().await;
    let w = wavcheck::read(&wav);
    let (hz, run) = steady_hz(&w);
    assert!(run >= 500, "no steady tone: the longest is {run} ms");
    assert!((hz - 440.0).abs() < 2.5, "{hz} Hz"); // drift correction may shift it 0.5%
    // A slow runner's recording can drop out, so the time heard is only checked loosely: more
    // than two plays and no more than three.
    let ms = sounding_ms(&w);
    assert!(
        (2600..=3800).contains(&ms),
        "{ms} ms of tone for three 1.2 s plays"
    );
}

/// Loop plays the head again with no one else queued, until its owner turns it off. Each play
/// is a new play of the same entry, so the sender plays the whole file every time.
#[tokio::test]
async fn a_looping_track_plays_until_it_is_turned_off() {
    let dir = Dir::new("loop");
    let (s, _t) = queue_session().await;
    s.enqueue(dir.tone("loop.wav", 440.0, 0.6)).await.unwrap();
    let id = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Loop,
    });
    // One wait for each play's end, as in `a_track_set_to_repeat_plays_that_many_more_times`.
    for play in 1..=2 {
        wait_state(s.room(), |st| {
            st.queue.first().is_some_and(|e| e.played >= play)
        })
        .await;
    }
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Off,
    });
    // The play that is on when the host takes the Off is the last. That is this one, or the next
    // when this one's end was on its way to the host ahead of the Off.
    let on = s.room().state().borrow().queue.first().map(|e| e.played);
    let st = wait_state(s.room(), |st| {
        if let (Some(on), Some(e)) = (on, st.queue.first()) {
            assert!(e.played <= on + 1, "play {} began after the Off", e.played);
        }
        st.queue.is_empty()
    })
    .await;
    assert_eq!(st.next_queue_id, 1);
    let n = sent(&s).await - SILENT;
    // 30 packets a play, with no silence between them; turning it off lets the play that is on finish.
    let whole = n % 30 <= 2 || n % 30 >= 28;
    assert!(n >= 88 && whole, "{n} packets for whole plays of 0.6 s");
    s.close().await;
}

/// A looping entry whose file is gone at its turn leaves the queue instead of trying again.
#[tokio::test]
async fn a_looping_file_that_cannot_open_leaves_the_queue() {
    let dir = Dir::new("loop-gone");
    let (s, _t) = queue_session().await;
    s.room().intent(Intent::SetMode(ModeKind::Open));
    let path = dir.tone("gone.wav", 440.0, 0.5);
    s.enqueue(&path).await.unwrap();
    let id = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Loop,
    });
    wait_state(s.room(), |st| {
        st.queue.first().is_some_and(|e| e.repeat == Repeat::Loop)
    })
    .await;
    std::fs::remove_file(&path).unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let st = wait_state(s.room(), |st| st.queue.is_empty()).await;
    assert_eq!(st.queue.len(), 0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sent(&s).await, 0, "nothing played");
    s.close().await;
}

/// A FIFO with no writer: an `open` for reading blocks on it, as on a dead network share.
#[cfg(unix)]
struct Fifo(PathBuf);

#[cfg(unix)]
impl Fifo {
    fn new(path: PathBuf) -> Fifo {
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        Fifo(path)
    }

    /// Lets every reader go: one that waits in `open`, and one that opens later. Each is fed
    /// zeros until it gives the file up as no audio, and a later `open` finds no file. It does
    /// not close the FIFO to send them EOF: macOS hands EOF to one waiting reader and clears it,
    /// so of the measurer and the playback thread one would wait for good.
    fn release(&self) {
        // Opening for read and write never blocks, and with it open, opening to write does not.
        let Ok(both) = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&self.0)
        else {
            return; // released already
        };
        let writer = std::fs::File::options().write(true).open(&self.0);
        let _ = std::fs::remove_file(&self.0);
        drop(both);
        // The write fails once the last reader has closed.
        if let Ok(mut writer) = writer {
            while std::io::Write::write_all(&mut writer, &[0; 4096]).is_ok() {}
        }
    }
}

/// A test that fails leaves a playback thread in `open`, and the runtime waits for that thread
/// when it shuts down. Without this the test would hang instead of failing.
#[cfg(unix)]
impl Drop for Fifo {
    fn drop(&mut self) {
        self.release();
    }
}

/// A skip leaves the playback thread stuck in `open` on a FIFO with no writer, as a dead network
/// share would. `close` must not return while that thread still holds the room.
#[cfg(unix)]
#[tokio::test]
async fn close_leaves_no_ghost_member_behind_a_stuck_track() {
    let dir = Dir::new("stuck");
    let wav = dir.tone("real.wav", 440.0, 1.0);
    let stuck = std::sync::Arc::new(Fifo::new(dir.0.join("stuck.wav")));
    let fifo = stuck.0.clone();
    // Serves the WAV to `enqueue`, then no writer is left, so the playback thread's open blocks.
    let served = std::thread::spawn({
        let (f, bytes) = (fifo.clone(), std::fs::read(&wav).unwrap());
        move || {
            let mut w = std::fs::OpenOptions::new().write(true).open(f).unwrap();
            std::io::Write::write_all(&mut w, &bytes)
        }
    });
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).await.unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(&fifo).await.unwrap();
    let _ = served.join();
    wait_state(h.room(), |st| {
        st.first_seat().is_some_and(|k| k.source == QUEUE)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let head = h.room().state().borrow().queue[0].id;
    h.room().intent(Intent::Skip(head));
    wait_state(g.room(), |st| st.queue.is_empty()).await;
    let unstick = std::thread::spawn({
        // Weak, so a test that fails from here on still releases the FIFO as it unwinds.
        let stuck = std::sync::Arc::downgrade(&stuck);
        move || {
            std::thread::sleep(Duration::from_secs(1));
            if let Some(stuck) = stuck.upgrade() {
                stuck.release();
            }
        }
    });
    g.close().await;
    let gone = tokio::time::timeout(
        Duration::from_millis(500),
        wait_state(h.room(), |st| st.members.len() == 1),
    )
    .await;
    unstick.join().unwrap();
    assert!(gone.is_ok(), "close returned while the guest stayed listed");
    h.close().await;
}

const NIGHTCORE: Effects = Effects {
    speed: 125,
    ..Effects::NONE
};

/// An octave up at the same speed: the pitch apart from the speed.
const OCTAVE_UP: Effects = Effects {
    pitch: Some(12),
    ..Effects::NONE
};

/// The frequency of each 100 ms of the recording that sounds all through, in order. A slow
/// runner's recording can drop out, and windows with a gap are left out rather than misread. A
/// gap shorter than 10 ms can still hide in one, so checks ask most windows, not all.
fn window_hz(w: &wavcheck::Wav) -> Vec<f64> {
    let loud = loud_windows(w);
    loud.as_chunks::<10>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, c)| c.iter().all(|&l| l))
        .map(|(i, _)| {
            let from = i * 4800;
            let part = wavcheck::Wav {
                samples: w.samples[from * 2..(from + 4800) * 2].to_vec(),
            };
            part.frequency(0)
        })
        .collect()
}

/// Whether `hz` is `want`, give or take the 0.5% drift correction may shift it.
fn near(hz: f64, want: f64) -> bool {
    (hz - want).abs() < want * 0.006
}

/// A guest's 2 s 440 Hz track set to Nightcore reaches the host as 550 Hz for 1.6 s.
#[tokio::test]
async fn a_track_with_effects_reaches_the_room_with_them() {
    let dir = Dir::new("nightcore");
    let (room, ticket) = host().await;
    let wav = dir.0.join("host.wav");
    let h = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(dir.tone("song.wav", 440.0, 2.0)).await.unwrap();
    let id = g.room().state().borrow().queue[0].id;
    g.room().intent(Intent::SetEffects {
        id,
        effects: NIGHTCORE,
    });
    wait_state(h.room(), |st| {
        st.queue.first().is_some_and(|e| e.effects == NIGHTCORE)
    })
    .await;
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    wait_state(h.room(), |st| st.queue.is_empty()).await;
    // 2 s at 1.25 times is 1.6 s: 80 packets, not 100.
    let n = sent(&g).await - SILENT;
    assert!((79..=81).contains(&n), "{n} packets");
    tokio::time::sleep(Duration::from_millis(400)).await;
    g.close().await;
    h.close().await;
    let hz = window_hz(&wavcheck::read(&wav));
    let right = hz.iter().filter(|&&f| near(f, 550.0)).count();
    assert!(right >= 8 && right * 5 >= hz.len() * 4, "{hz:.1?}");
    assert!(
        !hz.iter().any(|&f| near(f, 440.0)),
        "the tone as it is: {hz:.1?}"
    );
}

/// A guest's 2 s 440 Hz track an octave up, apart from its speed, reaches the host as 880 Hz for
/// the same 2 s.
#[tokio::test]
async fn a_pitch_apart_from_the_speed_reaches_the_room_at_the_same_length() {
    let dir = Dir::new("octave");
    let (room, ticket) = host().await;
    let wav = dir.0.join("host.wav");
    let h = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(dir.tone("song.wav", 440.0, 2.0)).await.unwrap();
    let id = g.room().state().borrow().queue[0].id;
    g.room().intent(Intent::SetEffects {
        id,
        effects: OCTAVE_UP,
    });
    wait_state(h.room(), |st| {
        st.queue.first().is_some_and(|e| e.effects == OCTAVE_UP)
    })
    .await;
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    wait_state(h.room(), |st| st.queue.is_empty()).await;
    // 2 s at the same speed: 100 packets.
    let n = sent(&g).await - SILENT;
    assert!((99..=101).contains(&n), "{n} packets");
    tokio::time::sleep(Duration::from_millis(400)).await;
    g.close().await;
    h.close().await;
    let hz = window_hz(&wavcheck::read(&wav));
    let right = hz.iter().filter(|&&f| near(f, 880.0)).count();
    assert!(right >= 10 && right * 5 >= hz.len() * 4, "{hz:.1?}");
    assert!(
        !hz.iter().any(|&f| near(f, 440.0)),
        "the tone as it is: {hz:.1?}"
    );
}

/// Effects set while a track plays take over from the next frame: 440 Hz, then 550 Hz.
#[tokio::test]
async fn effects_change_while_the_track_plays() {
    let dir = Dir::new("midway");
    let (room, ticket) = host().await;
    let wav = dir.0.join("host.wav");
    let h = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    g.enqueue(dir.tone("song.wav", 440.0, 4.0)).await.unwrap();
    let id = g.room().state().borrow().queue[0].id;
    sent_over(&g, SILENT + 99, "half the file").await;
    let half = sent(&g).await - SILENT;
    // The host may change a guest's track too.
    h.room().intent(Intent::SetEffects {
        id,
        effects: NIGHTCORE,
    });
    wait_state(h.room(), |st| st.queue.is_empty()).await;
    // What was left plays 1.25 times as fast: about 180 packets in all, not 200.
    let n = sent(&g).await - SILENT;
    let left = 200 - half;
    let want = half + left * 4 / 5;
    assert!(
        n.abs_diff(want) <= 3,
        "{n} packets, {half} before the change"
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    g.close().await;
    h.close().await;
    let hz = window_hz(&wavcheck::read(&wav));
    let at = hz.iter().position(|&f| near(f, 550.0));
    let at = at.unwrap_or_else(|| panic!("no 550 Hz: {hz:.1?}"));
    let (before, after) = hz.split_at(at);
    assert!(
        before.iter().filter(|&&f| near(f, 440.0)).count() >= 8,
        "{hz:.1?}"
    );
    assert!(
        after.iter().filter(|&&f| near(f, 550.0)).count() >= 8,
        "{hz:.1?}"
    );
    assert!(
        !after.iter().any(|&f| near(f, 440.0)),
        "440 Hz came back: {hz:.1?}"
    );
}

/// In Queue mode a live share holds the stage while the queue is empty: the room hears it before
/// the first track, the track takes the stage, and the share comes back when the last track ends.
///
/// A run that passes only once a freeze of this process is discounted runs again, up to three
/// times, and the test passes only on a run within the plain bounds. The engine waits until fixed
/// times, so a freeze that lands inside one of its waits would hide a delay of the engine's.
#[tokio::test]
async fn the_room_hears_a_live_share_again_after_the_last_track() {
    let mut frozen = Vec::new();
    for _ in 0..3 {
        let discounted = share_back_after_the_last_track().await;
        if discounted.is_empty() {
            return;
        }
        frozen.push(discounted);
    }
    panic!("every run passed only with a freeze discounted: {frozen:#?}");
}

/// One run of the test above. Panics on a fault the freezes cannot explain, and returns each
/// silence over its bound that passed only with a freeze of this process discounted.
async fn share_back_after_the_last_track() -> Vec<String> {
    let dir = Dir::new("fallback");
    let (h, ticket) = queue_session().await;
    let me = h.room().me();
    let share = key(me, 0);
    let wav = dir.0.join("fallback.wav");
    let stalls = Stalls::watch();
    let room = guest(&ticket, "guest").await;
    // The WAV's clock starts with the session: each packet lands at the time it arrived, from here.
    let opened = Instant::now();
    let g = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    let started = Instant::now();
    let live = SourceInfo {
        label: "my apps".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    h.publish(SourceId(0), live, SourceInput::Tone { hz: 660.0 })
        .await
        .unwrap();
    let st = wait_state(g.room(), |st| st.first_seat() == Some(share)).await;
    assert_eq!(st.fallback, Some(share), "an empty queue stages the share");
    tokio::time::sleep(Duration::from_millis(600)).await;

    h.enqueue(dir.tone("song.wav", 440.0, 1.0)).await.unwrap();
    wait_state(g.room(), |st| st.first_seat() == Some(key(me, 255))).await;
    // When the host moved the stage back, and when the guest saw it, on the file's clock: a
    // failure says where the time went.
    wait_state(h.room(), |st| {
        st.queue.is_empty() && st.first_seat() == Some(share)
    })
    .await;
    let host_back = Instant::now();
    let st = wait_state(g.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    let guest_back = Instant::now();
    assert_eq!(
        st.first_seat(),
        Some(share),
        "the share holds the stage again"
    );
    let back = started.elapsed();
    stalls.sleep(Duration::from_millis(1500)).await;
    let st = g.room().state().borrow().clone();
    assert_eq!(st.first_seat(), Some(share), "and keeps it");
    assert!(matches!(st.mode, mosh_core::room::Mode::Queue));
    g.close().await;
    h.close().await;

    // Where the track ended and the share came back, read from the file in 100 ms windows. A
    // runner that froze this process stretched any silence by as long as it was frozen, which is
    // not the engine's doing. Each silence discounts the freezes from `LEAD` before it to its end:
    // the guest's jitter buffer plays on for 200 ms into a freeze, and the owner holds a track's
    // end 250 ms (`latency::tail_ms`) or a little more after its last frame. A silence over its bound, `RETURN` for the switch
    // back and `GAP` after it, passes only by that discount, and the test then runs again.
    const RETURN: Duration = Duration::from_millis(600);
    const GAP: Duration = Duration::from_millis(100);
    const LEAD: Duration = Duration::from_millis(300);
    let at = |frame: usize| opened + Duration::from_secs_f64(frame as f64 / wavcheck::RATE);
    let frozen =
        |frames: std::ops::Range<usize>| stalls.within(at(frames.start) - LEAD, at(frames.end));
    let w = wavcheck::read(&wav);
    let frames = w.samples.len() / 2;
    let window = (0.1 * wavcheck::RATE) as usize;
    let windows = frames / window;
    let amplitude = |i: usize, hz: f64| {
        let part = wavcheck::Wav {
            samples: w.samples[i * window * 2..(i + 1) * window * 2].to_vec(),
        };
        part.amplitude_at(hz)
    };
    // The track's last window is read against the tone's own level, which levelling sets: a
    // window is the track's once the tone fills a tenth of it, whatever gain the tone played at.
    // A break in the share can leak as much as that into this reading, so the tone must also be
    // the louder of the two there.
    let tone = (0..windows)
        .map(|i| amplitude(i, 440.0))
        .fold(0.0, f64::max);
    assert!(tone > 0.05, "the track never played: {tone:.4}");
    let in_track = |i: usize| amplitude(i, 440.0) > (tone / 10.0).max(amplitude(i, 660.0));
    let end = (0..windows).rev().find(|&i| in_track(i));
    let end = end.expect("the track never played") + 1;
    let heard = (end..windows).find(|&i| amplitude(i, 660.0) > 0.05);
    let heard = heard.expect("the share never came back after the track");
    let gap = Duration::from_millis((heard - end) as u64 * 100);
    let held = frozen(end * window..heard * window);
    // The same two edges to within a few ms, for the message only: where each tone crosses half
    // its level, in blocks of 20 cycles 2.5 ms apart.
    let level = |from: usize, hz: f64| {
        let len = (20.0 * wavcheck::RATE / hz).round() as usize;
        let part = wavcheck::Wav {
            samples: w.samples[from * 2..(from + len) * 2].to_vec(),
        };
        (part.amplitude_at(hz), from + len / 2)
    };
    let steps = |from: usize, to: usize| (from * window..to * window).step_by(120);
    let track = level((end - 4) * window, 440.0).0 / 2.0;
    let track_end = steps(end - 3, end + 1)
        .map(|f| level(f, 440.0))
        .rfind(|&(a, _)| a > track)
        .map_or(at(end * window), |(_, f)| at(f));
    let share_level = level((heard + 2).min(windows - 1) * window, 660.0).0 / 2.0;
    let share_start = steps(end - 1, heard + 1)
        .map(|f| level(f, 660.0))
        .find(|&(a, f)| a > share_level && at(f) > track_end)
        .map_or(at(heard * window), |(_, f)| at(f));
    let after = |t: Instant| match t.checked_duration_since(track_end) {
        Some(d) => format!("+{} ms", d.as_millis()),
        None => format!("-{} ms", (track_end - t).as_millis()),
    };
    let came_back = format!(
        "the share came back {gap:?} after the track ended, {held:?} of it with this process frozen (the guest saw it back {back:?} after it started). From the track's end in the file: the host moved the stage at {}, the guest saw it at {}, and the share sounded at {}",
        after(host_back),
        after(guest_back),
        after(share_start),
    );
    assert!(gap <= RETURN + held, "{came_back}");
    let mut discounted = Vec::new();
    if gap > RETURN {
        discounted.push(came_back);
    }
    // From the window after the share is heard again, so no window holds the switch.
    let from = (heard + 1) * window;
    assert!(from + 24_000 < frames, "{frames} frames, from {from}");
    let after = wavcheck::Wav {
        samples: w.samples[from * 2..].to_vec(),
    };
    let before = wavcheck::Wav {
        samples: w.samples[..from * 2].to_vec(),
    };
    let (share_hz, song_hz) = (after.amplitude_at(660.0), after.amplitude_at(440.0));
    assert!(
        share_hz > 0.05 && song_hz < share_hz / 10.0,
        "after the track: share {share_hz:.4}, song {song_hz:.4}"
    );
    assert!(
        before.amplitude_at(440.0) > 0.01,
        "the track played before it: {:.4}",
        before.amplitude_at(440.0)
    );
    // Every run returned is at least `GAP` long, over the plain bound.
    for run in after.zero_runs(GAP.as_secs_f64() * 1000.0) {
        let len = Duration::from_secs_f64(run.len() as f64 / wavcheck::RATE);
        let held = frozen(from + run.start..from + run.end);
        let silence = format!(
            "the share plays on without a gap: {len:?} of silence, {held:?} of it with this process frozen"
        );
        assert!(len < GAP + held, "{silence}");
        discounted.push(silence);
    }
    discounted
}

/// A tone at `body_hz`, a gap, and a last burst at `last_hz` that ends the file.
fn write_track(path: &std::path::Path, body_hz: f64, last_hz: f64) {
    let tone = |hz: f64, secs: f64| {
        let n = (secs * wavcheck::RATE) as usize;
        (0..n).map(move |i| (std::f64::consts::TAU * hz * i as f64 / wavcheck::RATE).sin() * 0.3)
    };
    let gap = std::iter::repeat_n(0.0, (0.1 * wavcheck::RATE) as usize);
    let burst = LAST_BURST.as_secs_f64();
    let samples = tone(body_hz, 5.0).chain(gap).chain(tone(last_hz, burst));
    write_song(path, &samples.map(|s| s as f32).collect::<Vec<_>>());
}

const LAST_BURST: Duration = Duration::from_millis(250);

/// Subscribes `ear` to the host's queue before the host plays anything: the host takes what a guest sends in order, so a
/// source that `ear` publishes after it shows that the subscription came.
async fn subscribe_ahead(ear: &Room, host: &Session) {
    assert!(ear.subscribe(vec![key(host.room().me(), QUEUE.0)]));
    ear.intent(info());
    wait_state(host.room(), |st| !st.members[&ear.me()].sources.is_empty()).await;
}

/// What `ear` gets until nothing has come for 300 ms, with the time each packet came.
async fn packets_of_a_play(ear: &Room) -> Vec<(Instant, u32, Vec<u8>)> {
    let mut packets = Vec::new();
    let first = tokio::time::timeout(PLAY_WAIT, ear.recv_audio()).await;
    let mut next = first.expect("a packet comes");
    loop {
        let p = next.expect("the room is open");
        packets.push((Instant::now(), p.seq, p.payload.to_vec()));
        match tokio::time::timeout(Duration::from_millis(300), ear.recv_audio()).await {
            Ok(p) => next = p,
            Err(_) => return packets,
        }
    }
}

/// The packets of silence before the first that sounds, for a decoder that hears them all.
fn silence_ahead(packets: &[(Instant, u32, Vec<u8>)]) -> usize {
    let mut decoder = mosh_audio::codec::OpusDecoder::new().unwrap();
    let mut pcm = [0.0; mosh_audio::codec::FRAME_LEN];
    let sounds = |(_, _, p): &(Instant, u32, Vec<u8>)| {
        decoder.decode(p, &mut pcm).unwrap();
        pcm.iter().any(|s| s.abs() > 0.05)
    };
    packets.iter().position(sounds).expect("a track sounds")
}

/// A listener subscribes when it hears that the stage changed, and the host forwards nothing to it before that
/// arrives: on a path of 30 ms there and back it misses two packets. Its player does not sound the first ones it
/// gets, and nothing in them says that a track opens there. The second track follows another on the same encoder.
#[tokio::test]
async fn a_listener_who_subscribes_late_hears_a_track_from_its_first_sample() {
    const OPENING_MS: usize = 60;
    const ROUND_TRIP: Duration = Duration::from_millis(30);
    let dir = Dir::new("opening");
    let (h, ticket) = queue_session().await;
    let ear = guest(&ticket, "ear").await;
    let all = guest(&ticket, "all").await;
    let me = h.room().me();
    let queue = key(me, QUEUE.0);
    subscribe_ahead(&all, &h).await;
    let path = dir.0.join("track.wav");
    let samples = (0..(0.6 * wavcheck::RATE) as usize).map(|i| {
        let t = i as f64 / wavcheck::RATE;
        let hz = if t * 1_000.0 < OPENING_MS as f64 {
            880.0
        } else {
            440.0
        };
        (0.5 * (std::f64::consts::TAU * hz * t).sin()) as f32
    });
    write_song(&path, &samples.collect::<Vec<_>>());
    for before in ["nothing", "a track"] {
        h.enqueue(path.clone()).await.unwrap();
        wait_state(&ear, |st| st.members[&me].sources.contains_key(&QUEUE)).await;
        tokio::time::sleep(ROUND_TRIP).await;
        assert!(ear.subscribe(vec![queue]));
        let (sent, packets) = tokio::join!(packets_of_a_play(&all), packets_of_a_play(&ear));
        assert!(ear.subscribe(Vec::new()));
        wait_state(&ear, |st| !st.members[&me].sources.contains_key(&QUEUE)).await;
        let missed = packets[0].1.wrapping_sub(sent[0].1);

        let mut mixer = mosh_audio::receive::Mixer::new(wavcheck::RATE as u32).unwrap();
        mixer.subscribe(&[queue]);
        let (mut block, mut left) = (vec![0.0; mixer.block_frames() * 2], Vec::new());
        for (_, seq, payload) in packets {
            mixer.push_packet(queue, seq, payload);
            for _ in 0..2 {
                mixer.render(&mut block);
                left.extend(block.iter().step_by(2).copied());
            }
        }
        let opens = |w: &&[f32; 480]| {
            let opening = wavcheck::magnitude(*w, 880.0);
            opening > 0.01 && opening > wavcheck::magnitude(*w, 440.0)
        };
        let heard_ms = left.as_chunks().0.iter().filter(opens).count() * 10;
        // A stalled machine can hold the subscription back for longer than any silence lasts.
        assert!(
            heard_ms + 10 >= OPENING_MS || missed > 3,
            "after {before}: heard {heard_ms} ms of the first {OPENING_MS}, {missed} packets missed"
        );
    }
    h.close().await;
}

/// The silence comes at the pace of the track. In a burst it would be gone before a listener who hears of the track
/// with everyone else has subscribed. A stalled machine can bunch the packets of one play, so one of five that keeps
/// the pace proves it.
#[tokio::test]
async fn silence_comes_ahead_of_a_track_at_its_pace() {
    const PACE: Duration = Duration::from_millis(20 * SILENT - 20);
    let dir = Dir::new("pace");
    let (h, ticket) = queue_session().await;
    let ear = guest(&ticket, "ear").await;
    subscribe_ahead(&ear, &h).await;
    let me = h.room().me();
    let mut spans = Vec::new();
    for _ in 0..5 {
        h.enqueue(dir.tone("a.wav", 440.0, 0.3)).await.unwrap();
        let packets = packets_of_a_play(&ear).await;
        // The first may still ring with the play before it. The lead grows by a frame for each 20 ms of the ear's
        // round trip as the host measured it: none on loopback, unless the runner stalls while QUIC measures.
        let silent = silence_ahead(&packets[1..]) + 1;
        assert!((SILENT..=SILENT + 2).contains(&(silent as u64)), "{silent}");
        spans.push(packets[SILENT as usize].0 - packets[0].0);
        if spans.last() >= Some(&PACE) {
            break;
        }
        wait_state(h.room(), |st| !st.members[&me].sources.contains_key(&QUEUE)).await;
    }
    h.close().await;
    assert!(spans.last() >= Some(&PACE), "{spans:?} for {SILENT} frames");
}

/// The room can play a track of someone else between two of mine and be back before my queue looks at it again. Here
/// the host takes both intents in one go. Listeners on a faster link may have left my stream meanwhile.
#[tokio::test]
async fn a_track_that_another_of_mine_did_not_run_into_has_silence_ahead() {
    let dir = Dir::new("unseen");
    let (h, ticket) = queue_session().await;
    let g = Session::start(guest(&ticket, "g").await, Output::None)
        .await
        .unwrap();
    let ear = guest(&ticket, "ear").await;
    subscribe_ahead(&ear, &h).await;
    h.enqueue(dir.tone("a.wav", 440.0, 30.0)).await.unwrap();
    sent_over(&h, SILENT + 5, "the first track plays").await;
    g.enqueue(dir.tone("b.wav", 440.0, 30.0)).await.unwrap();
    h.enqueue(dir.tone("c.wav", 440.0, 0.3)).await.unwrap();
    let queue = wait_state(h.room(), |st| st.queue.len() == 3).await.queue;
    h.room().intent(Intent::RemoveQueued(queue[0].id));
    h.room().intent(Intent::RemoveQueued(queue[1].id));
    wait_state(h.room(), |st| st.queue.is_empty()).await;
    let packets = packets_of_a_play(&ear).await;
    g.close().await;
    h.close().await;
    // The last track's 15 packets and the silence ahead, but for the first of it, in which the track before rings out.
    let last = &packets[packets.len() - 15 - (SILENT as usize - 1)..];
    assert_eq!(silence_ahead(last), SILENT as usize - 1);
}

/// A listener on Smooth with a nudge of +200 ms hears everything 550 ms late. The host's track
/// gives way to a guest's and that one to the host's again, so an owner of each kind waits for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_latest_listener_hears_a_track_out_before_the_next_members_starts() {
    let dir = Dir::new("tail");
    let (h, ticket) = queue_session().await;
    let g = Session::start(guest(&ticket, "owner").await, Output::None)
        .await
        .unwrap();
    let wav = dir.0.join("late.wav");
    let late = Session::start(guest(&ticket, "late").await, Output::Wav(wav.clone()))
        .await
        .unwrap();
    late.set_buffer(Buffer::Smooth);
    late.set_hear_with_room(false, 200);
    let me = late.room().me();
    for owner in [&h, &g] {
        let mut table = owner.room().delays();
        let told = table.wait_for(|t| {
            t.iter()
                .any(|(who, d)| *who == me && d.own_ms.is_some_and(|ms| ms >= 550))
        });
        let told = tokio::time::timeout(3 * WAIT, told).await;
        told.expect("the listener's delay never came").unwrap();
    }

    let track = |name: &str, body_hz, last_hz| {
        let path = dir.0.join(name);
        write_track(&path, body_hz, last_hz);
        path
    };
    h.enqueue(track("a.wav", 440.0, 880.0)).await.unwrap();
    g.enqueue(track("b.wav", 550.0, 1_100.0)).await.unwrap();
    h.enqueue(track("c.wav", 660.0, 1_320.0)).await.unwrap();
    wait_within(h.room(), 6 * WAIT, |st| {
        st.queue.is_empty() && st.next_queue_id == 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    for s in [late, g, h] {
        s.close().await;
    }

    // The tone that is loudest in each window of 10 ms, if one sounds.
    const WINDOW_MS: usize = 10;
    let left = wavcheck::read(&wav).left();
    let window = (WINDOW_MS as f64 * wavcheck::RATE / 1_000.0) as usize;
    let sounds = |part: &[f32], hz: f64| {
        let w = std::f64::consts::TAU * hz / wavcheck::RATE;
        let (re, im) = part
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(re, im), (i, s)| {
                let (sin, cos) = (w * i as f64).sin_cos();
                (re + f64::from(*s) * cos, im + f64::from(*s) * sin)
            });
        2.0 * f64::hypot(re, im) / part.len() as f64
    };
    let heard: Vec<Option<f64>> = left
        .chunks_exact(window)
        .map(|part| {
            [440.0, 880.0, 550.0, 1_100.0, 660.0, 1_320.0]
                .map(|hz| (sounds(part, hz), hz))
                .into_iter()
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(level, _)| *level > 0.05)
                .map(|(_, hz)| hz)
        })
        .collect();
    for (last_hz, next_hz) in [(880.0, 550.0), (1_100.0, 660.0)] {
        // Ten windows in a row, so the edge of another tone does not count as the next track.
        let next = heard
            .windows(10)
            .position(|w| w.iter().all(|hz| *hz == Some(next_hz)))
            .expect("the next track never sounded");
        let burst = heard[..next]
            .iter()
            .filter(|hz| **hz == Some(last_hz))
            .count()
            * WINDOW_MS;
        println!("{burst} ms of the {last_hz} Hz burst before {next_hz} Hz");
        // With a wait of 250 ms the listener loses the last 300 ms, which is all of the burst. A
        // listener whose first packet came 160 ms late loses at most 110 ms of it.
        assert!(burst >= 100, "{burst} ms of the burst at {last_hz} Hz");
    }
}

#[tokio::test]
async fn in_open_mode_a_friend_puts_my_queue_on_stage_and_my_app_starts_it() {
    let dir = Dir::new("picked");
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::Wav(dir.0.join("host.wav")))
        .await
        .unwrap();
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let me = g.room().me();
    g.enqueue(dir.tone("one.wav", 440.0, 1.0)).await.unwrap();
    wait_state(h.room(), |st| st.has_queued(me)).await;
    assert_eq!(sent(&g).await, 0, "a queue off stage does not play");

    let queue = key(me, 255);
    h.room().intent(Intent::TakeStage(queue));
    let st = wait_state(h.room(), |st| {
        st.first_seat() == Some(queue) && st.is_published(queue)
    })
    .await;
    assert_eq!(st.playing_tracks().next().map(|e| e.owner), Some(me));
    let st = wait_state(h.room(), |st| st.claimable).await;
    assert!(st.queue.is_empty(), "the track played to its end");
    assert!(
        h.stats().packets_received > 20,
        "the host heard the friend's track"
    );
    g.close().await;
    h.close().await;
}

#[tokio::test]
async fn in_elected_mode_my_queue_wins_the_vote_plays_and_passes_the_stage_on() {
    let dir = Dir::new("elected");
    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).await.unwrap();
    let host = h.room().me();
    let live = SourceInfo {
        label: "my apps".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    h.publish(SourceId(0), live, SourceInput::Tone { hz: 660.0 })
        .await
        .unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Elected));
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let friend = Session::start(guest(&ticket, "friend").await, Output::None)
        .await
        .unwrap();
    let me = g.room().me();
    g.enqueue(dir.tone("one.wav", 440.0, 1.0)).await.unwrap();
    wait_state(h.room(), |st| st.has_queued(me)).await;

    let queue = key(me, 255);
    let share = key(host, 0);
    friend.room().intent(Intent::Vote(Some(share)));
    h.room().intent(Intent::Vote(Some(queue)));
    g.room().intent(Intent::Vote(Some(queue)));
    let st = wait_state(h.room(), |st| {
        st.first_seat() == Some(queue) && st.is_published(queue)
    })
    .await;
    assert_eq!(st.playing_tracks().next().map(|e| e.owner), Some(me));

    let st = wait_state(h.room(), |st| st.queue.is_empty()).await;
    assert_eq!(
        st.first_seat(),
        Some(share),
        "the next most voted plays once the queue runs out"
    );
    assert_eq!(
        st.members[&host].vote,
        Some(queue),
        "the votes for the queue stay"
    );
    assert!(sent(&g).await > 20, "my app played my track");
    friend.close().await;
    g.close().await;
    h.close().await;
}

/// In Open mode a member's own queue plays while it holds the stage: their tracks in order, then
/// the stage is left free for anyone, and a live share that was already playing does not take it.
#[tokio::test]
async fn in_open_mode_my_queue_plays_its_tracks_then_frees_the_stage() {
    let dir = Dir::new("personal");
    let (room, ticket) = host().await;
    let wav = dir.0.join("personal.wav");
    // The host's file has real time in it from here.
    let opened = Instant::now();
    let h = Session::start(room, Output::Wav(wav.clone()))
        .await
        .unwrap();
    let host = h.room().me();
    let live = SourceInfo {
        label: "my apps".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    h.publish(SourceId(0), live, SourceInput::Tone { hz: 660.0 })
        .await
        .unwrap();
    wait_state(h.room(), |st| st.first_seat() == Some(key(host, 0))).await;
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let me = g.room().me();
    g.enqueue(dir.tone("one.wav", 440.0, 0.8)).await.unwrap();
    g.enqueue(dir.tone("two.wav", 550.0, 0.8)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sent(&g).await, 0, "a queue off stage does not play");

    let started = Instant::now();
    g.room().intent(Intent::TakeStage(key(me, 255)));
    wait_state(h.room(), |st| st.first_seat() == Some(key(me, 255))).await;
    // Both tracks open and play before the stage is freed, which a slow runner stretches past
    // `WAIT`: `late` below bounds the free.
    let mut state = h.room().state();
    let st = tokio::time::timeout(Duration::from_secs(15), state.wait_for(|st| st.claimable))
        .await
        .expect("the stage was never freed")
        .unwrap()
        .clone();
    let freed = started.elapsed();
    assert_eq!(
        st.first_seat(),
        None,
        "the queue ran out: its owner left the stage"
    );
    assert!(st.queue.is_empty());
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let st = h.room().state().borrow().clone();
    assert_eq!(
        (st.first_seat(), st.claimable),
        (None, true),
        "a share already live does not take the free stage"
    );
    h.room().intent(Intent::TakeStage(key(host, 0)));
    let st = wait_state(h.room(), |st| st.first_seat() == Some(key(host, 0))).await;
    assert!(!st.claimable, "taking the stage claims it");
    g.close().await;
    h.close().await;

    // The host records the stage. It never hears its own share, so it hears the two tracks in
    // order, one after the other, and nothing once the stage is free.
    let w = wavcheck::read(&wav);
    let window = (0.2 * wavcheck::RATE) as usize;
    let windows = w.samples.len() / 2 / window;
    let amplitude = |i: usize, hz: f64| {
        let part = wavcheck::Wav {
            samples: w.samples[i * window * 2..(i + 1) * window * 2].to_vec(),
        };
        part.amplitude_at(hz)
    };
    let loudest = |hz: f64| {
        (0..windows)
            .map(|i| (amplitude(i, hz), i))
            .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (one, at_one) = loudest(440.0);
    let (two, at_two) = loudest(550.0);
    assert!(
        one > 0.05 && two > 0.05,
        "tracks: 440 Hz {one:.4}, 550 Hz {two:.4}"
    );
    assert!(
        at_one < at_two,
        "the first track played first: windows {at_one} and {at_two}"
    );
    // The stage is freed soon after the room hears the last track end. Timed from that end, not
    // from the take: a slow runner can take seconds to start a track.
    let end = (0..windows).rev().find(|&i| amplitude(i, 550.0) > 0.05);
    let end = end.map_or(0, |i| i + 1) * window;
    let ended = opened + Duration::from_secs_f64(end as f64 / wavcheck::RATE);
    let late = (started + freed).saturating_duration_since(ended);
    assert!(
        late < Duration::from_millis(1500),
        "the stage was freed {late:?} after the last track ended"
    );
}

/// Counts `playing` calls and says when it drops.
struct Probe {
    played: std::sync::atomic::AtomicU32,
    dropped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl mosh_engine::TrackHold for Probe {
    fn playing(&self) {
        self.played
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.dropped
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[tokio::test]
async fn a_kept_file_plays_under_its_own_title_and_its_hold_lasts_until_the_queue_lets_go() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    let dir = Dir::new("kept");
    let (s, _t) = queue_session().await;
    let dropped = Arc::new(AtomicBool::new(false));
    let probe = Arc::new(Probe {
        played: AtomicU32::new(0),
        dropped: dropped.clone(),
    });
    let title = s
        .enqueue_kept(mosh_engine::KeptTrack {
            // The file's own name would title it "0123abcd".
            path: dir.tone("0123abcd.wav", 440.0, 30.0),
            title: Some("Kept Song".into()),
            duration_ms: Some(30_000),
            hold: probe.clone(),
            origin: Some("https://example.com/kept.wav?k=1".into()),
        })
        .await
        .unwrap();
    assert_eq!(title, "Kept Song");
    let st = wait_state(s.room(), |st| st.queue.len() == 1).await;
    assert_eq!(
        (st.queue[0].title.as_str(), st.queue[0].duration_ms),
        ("Kept Song", Some(30_000))
    );
    sent_over(&s, 5, "the kept file never played").await;
    assert_eq!(probe.played.load(Ordering::Relaxed), 1);
    drop(probe);
    assert!(!dropped.load(Ordering::Relaxed), "the queue still holds it");
    let head = st.queue[0].id;
    // A favorite of the entry finds the link the file was saved from.
    assert_eq!(
        s.entry_origin(head).as_deref(),
        Some("https://example.com/kept.wav?k=1")
    );
    s.room().intent(Intent::Skip(head));
    wait_state(s.room(), |st| st.queue.is_empty()).await;
    tokio::time::timeout(WAIT, async {
        while !dropped.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the hold outlived its entry");
    s.close().await;
}

/// Where my queued track stands, as `room` shows it now, once `pred` holds. Polled: a shown
/// progress runs on by itself, with no change to wake a watch.
async fn queue_progress(
    room: &mosh_engine::Room,
    k: mosh_core::ids::StreamKey,
    mut pred: impl FnMut(Option<mosh_core::progress::Progress>) -> bool,
) -> Option<mosh_core::progress::Progress> {
    let rx = room.progress();
    tokio::time::timeout(WAIT, async {
        loop {
            let now = rx.borrow().get(&k).map(|t| t.now());
            if pred(now) {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the progress never showed that")
}

#[tokio::test]
async fn every_member_sees_where_my_track_stands_until_it_ends() {
    let dir = Dir::new("progress");
    let (s, ticket) = queue_session().await;
    let bo = guest(&ticket, "bo").await;
    let k = key(s.room().me(), 255);
    s.enqueue(dir.tone("song.wav", 440.0, 2.0)).await.unwrap();
    for room in [s.room(), &bo] {
        let p = queue_progress(room, k, |p| p.is_some()).await.unwrap();
        assert_eq!(p.length_ms, 2_000);
        assert!(!p.paused);
        assert!(p.at_ms < 1_000, "{p:?}");
    }
    // Halfway, both agree with the clock, give or take a frame and the trip.
    let half = queue_progress(&bo, k, |p| p.is_some_and(|p| p.at_ms >= 1_000))
        .await
        .unwrap();
    assert!(half.at_ms < 1_300, "{half:?}");
    // The end clears it everywhere.
    for room in [s.room(), &bo] {
        queue_progress(room, k, |p| p.is_none()).await;
    }
    s.close().await;
}

#[tokio::test]
async fn a_change_of_speed_shows_the_track_on_the_rooms_clock() {
    let dir = Dir::new("progress-speed");
    let (s, ticket) = queue_session().await;
    let bo = guest(&ticket, "bo").await;
    let k = key(s.room().me(), 255);
    s.enqueue(dir.tone("long.wav", 440.0, 30.0)).await.unwrap();
    queue_progress(&bo, k, |p| p.is_some()).await;
    // A seek makes the owner say where its track stands. Until then the room's estimate runs on
    // from the start, and may stand up to `progress::DRIFT_MS` past the frames a slow runner played.
    s.seek_queue(10_000).unwrap();
    let before = queue_progress(&bo, k, |p| p.is_some_and(|p| p.at_ms >= 10_000))
        .await
        .unwrap();
    let changed = Instant::now();
    let id = s.room().state().borrow().queue[0].id;
    let twice = Effects {
        speed: 200,
        ..Effects::NONE
    };
    s.room().intent(Intent::SetEffects { id, effects: twice });
    let p = queue_progress(&bo, k, |p| p.is_some_and(|p| p.length_ms == 15_000))
        .await
        .unwrap();
    // Where the track was at the change, halved, and the room's time since.
    let want = before.at_ms / 2 + changed.elapsed().as_millis() as u32;
    assert!(p.at_ms.abs_diff(want) < 300, "{p:?}, not {want}");
    s.close().await;
}

#[tokio::test]
async fn the_owner_seeks_their_track_and_every_member_follows() {
    let dir = Dir::new("progress-seek");
    let (s, ticket) = queue_session().await;
    let bo = Session::start(guest(&ticket, "bo").await, Output::None)
        .await
        .unwrap();
    let k = key(s.room().me(), 255);
    assert!(s.seek_queue(1_000).is_err(), "nothing of mine plays yet");
    s.enqueue(dir.tone("long.wav", 440.0, 30.0)).await.unwrap();
    queue_progress(bo.room(), k, |p| p.is_some()).await;
    assert!(
        bo.seek_queue(20_000).is_err(),
        "only the owner seeks: the file is theirs"
    );
    s.seek_queue(20_000).unwrap();
    // bo follows the seek: a member that never hears it times out here.
    queue_progress(bo.room(), k, |p| p.is_some_and(|p| p.at_ms >= 20_000)).await;
    // The room shows the track where it was sought, within a 20 ms frame, from when the host
    // heard the owner say so.
    let heard = s.room().progress().borrow()[&k];
    assert!(
        (20_000..20_020).contains(&heard.progress.at_ms),
        "{heard:?}"
    );
    // And bo shows the room's progress, aged by no more than the time it took to reach bo. Both
    // stamps are on this process's clock, so a runner that stalls a thread anywhere from the seek
    // to bo cannot fail this, as it could a bound on the wall clock since the seek.
    let shown = bo.room().progress().borrow()[&k];
    let trip = shown.at.duration_since(heard.at).as_millis() as u32;
    let aged = shown.progress.at_ms.checked_sub(heard.progress.at_ms);
    assert!(
        aged.is_some_and(|aged| aged <= trip),
        "{shown:?} is not {heard:?} aged by at most its {trip} ms trip"
    );
    // It plays on from there: the track ends some 10 s later, not 29. A loaded runner paces
    // slower than real time, so the bound sits halfway between the two.
    let sent_before = sent(&s).await;
    sent_over(&s, sent_before + 10, "the track stopped after the seek").await;
    let start = Instant::now();
    let mut rx = s.room().state();
    tokio::time::timeout(
        Duration::from_secs(25),
        rx.wait_for(|st| st.queue.is_empty()),
    )
    .await
    .expect("the track never ended")
    .unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    bo.close().await;
    s.close().await;
}

/// A 48 kHz stereo 16-bit WAV of `samples`, one per frame, in both channels.
fn write_song(path: &std::path::Path, samples: &[f32]) {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|&s| {
            let b = ((s * 32767.0) as i16).to_le_bytes();
            [b[0], b[1], b[0], b[1]]
        })
        .collect();
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend([1, 0, 2, 0]);
    b.extend(48_000u32.to_le_bytes());
    b.extend((48_000u32 * 4).to_le_bytes());
    b.extend([4, 0, 16, 0]);
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    std::fs::write(path, b).unwrap();
}

/// Tremolo tones with a kick every half second, so it has peaks the way music does.
fn music(secs: usize, tones: f64, kick: f64) -> Vec<f32> {
    let tau = std::f64::consts::TAU;
    (0..secs * 48_000)
        .map(|i| {
            let t = i as f64 / 48_000.0;
            let tone = 0.3 * (tau * 220.0 * t).sin() * (0.6 + 0.4 * (tau * 2.0 * t).sin())
                + 0.2 * (tau * 330.0 * t).sin()
                + 0.15 * (tau * 660.0 * t).sin() * (0.5 + 0.5 * (tau * 5.0 * t).sin());
            let thump = (-(t % 0.5) * 40.0).exp() * (tau * 55.0 * t).sin();
            (tones * tone + kick * thump) as f32
        })
        .collect()
}

fn loudness_of(stereo: &[f32]) -> f64 {
    let mut m = mosh_audio::loudness::Meter::new();
    m.push(stereo);
    m.finish(true).lufs.expect("a sounding track")
}

/// A quiet upload and a loud master queued one after the other reach a listener at about the
/// same loudness.
#[tokio::test]
async fn a_quiet_and_a_loud_track_are_heard_at_about_the_same_level() {
    const SECS: usize = 5;
    let dir = Dir::new("levels");
    let quiet: Vec<f32> = music(SECS, 0.25, 0.5).iter().map(|s| s * 0.2).collect();
    // Hot and clipped, as a loud master is.
    let loud: Vec<f32> = music(SECS, 0.6, 0.9)
        .iter()
        .map(|s| (s * 4.0).tanh() * 0.98)
        .collect();
    let stereo = |x: &[f32]| x.iter().flat_map(|&s| [s, s]).collect::<Vec<f32>>();
    let (quiet_src, loud_src) = (loudness_of(&stereo(&quiet)), loudness_of(&stereo(&loud)));
    assert!(loud_src - quiet_src > 15.0, "{quiet_src} and {loud_src}");
    let (a, b) = (dir.0.join("quiet.wav"), dir.0.join("loud.wav"));
    write_song(&a, &quiet);
    write_song(&b, &loud);

    let (room, ticket) = host().await;
    let h = Session::start(room, Output::None).await.unwrap();
    h.room().intent(Intent::SetMode(ModeKind::Queue));
    let wav = dir.0.join("heard.wav");
    let g = Session::start(guest(&ticket, "guest").await, Output::Wav(wav.clone()))
        .await
        .unwrap();
    g.listen(Listen::Mix);
    g.enqueue(&a).await.unwrap();
    g.enqueue(&b).await.unwrap();
    wait_within(h.room(), Duration::from_secs(40), |st| {
        st.queue.is_empty() && st.next_queue_id == 2
    })
    .await;
    g.close().await;
    h.close().await;

    // The tracks play back to back, so the second starts `SECS` seconds after the first. Each
    // window leaves out the first and last half second.
    let w = wavcheck::read(&wav);
    let first = w.first_sound(0.001).expect("the first track was heard");
    let window = |track: usize| {
        let from = (first + track * SECS * 48_000 + 24_000) * 2;
        &w.samples[from..from + (SECS - 1) * 48_000 * 2]
    };
    let (heard_quiet, heard_loud) = (loudness_of(window(0)), loudness_of(window(1)));
    assert!(
        (heard_loud - heard_quiet).abs() < 2.0,
        "heard {heard_quiet:.1} LUFS and {heard_loud:.1} LUFS, from {quiet_src:.1} and {loud_src:.1}"
    );
}

//! Round robin turns that follow the song, on real loopback endpoints: the host's song watch moves
//! the turn when a live share's song ends or its player stalls, counts a queue song once, and
//! sends the turns to the members that speak `audiomosh/21` and to none that speak `audiomosh/20`.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::wavcheck::write_tone;
use common::*;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::playing::Playing;
use mosh_core::progress::Progress;
use mosh_core::room::{Intent, Mode, RoomState};
use mosh_core::turns::{Mark, Slot, TurnRule};
use mosh_core::wire::{GuestMsg, HostMsg};
use mosh_engine::{Output, Room, RoomTicket, Session};

const QUEUE: SourceId = SourceId::QUEUE;

fn song(title: &str) -> Playing {
    Playing {
        title: title.into(),
        artist: String::new(),
        art: None,
        paused: false,
    }
}

fn play(at_ms: u32, length_ms: u32, paused: bool) -> Progress {
    Progress {
        at_ms,
        length_ms,
        paused,
    }
}

/// A guest that shares source 1 and is listed by the host.
async fn sharer(host: &Room, ticket: &RoomTicket, name: &str) -> Room {
    let g = guest(ticket, name).await;
    g.intent(info());
    let k = key(g.me(), 1);
    wait_state(host, |s| s.is_published(k)).await;
    wait_state(&g, |s| s.is_published(k)).await;
    g
}

/// The host plays song-slot In turn over `members`.
fn start_turns(host: &Room, members: &[MemberIdx]) {
    host.intent(Intent::SetTurns {
        rule: TurnRule::in_turn(Slot::Song, members),
        seed: 1,
    });
}

/// `k` holds the stage in round robin: Open mode may have put it there before the turns began.
fn on_stage(k: StreamKey) -> impl FnMut(&RoomState) -> bool {
    move |s| s.turns.is_some() && s.stage == Some(k)
}

/// The marks `who`'s block has so far this round.
fn marks_of(s: &RoomState, who: MemberIdx) -> Vec<Mark> {
    let t = s.turns.as_ref().expect("round robin has turns");
    t.now
        .iter()
        .find(|p| p.member == Some(who))
        .map(|p| p.marks.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_live_share_whose_progress_reaches_its_end_hands_the_turn_on() {
    let (host, ticket) = host().await;
    let ann = sharer(&host, &ticket, "ann").await;
    let bo = sharer(&host, &ticket, "bo").await;
    start_turns(&host, &[host.me(), ann.me(), bo.me()]);
    wait_state(&host, on_stage(key(ann.me(), 1))).await;
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    ann.set_progress(SourceId(1), Some(play(0, 1_500, false)))
        .unwrap();
    let after = wait_state(&host, on_stage(key(bo.me(), 1))).await;
    assert_eq!(marks_of(&after, ann.me()), [Mark::Ended]);
    // Bo's guest sees the turn too, through the turns the host sent.
    let seen = wait_state(&bo, |s| {
        s.turns
            .as_ref()
            .is_some_and(|t| t.on_stage() == Some(bo.me()))
    })
    .await;
    assert_eq!(seen.stage, Some(key(bo.me(), 1)));
}

#[tokio::test]
async fn a_share_paused_for_30_seconds_passes_the_turn() {
    let (host, ticket) = host().await;
    let ann = sharer(&host, &ticket, "ann").await;
    let bo = sharer(&host, &ticket, "bo").await;
    start_turns(&host, &[host.me(), ann.me(), bo.me()]);
    wait_state(&host, on_stage(key(ann.me(), 1))).await;
    ann.set_playing(SourceId(1), Some(song("One"))).unwrap();
    ann.set_progress(SourceId(1), Some(play(10_000, 200_000, true)))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert_eq!(host.state().borrow().stage, Some(key(ann.me(), 1)));
    let mut rx = host.state();
    let after = tokio::time::timeout(
        Duration::from_secs(10),
        rx.wait_for(on_stage(key(bo.me(), 1))),
    )
    .await
    .expect("the stalled turn never passed")
    .unwrap()
    .clone();
    assert_eq!(marks_of(&after, ann.me()), [Mark::Paused]);
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("mosh-turns-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn tone(&self, name: &str, secs: f64) -> PathBuf {
        let path = self.0.join(name);
        write_tone(&path, 440.0, secs);
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn a_queue_song_counts_once_when_it_ends() {
    let dir = Dir::new("once");
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let ann = Session::start(guest(&ticket, "ann").await, Output::None)
        .await
        .unwrap();
    let bo = Session::start(guest(&ticket, "bo").await, Output::None)
        .await
        .unwrap();
    let (ann_q, bo_q) = (key(ann.room().me(), QUEUE.0), key(bo.room().me(), QUEUE.0));
    // Two songs for ann, one for bo, then the turns.
    ann.enqueue(dir.tone("a1.wav", 0.6)).await.unwrap();
    ann.enqueue(dir.tone("a2.wav", 0.6)).await.unwrap();
    bo.enqueue(dir.tone("b1.wav", 0.6)).await.unwrap();
    wait_state(host.room(), |s| s.queue.len() == 3).await;
    let mut rx = host.room().state();
    let watcher = tokio::spawn(async move {
        let mut stages: Vec<StreamKey> = Vec::new();
        loop {
            let s = rx.borrow_and_update().clone();
            if let Some(k) = s.stage
                && stages.last() != Some(&k)
            {
                stages.push(k);
            }
            if s.queue.is_empty() && s.turns.is_some() && stages.len() >= 3 {
                return stages;
            }
            if rx.changed().await.is_err() {
                return stages;
            }
        }
    });
    let members = [host.room().me(), ann.room().me(), bo.room().me()];
    start_turns(host.room(), &members);
    let stages = tokio::time::timeout(Duration::from_secs(20), watcher)
        .await
        .expect("the queues never played out")
        .unwrap();
    // A song that counted twice would skip bo's turn or ann's second song.
    assert_eq!(stages, [ann_q, bo_q, ann_q]);
    for s in [host, ann, bo] {
        s.close().await;
    }
}

/// Everything `raw` reads until it hears nothing for half a second.
async fn drain(raw: &mut RawGuest) -> Vec<HostMsg> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), raw.next_msg()).await
    {
        read.push(msg);
    }
    read
}

fn turns_in(read: &[HostMsg]) -> Vec<&Option<mosh_core::turns::TurnsAt>> {
    read.iter()
        .filter_map(|m| match m {
            HostMsg::Turns(t) => Some(t),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn turns_reach_a_21_member_after_the_welcome_and_each_change_and_a_20_member_gets_none() {
    let (host, ticket) = host().await;
    let ann = sharer(&host, &ticket, "ann").await;
    let bo = sharer(&host, &ticket, "bo").await;
    start_turns(&host, &[host.me(), ann.me(), bo.me()]);
    wait_state(&host, on_stage(key(ann.me(), 1))).await;
    let mut new = RawGuest::join(&ticket, "new").await;
    let mut old = RawGuest::join_old(&ticket, "old").await;
    // The turns follow the welcome, naming ann on stage. The 0.4.0 member joining after adds
    // itself to the row, which is a change too.
    let first = drain(&mut new).await;
    let sent = turns_in(&first);
    assert!(!sent.is_empty(), "{first:?}");
    let at = sent[0].as_ref().expect("round robin has turns");
    assert_eq!(at.turns.on_stage(), Some(ann.me()));
    assert!(at.turns.now.iter().all(|p| p.member != Some(old.me)));
    let at = sent.last().unwrap().as_ref().unwrap();
    assert!(at.turns.now.iter().any(|p| p.member == Some(old.me)));
    // A change: the host passes the turn, and the turns follow the state that moved the stage.
    host.intent(Intent::PassTurn);
    wait_state(&host, on_stage(key(bo.me(), 1))).await;
    let next = drain(&mut new).await;
    let sent = turns_in(&next);
    assert_eq!(sent.len(), 1, "{next:?}");
    assert_eq!(
        sent[0].as_ref().and_then(|t| t.turns.on_stage()),
        Some(bo.me())
    );
    let at = next
        .iter()
        .position(|m| matches!(m, HostMsg::Turns(_)))
        .unwrap();
    assert!(
        next[..at]
            .iter()
            .any(|m| matches!(m, HostMsg::State(s) if s.stage == Some(key(bo.me(), 1)))),
        "the turns came before the state they match: {next:?}"
    );
    // Out of round robin the host says so once.
    host.intent(Intent::SetMode(mosh_core::room::ModeKind::Open));
    wait_state(&host, |s| s.mode == Mode::Open).await;
    let last = drain(&mut new).await;
    assert_eq!(turns_in(&last), [&None], "{last:?}");
    // The 0.4.0 member read the same states and none of the turns, and stayed.
    let read = drain(&mut old).await;
    assert!(turns_in(&read).is_empty(), "{read:?}");
    assert!(
        read.iter().any(|m| matches!(m, HostMsg::State(_))),
        "{read:?}"
    );
    assert!(old.conn.close_reason().is_none());
    assert!(!host.state().borrow().members[&old.me].is_away());
}

#[tokio::test]
async fn a_0_4_0_members_queue_is_no_turn_while_its_live_share_plays() {
    let (host, ticket) = host().await;
    let mut old = RawGuest::join_old(&ticket, "old").await;
    let mut new = RawGuest::join(&ticket, "new").await;
    for raw in [&mut old, &mut new] {
        raw.send_msg(&GuestMsg::Intent(info())).await;
        raw.send_msg(&GuestMsg::Intent(Intent::Enqueue {
            title: "song".into(),
            duration_ms: Some(180_000),
        }))
        .await;
    }
    let (old_me, new_me) = (old.me, new.me);
    wait_state(&host, |s| {
        s.queue.len() == 2 && s.is_published(key(old_me, 1)) && s.is_published(key(new_me, 1))
    })
    .await;
    start_turns(&host, &[host.me(), old_me, new_me]);
    // The old member's turn plays its share, not its queue.
    let s = wait_state(&host, on_stage(key(old_me, 1))).await;
    assert_eq!(s.turns.as_ref().unwrap().on_stage(), Some(old_me));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(host.state().borrow().stage, Some(key(old_me, 1)));
    // The new member's turn, with the same share and queue, plays its queue first.
    host.intent(Intent::PassTurn);
    wait_state(&host, on_stage(key(new_me, QUEUE.0))).await;
    let _ = (drain(&mut old).await, drain(&mut new).await);
}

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

async fn sharer(host: &Room, ticket: &RoomTicket, name: &str) -> Room {
    let g = guest(ticket, name).await;
    g.intent(info());
    let k = key(g.me(), 1);
    wait_state(host, |s| s.is_published(k)).await;
    wait_state(&g, |s| s.is_published(k)).await;
    g
}

fn start_turns(host: &Room, members: &[MemberIdx]) {
    host.intent(Intent::SetTurns {
        rule: TurnRule::in_turn(Slot::Song, members),
        seed: 1,
    });
}

fn on_stage(k: StreamKey) -> impl FnMut(&RoomState) -> bool {
    move |s| s.turns.is_some() && s.first_seat() == Some(k)
}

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
    let seen = wait_state(&bo, |s| {
        s.turns
            .as_ref()
            .is_some_and(|t| t.on_stage() == Some(bo.me()))
    })
    .await;
    assert_eq!(seen.first_seat(), Some(key(bo.me(), 1)));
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
    assert_eq!(host.state().borrow().first_seat(), Some(key(ann.me(), 1)));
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
    ann.enqueue(dir.tone("a1.wav", 0.6)).await.unwrap();
    ann.enqueue(dir.tone("a2.wav", 0.6)).await.unwrap();
    bo.enqueue(dir.tone("b1.wav", 0.6)).await.unwrap();
    wait_state(host.room(), |s| s.queue.len() == 3).await;
    let mut rx = host.room().state();
    let watcher = tokio::spawn(async move {
        let mut stages: Vec<StreamKey> = Vec::new();
        loop {
            let s = rx.borrow_and_update().clone();
            if let Some(k) = s.first_seat()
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
    assert_eq!(stages, [ann_q, bo_q, ann_q]);
    for s in [host, ann, bo] {
        s.close().await;
    }
}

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
async fn turns_reach_a_26_member_after_the_welcome_and_each_change_and_older_members_get_none() {
    let (host, ticket) = host().await;
    let ann = sharer(&host, &ticket, "ann").await;
    let bo = sharer(&host, &ticket, "bo").await;
    start_turns(&host, &[host.me(), ann.me(), bo.me()]);
    wait_state(&host, on_stage(key(ann.me(), 1))).await;
    let mut new = RawGuest::join(&ticket, "new").await;
    let mut old = RawGuest::join_old(&ticket, "old").await;
    let mut dev = RawGuest::join_21(&ticket, "dev").await;
    let first = drain(&mut new).await;
    let sent = turns_in(&first);
    assert!(!sent.is_empty(), "{first:?}");
    let at = sent[0].as_ref().expect("round robin has turns");
    assert_eq!(at.turns.on_stage(), Some(ann.me()));
    assert!(at.turns.now.iter().all(|p| p.member != Some(old.me)));
    let at = sent.last().unwrap().as_ref().unwrap();
    assert!(at.turns.now.iter().any(|p| p.member == Some(old.me)));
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
            .any(|m| matches!(m, HostMsg::State(s) if s.first_seat() == Some(key(bo.me(), 1)))),
        "the turns came before the state they match: {next:?}"
    );
    host.intent(Intent::SetMode(mosh_core::room::ModeKind::Open));
    wait_state(&host, |s| s.mode == Mode::Open).await;
    let last = drain(&mut new).await;
    assert_eq!(turns_in(&last), [&None], "{last:?}");
    for older in [&mut old, &mut dev] {
        let read = drain(older).await;
        assert!(turns_in(&read).is_empty(), "{read:?}");
        assert!(
            read.iter().any(|m| matches!(m, HostMsg::State(_))),
            "{read:?}"
        );
        assert!(older.conn.close_reason().is_none());
        assert!(!host.state().borrow().members[&older.me].is_away());
    }
}

#[tokio::test]
async fn the_host_joins_a_member_before_26_with_a_legacy_queue() {
    let (host, ticket) = host().await;
    let old = RawGuest::join_old(&ticket, "old").await;
    let dev = RawGuest::join_21(&ticket, "dev").await;
    let new = RawGuest::join(&ticket, "new").await;
    let state = host.state().borrow().clone();
    let legacy = |m: MemberIdx| state.members[&m].legacy_queue;
    assert_eq!(
        (
            legacy(host.me()),
            legacy(old.me),
            legacy(dev.me),
            legacy(new.me)
        ),
        (false, true, true, false)
    );
}

#[tokio::test]
async fn a_0_4_0_members_queue_is_no_turn_while_its_live_share_plays() {
    let (host, ticket) = host().await;
    let old = RawGuest::join_old(&ticket, "old").await;
    its_queue_is_no_turn_while_its_live_share_plays(host, ticket, old).await;
}

#[tokio::test]
async fn a_dev_21_members_queue_is_no_turn_while_its_live_share_plays() {
    let (host, ticket) = host().await;
    let old = RawGuest::join_21(&ticket, "old").await;
    its_queue_is_no_turn_while_its_live_share_plays(host, ticket, old).await;
}

async fn its_queue_is_no_turn_while_its_live_share_plays(
    host: Room,
    ticket: RoomTicket,
    mut old: RawGuest,
) {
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
    let s = wait_state(&host, on_stage(key(old_me, 1))).await;
    assert_eq!(s.turns.as_ref().unwrap().on_stage(), Some(old_me));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(host.state().borrow().first_seat(), Some(key(old_me, 1)));
    host.intent(Intent::PassTurn);
    wait_state(&host, on_stage(key(new_me, QUEUE.0))).await;
    let _ = (drain(&mut old).await, drain(&mut new).await);
}

/// Host A hands the room to its heir C during A's own turn, with B's queue next in the row
/// A, B, C. Returns C's state once it hosts and B is away, B's index, C's index, and, when B runs
/// this build, how long B waited from the moved state to the turns behind it.
async fn hand_off_on_the_hosts_turn(
    b_old: bool,
) -> (RoomState, MemberIdx, MemberIdx, Option<Duration>) {
    let (a, ticket) = host().await;
    let mut b = match b_old {
        true => RawGuest::join_old(&ticket, "bo").await,
        false => RawGuest::join(&ticket, "bo").await,
    };
    let c = guest(&ticket, "cy").await;
    let (ai, bi, ci) = (a.me(), b.me, c.me());
    b.send_msg(&GuestMsg::Intent(Intent::Enqueue {
        title: "song".into(),
        duration_ms: Some(180_000),
    }))
    .await;
    a.intent(info());
    c.intent(info());
    a.intent(Intent::SetHeir(Some(ci)));
    wait_state(&a, |s| {
        s.queue.len() == 1 && s.is_published(key(ai, 1)) && s.is_published(key(ci, 1))
    })
    .await;
    start_turns(&a, &[ai, bi, ci]);
    wait_state(&c, |s| {
        s.heir == Some(ci) && s.turns.as_ref().is_some_and(|t| t.on_stage() == Some(ai))
    })
    .await;
    let _ = drain(&mut b).await;
    a.leave().await;
    let mut gap = None;
    if !b_old {
        while let Some(msg) = b.next_msg().await {
            if matches!(&msg, HostMsg::State(s) if s.host == ci) {
                let moved = std::time::Instant::now();
                let next = b.next_msg().await;
                assert!(matches!(next, Some(HostMsg::Turns(Some(_)))), "{next:?}");
                gap = Some(moved.elapsed());
                break;
            }
        }
    }
    let s = wait_state(&c, |s| {
        s.host == ci && s.members.get(&bi).is_some_and(|m| m.is_away())
    })
    .await;
    (s, bi, ci, gap)
}

#[tokio::test]
async fn a_new_host_keeps_the_turn_of_a_member_on_this_build_after_a_hand_off() {
    let (s, bi, _, gap) = hand_off_on_the_hosts_turn(false).await;
    let gap = gap.expect("bo read the moved state");
    eprintln!("the turns came {gap:?} after the moved state");
    assert!(
        gap < Duration::from_millis(500),
        "within the new host's wait: {gap:?}"
    );
    assert_eq!(
        s.turns.as_ref().unwrap().on_stage(),
        Some(bi),
        "bo keeps its turn"
    );
}

#[tokio::test]
async fn a_new_host_passes_the_turn_of_a_0_4_0_member_after_a_hand_off() {
    let (s, bi, ci, _) = hand_off_on_the_hosts_turn(true).await;
    assert_eq!(
        s.turns.as_ref().unwrap().on_stage(),
        Some(ci),
        "no silent turn on bo's queue"
    );
    assert_eq!(marks_of(&s, bi), [Mark::Absent]);
}

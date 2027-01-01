mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::wavcheck::write_tone;
use common::*;
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::invite::InviteToken;
use mosh_core::playing::Playing;
use mosh_core::progress::Progress;
use mosh_core::room::{Intent, Mode, RoomState, apply, join, move_host};
use mosh_core::turns::{Mark, Slot, TurnRule};
use mosh_core::wire::{GuestMsg, HostMsg, encode_frame};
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

/// How long after a song's end the host keeps the stage on its share, past the grace, over eight
/// changes of turn. Each song has its own length, so its end falls anywhere in the host's tick.
/// The room hears the share's next song for that long: the stage has to leave at the end.
#[tokio::test]
async fn the_stage_leaves_a_live_share_at_its_songs_end_and_not_a_tick_later() {
    use mosh_core::songwatch::END_GRACE_MS;
    let (host, ticket) = host().await;
    let ann = sharer(&host, &ticket, "ann").await;
    let bo = sharer(&host, &ticket, "bo").await;
    start_turns(&host, &[ann.me(), bo.me()]);
    let mut late_ms = Vec::new();
    for turn in 0..8u32 {
        let (on, next) = if turn % 2 == 0 {
            (&ann, &bo)
        } else {
            (&bo, &ann)
        };
        wait_state(&host, on_stage(key(on.me(), 1))).await;
        let length_ms = 600 + 83 * turn;
        on.set_playing(SourceId(1), Some(song(&format!("Song {turn}"))))
            .unwrap();
        on.set_progress(SourceId(1), Some(play(0, length_ms, false)))
            .unwrap();
        let started = Instant::now();
        wait_state(&host, on_stage(key(next.me(), 1))).await;
        let took = started.elapsed().as_millis() as u64;
        late_ms.push(took.saturating_sub(u64::from(length_ms) + END_GRACE_MS));
    }
    late_ms.sort_unstable();
    let median = late_ms[late_ms.len() / 2];
    assert!(
        median <= 60,
        "the stage stayed {median} ms past the song's end at the median, {late_ms:?} ms over 8 changes"
    );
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
/// A, B, C, and D watching. Returns C's state once it hosts and B is away, the first state D holds
/// that names C as host, and B's index.
async fn hand_off_on_the_hosts_turn(b_old: bool) -> (RoomState, RoomState, MemberIdx) {
    let (a, ticket) = host().await;
    let mut b = match b_old {
        true => RawGuest::join_old(&ticket, "bo").await,
        false => RawGuest::join(&ticket, "bo").await,
    };
    let c = guest(&ticket, "cy").await;
    let d = guest(&ticket, "dee").await;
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
    for g in [&c, &d] {
        wait_state(g, |s| {
            s.heir == Some(ci) && s.turns.as_ref().is_some_and(|t| t.on_stage() == Some(ai))
        })
        .await;
    }
    let mut seen_by_d = d.state();
    let seen_by_d = tokio::spawn(async move {
        tokio::time::timeout(WAIT, seen_by_d.wait_for(|s| s.host == ci))
            .await
            .expect("D never held a state naming C")
            .unwrap()
            .clone()
    });
    let _ = drain(&mut b).await;
    a.leave().await;
    if !b_old {
        while let Some(msg) = b.next_msg().await {
            if matches!(&msg, HostMsg::State(s) if s.host == ci) {
                let next = b.next_msg().await;
                assert!(matches!(next, Some(HostMsg::Turns(Some(_)))), "{next:?}");
                break;
            }
        }
    }
    let s = wait_state(&c, |s| {
        s.host == ci && s.members.get(&bi).is_some_and(|m| m.is_away())
    })
    .await;
    (s, seen_by_d.await.unwrap(), bi)
}

fn on_stage_now(s: &RoomState) -> Option<MemberIdx> {
    s.turns.as_ref().and_then(|t| t.on_stage())
}

#[tokio::test]
async fn a_new_host_keeps_the_turn_of_a_member_on_this_build_after_a_hand_off() {
    let (s, d_saw, bi) = hand_off_on_the_hosts_turn(false).await;
    assert_eq!(on_stage_now(&s), Some(bi), "bo keeps its turn");
    assert_eq!(
        on_stage_now(&d_saw),
        Some(bi),
        "dee shows bo's turn before it rejoins"
    );
}

#[tokio::test]
async fn a_new_host_passes_the_turn_of_a_0_4_0_member_after_a_hand_off() {
    let (s, d_saw, bi) = hand_off_on_the_hosts_turn(true).await;
    let ci = s.host;
    assert_eq!(on_stage_now(&s), Some(ci), "no silent turn on bo's queue");
    assert_eq!(marks_of(&s, bi), [Mark::Absent]);
    assert_eq!(on_stage_now(&d_saw), Some(ci));
}

/// Old host A hands the room to C during A's own turn, with B's queue next, and never writes the
/// turns behind the moved state. C waits out its 500 ms, then only C counts as ready, so A's turn
/// passes to C and not to B, who has not reconnected and whose build C cannot know.
#[tokio::test]
async fn a_new_host_whose_old_hosts_turns_never_come_takes_the_turn_itself() {
    let fake = endpoint().await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let (took_turns, wait_took_turns) = tokio::sync::oneshot::channel::<()>();
    let fake_host = tokio::spawn(async move {
        let conn = (fake.accept().await.unwrap().accept().unwrap().await).unwrap();
        let (mut send, _recv) = conn.accept_bi().await.unwrap();
        let mut s = RoomState::default();
        let a = join(&mut s, PeerId([0; 32]), "ann".into(), PeerAddr::default()).unwrap();
        let b = join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        let cy = PeerId(*conn.remote_id().as_bytes());
        let c = join(&mut s, cy, "cy".into(), PeerAddr::default()).unwrap();
        apply(&mut s, a, info(), 0).unwrap();
        let song = Intent::Enqueue {
            title: "song".into(),
            duration_ms: Some(180_000),
        };
        apply(&mut s, b, song, 0).unwrap();
        apply(&mut s, c, info(), 0).unwrap();
        let rule = TurnRule::in_turn(Slot::Song, &[a, b, c]);
        apply(&mut s, a, Intent::SetTurns { rule, seed: 1 }, 0).unwrap();
        assert_eq!(on_stage_now(&s), Some(a));
        let welcome = HostMsg::Welcome {
            you: c,
            state: s.clone(),
        };
        send.write_all(&encode_frame(&welcome)).await.unwrap();
        let turns = HostMsg::Turns(s.turns_at(0));
        send.write_all(&encode_frame(&turns)).await.unwrap();
        wait_took_turns.await.unwrap();
        move_host(&mut s, c).unwrap();
        send.write_all(&encode_frame(&HostMsg::State(s)))
            .await
            .unwrap();
        let moved = Instant::now();
        conn.closed().await;
        (fake, moved, b)
    });
    let c = Room::join(endpoint().await, &ticket, "cy".into())
        .await
        .unwrap();
    // The share A's state lists for C, which C keeps once it hosts.
    c.intent(info());
    wait_state(&c, |s| on_stage_now(s) == Some(MemberIdx(0))).await;
    took_turns.send(()).unwrap();
    let (_fake, moved, bi) = fake_host.await.unwrap();
    let s = wait_state(&c, |s| s.host == c.me() && s.turns.is_some()).await;
    assert!(
        moved.elapsed() >= Duration::from_millis(500),
        "cy waited for the turns"
    );
    assert_eq!(on_stage_now(&s), Some(c.me()), "no turn on bo's queue");
    assert!(s.members[&bi].is_away());
}

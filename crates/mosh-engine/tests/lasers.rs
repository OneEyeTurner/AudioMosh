//! Action lasers and menu presence on real loopback endpoints: a change the host applied shoots
//! once at every member, the host included, a refused or idle intent shoots nothing, the track
//! owner's seek shoots at its point, the room sees who works in which menu, and a peer on
//! `audiomosh/21` or `/20` hears none of it and stays.

mod common;

use std::time::{Duration, Instant};

use common::*;
use mosh_core::busy::Menu;
use mosh_core::ids::SourceId;
use mosh_core::progress::Progress;
use mosh_core::room::{Intent, Mode, ModeKind, Reject, SourceInfo, SourceKind};
use mosh_core::shot::{Shot, Target};
use mosh_core::wire::{ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24, GuestMsg, HostMsg};
use mosh_engine::{AtWork, Room, RoomEvent};
use tokio::sync::broadcast;

/// Longer than a drag takes to settle, 250 ms, plus a host tick and the loopback.
const QUIET: Duration = Duration::from_millis(700);

fn enqueue(title: &str) -> Intent {
    Intent::Enqueue {
        title: title.into(),
        duration_ms: None,
    }
}

/// Every shot `rx` hears until it hears none for [`QUIET`].
async fn shots(rx: &mut broadcast::Receiver<Shot>) -> Vec<Shot> {
    let mut got = Vec::new();
    while let Ok(shot) = tokio::time::timeout(QUIET, rx.recv()).await {
        got.push(shot.expect("the shots ended"));
    }
    got
}

/// Lets the shots already on their way land, then forgets them.
async fn settle(rxs: &mut [broadcast::Receiver<Shot>]) {
    tokio::time::sleep(QUIET).await;
    for rx in rxs {
        while rx.try_recv().is_ok() {}
    }
}

async fn wait_at_work(room: &Room, mut pred: impl FnMut(&AtWork) -> bool) {
    let mut rx = room.at_work();
    tokio::time::timeout(WAIT, rx.wait_for(|a| pred(a)))
        .await
        .expect("the board never matched")
        .unwrap();
}

async fn rejected(room: &Room) -> Reject {
    tokio::time::timeout(WAIT, async {
        loop {
            match room.next_event().await {
                Some(RoomEvent::Rejected(r)) => return r,
                Some(_) => {}
                None => panic!("the room ended"),
            }
        }
    })
    .await
    .expect("no refusal came")
}

/// Everything `raw` reads until it hears nothing for [`QUIET`].
async fn drain(raw: &mut RawGuest) -> Vec<HostMsg> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(QUIET, raw.next_msg()).await {
        read.push(msg);
    }
    read
}

#[tokio::test]
async fn a_guests_skip_shoots_once_at_every_member_and_a_refused_intent_never() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    // The host's queue plays in Open mode.
    h.intent(enqueue("Neon Gravy"));
    let id = wait_state(&b, |s| !s.queue.is_empty()).await.queue[0].id;
    h.intent(Intent::TakeStage(key(h.me(), SourceId::QUEUE.0)));
    wait_state(&b, |s| s.playing_track(h.me()).is_some_and(|e| e.id == id)).await;
    h.intent(Intent::SetModeLock(true));
    wait_state(&b, |s| s.mode_locked).await;
    let mut rxs = [h.shots(), a.shots(), b.shots()];
    settle(&mut rxs).await;

    b.intent(Intent::Skip(id));
    let want = Shot {
        from: b.me(),
        target: Target::Skip,
    };
    for rx in &mut rxs {
        assert_eq!(
            shots(rx).await,
            [want],
            "one shot, from the guest the host saw"
        );
    }

    // A guest may not switch a locked mode, and the song it skipped is gone: neither shoots.
    b.intent(Intent::SetMode(ModeKind::Elected));
    assert_eq!(rejected(&b).await, Reject::ModeLocked);
    b.intent(Intent::Skip(id));
    a.intent(Intent::Vote(None));
    for rx in &mut rxs {
        assert_eq!(shots(rx).await, []);
    }
}

#[tokio::test]
async fn the_track_owners_seek_shoots_at_its_point_and_a_pause_does_not() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    wait_state(&h, |s| s.members.len() == 2).await;
    // What ann's engine does when her queue plays.
    a.intent(enqueue("Neon Gravy"));
    wait_state(&a, |s| !s.queue.is_empty()).await;
    let k = key(a.me(), SourceId::QUEUE.0);
    a.intent(Intent::TakeStage(k));
    a.intent(Intent::Publish(
        SourceId::QUEUE,
        SourceInfo {
            label: "Neon Gravy".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        },
    ));
    wait_state(&h, |s| s.is_published(k) && s.first_seat() == Some(k)).await;
    let mut rxs = [h.shots()];
    settle(&mut rxs).await;
    let p = |at_ms, paused| Progress {
        at_ms,
        length_ms: 200_000,
        paused,
    };

    a.set_progress(SourceId::QUEUE, Some(p(10_000, false)))
        .unwrap();
    assert_eq!(shots(&mut rxs[0]).await, [], "the track starts");
    a.set_progress(SourceId::QUEUE, Some(p(150_000, false)))
        .unwrap();
    let seeked = Instant::now();
    let want = Shot {
        from: a.me(),
        target: Target::Seek { permille: 750 },
    };
    assert_eq!(shots(&mut rxs[0]).await, [want]);
    let at = 150_000 + seeked.elapsed().as_millis() as u32;
    a.set_progress(SourceId::QUEUE, Some(p(at, true))).unwrap();
    assert_eq!(shots(&mut rxs[0]).await, [], "a pause stays where it was");
}

/// Make host now shoots from the host at the member who takes over. Every member sees it, the
/// new host too, though it reads nothing from the old host after the move.
#[tokio::test]
async fn handing_the_room_over_shoots_at_the_new_host() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    let mut rxs = [h.shots(), a.shots(), b.shots()];
    settle(&mut rxs).await;

    h.transfer(a.me()).await.unwrap();
    let want = Shot {
        from: h.me(),
        target: Target::Member(a.me()),
    };
    for rx in &mut rxs {
        assert_eq!(shots(rx).await, [want], "one shot, at the new host");
    }
    wait_state(&b, |s| s.host == a.me()).await;
}

#[tokio::test]
async fn the_room_sees_who_works_in_which_menu() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    a.set_busy(Some(Menu::Settings));
    h.set_busy(Some(Menu::Library));
    let both = vec![(h.me(), Menu::Library), (a.me(), Menu::Settings)];
    for room in [&h, &a, &b] {
        wait_at_work(room, |w| *w == both).await;
    }
    // A member who joins later reads the board after its Welcome.
    let c = guest(&ticket, "cy").await;
    wait_at_work(&c, |w| *w == both).await;
    a.set_busy(None);
    wait_at_work(&c, |w| *w == [(h.me(), Menu::Library)]).await;
    // A member who leaves from a menu is at work no more.
    b.set_busy(Some(Menu::Share));
    wait_at_work(&h, |w| w.contains(&(b.me(), Menu::Share))).await;
    let gone = b.me();
    b.leave().await;
    wait_at_work(&c, |w| w.iter().all(|(m, _)| *m != gone)).await;
}

/// A member whose connection drops while it works in a menu leaves the board at once, though the
/// room keeps its place for a while: its alien does not stay at the menu for `busy::FORGET_MS`.
#[tokio::test]
async fn a_member_lost_from_a_menu_leaves_the_board() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let mut raw = RawGuest::join(&ticket, "bo").await;
    let bo = raw.me;
    wait_state(&a, |s| s.members.len() == 3).await;
    raw.send_msg(&GuestMsg::Busy(Some(Menu::Share.to_byte())))
        .await;
    wait_at_work(&a, |w| *w == [(bo, Menu::Share)]).await;
    // Not the code a member closes with when it leaves, so the host counts bo as lost.
    raw.conn.close(0u32.into(), b"gone");
    wait_state(&h, |s| s.members.get(&bo).is_some_and(|m| m.is_away())).await;
    wait_at_work(&a, |w| w.is_empty()).await;
}

#[tokio::test]
async fn peers_below_25_hear_no_shot_or_board_and_stay() {
    let (h, ticket) = host().await;
    let mut old = RawGuest::join_old(&ticket, "old").await;
    let mut dev = RawGuest::join_speaking(&ticket, "dev", ALPN_21).await;
    let mut dialog = RawGuest::join_speaking(&ticket, "dialog", ALPN_22).await;
    let mut looks = RawGuest::join_speaking(&ticket, "looks", ALPN_23).await;
    let mut votes = RawGuest::join_speaking(&ticket, "votes", ALPN_24).await;
    let alpns = [&old, &dev, &dialog, &looks, &votes].map(|r| r.conn.alpn());
    assert_eq!(alpns, [ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24]);
    let a = guest(&ticket, "ann").await;
    wait_state(&a, |s| s.members.len() == 7).await;
    let mut rx = a.shots();
    h.set_busy(Some(Menu::Settings));
    h.intent(Intent::SetMode(ModeKind::Elected));
    let want = Shot {
        from: h.me(),
        target: Target::Mode,
    };
    assert_eq!(shots(&mut rx).await, [want]);
    wait_at_work(&a, |w| *w == [(h.me(), Menu::Settings)]).await;
    // Peers that join while someone is at work: the board right after their Welcome is skipped too.
    let mut late_old = RawGuest::join_old(&ticket, "late-old").await;
    let mut late_votes = RawGuest::join_speaking(&ticket, "late-votes", ALPN_24).await;
    wait_state(&a, |s| s.members.len() == 9).await;
    for raw in [&mut old, &mut dev, &mut dialog, &mut looks, &mut votes] {
        let read = drain(raw).await;
        assert!(
            read.iter()
                .any(|m| matches!(m, HostMsg::State(s) if s.mode == Mode::Elected)),
            "{read:?}"
        );
        quiet_and_kept(raw, &read);
    }
    for raw in [&mut late_old, &mut late_votes] {
        let read = drain(raw).await;
        quiet_and_kept(raw, &read);
    }
}

/// `raw` read no shot and no board, and is still connected.
fn quiet_and_kept(raw: &RawGuest, read: &[HostMsg]) {
    assert!(
        !read
            .iter()
            .any(|m| matches!(m, HostMsg::Shot { .. } | HostMsg::Busy(_))),
        "{read:?}"
    );
    assert!(raw.conn.close_reason().is_none());
}

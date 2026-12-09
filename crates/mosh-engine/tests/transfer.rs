mod common;

use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::ConnectionError;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Reject, RoomState};
use mosh_core::wire::HostMsg;
use mosh_engine::{CLOSE_LEFT, CLOSE_MOVED, Handover, Room, RoomEvent, RoomTicket, TransferError};
use tokio::sync::oneshot;

const HANDOVER: Duration = Duration::from_secs(5);
const GAP: Duration = Duration::from_secs(1);

async fn wait_within(
    room: &Room,
    within: Duration,
    mut pred: impl FnMut(&RoomState) -> bool,
) -> RoomState {
    let mut rx = room.state();
    tokio::time::timeout(within, rx.wait_for(|s| pred(s)))
        .await
        .expect("state never matched")
        .unwrap()
        .clone()
}

async fn host_changed(room: &Room) -> RoomEvent {
    tokio::time::timeout(HANDOVER, async {
        loop {
            match room.next_event().await {
                Some(ev @ RoomEvent::HostChanged { .. }) => return ev,
                Some(_) => continue,
                None => panic!("room closed before the host changed"),
            }
        }
    })
    .await
    .expect("no HostChanged")
}

fn changed(from: Option<&str>, how: Handover) -> RoomEvent {
    RoomEvent::HostChanged {
        from: from.map(str::to_owned),
        how,
    }
}

async fn hears_within(
    from: &Room,
    to: &Room,
    source: SourceId,
    base: u32,
    within: Duration,
) -> bool {
    let key = key(from.me(), source.0);
    tokio::time::timeout(within, async {
        let mut seq = base;
        loop {
            from.send_audio(source, seq, b"pcm");
            seq += 1;
            if let Ok(Some(a)) =
                tokio::time::timeout(Duration::from_millis(20), to.recv_audio()).await
                && a.stream == key
                && a.seq >= base
            {
                return;
            }
        }
    })
    .await
    .is_ok()
}

async fn hears(from: &Room, to: &Room, source: SourceId, base: u32) {
    assert!(
        hears_within(from, to, source, base, HANDOVER).await,
        "audio never arrived"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_transfers_the_room_and_stays_in_it() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let c = guest(&ticket, "cy").await;
    let (hi, ai, bi, ci) = (h.me(), a.me(), b.me(), c.me());
    h.intent(info());
    h.intent(Intent::Enqueue {
        title: "hosts song".into(),
        duration_ms: None,
    });
    a.intent(info());
    b.subscribe(vec![key(hi, 1)]);
    h.subscribe(vec![key(ai, 1)]);
    wait_state(&b, |s| {
        s.members.len() == 4
            && s.is_published(key(hi, 1))
            && s.is_published(key(ai, 1))
            && s.queue.len() == 1
    })
    .await;
    hears(&h, &b, SourceId(1), 0).await;

    let called = Instant::now();
    h.transfer(ai).await.unwrap();
    assert_eq!(host_changed(&h).await, changed(None, Handover::Stayed));
    let gap = hears_within(
        &h,
        &b,
        SourceId(1),
        1_000_000,
        GAP.saturating_sub(called.elapsed()),
    )
    .await;
    assert!(gap, "bo did not hear the old host's share within {GAP:?}");
    eprintln!(
        "bo heard the old host's share {:?} after the call",
        called.elapsed()
    );

    for room in [&a, &b, &c] {
        assert_eq!(
            host_changed(room).await,
            changed(Some("host"), Handover::Stayed)
        );
    }

    let settled = |s: &RoomState| {
        s.host == ai && s.members.len() == 4 && s.members.values().all(|m| !m.is_away())
    };
    for room in [&h, &a, &b, &c] {
        let s = wait_within(room, HANDOVER, settled).await;
        assert_eq!(s.term, 1, "one rise, not two");
        assert!(s.members.contains_key(&hi), "the old host is a member");
        assert!(s.is_published(key(hi, 1)), "its share is still listed");
        assert!(s.is_published(key(ai, 1)));
        let titles: Vec<&str> = s.queue.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["hosts song"], "its queue entry is still queued");
        assert_eq!(s.queue[0].owner, hi);
        assert!(s.former.is_empty(), "nobody left: {:?}", s.former);
    }
    assert_eq!((h.me(), a.me(), b.me(), c.me()), (hi, ai, bi, ci));
    assert!(a.is_host());
    assert!(!h.is_host() && !b.is_host() && !c.is_host());

    hears(&h, &b, SourceId(1), 2_000_000).await;
    hears(&a, &h, SourceId(1), 2_000_000).await;

    assert!(h.invite(InvitePolicy::OPEN, None).await.is_err());
    assert!(h.gate().is_none(), "the old host has no gate");
    let (_, fresh) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    let old_link = RoomTicket {
        addr: fresh.addr.clone(),
        invite: ticket.invite,
    };
    let why = Room::join(endpoint().await, &old_link, "eve".into()).await;
    let why = format!("{:#}", why.err().expect("the old link still admits"));
    assert!(why.contains("did not accept this invite"), "{why}");
    let dee = guest(&fresh, "dee").await;
    wait_within(&a, HANDOVER, |s| s.members.len() == 5).await;
    h.intent(Intent::SetMode(mosh_core::room::ModeKind::Queue));
    let ev = tokio::time::timeout(HANDOVER, async {
        loop {
            if let Some(RoomEvent::Rejected(r)) = h.next_event().await {
                return r;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(ev, Reject::NotHost);

    dee.leave().await;
    a.end().await;
    h.leave().await;
    b.leave().await;
    c.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_old_host_does_not_wait_for_a_guest_that_never_reads() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    let deaf = RawGuest::join(&ticket, "deaf").await;
    wait_state(&a, |s| s.members.len() == 3).await;
    h.intent(info());
    a.subscribe(vec![key(h.me(), 1)]);
    wait_state(&a, |s| s.is_published(key(h.me(), 1))).await;

    let called = Instant::now();
    h.transfer(ai).await.unwrap();
    assert_eq!(host_changed(&h).await, changed(None, Handover::Stayed));
    let waited = called.elapsed();
    assert!(
        waited < Duration::from_millis(1500),
        "the old host waited {waited:?} for a guest that never reads"
    );

    hears(&h, &a, SourceId(1), 1_000_000).await;

    let closed = tokio::time::timeout(HANDOVER, deaf.conn.closed())
        .await
        .unwrap();
    let ConnectionError::ApplicationClosed(c) = closed else {
        panic!("closed with {closed:?}");
    };
    assert_eq!(c.error_code, CLOSE_MOVED.into());
    assert_eq!(&c.reason[..], &[ai.0], "the close names the new host");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_knock_at_the_old_host_ends_and_says_why() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    wait_state(&a, |s| s.members.len() == 2).await;
    let ask = InvitePolicy {
        approval: true,
        ..InvitePolicy::OPEN
    };
    let (_, link) = h.invite(ask, None).await.unwrap();
    let (tx, rx) = oneshot::channel();
    let ep = endpoint().await;
    let knock =
        tokio::spawn(async move { Room::join_knocking(ep, &link, "cy".into(), Some(tx)).await });
    tokio::time::timeout(WAIT, rx).await.unwrap().unwrap();
    let mut gate = h.gate().unwrap();
    tokio::time::timeout(WAIT, gate.wait_for(|g| g.knocks.len() == 1))
        .await
        .expect("the knock never showed")
        .unwrap();

    h.transfer(ai).await.unwrap();
    let joined = tokio::time::timeout(HANDOVER, knock)
        .await
        .unwrap()
        .unwrap();
    let why = format!("{:#}", joined.err().expect("the knock got in"));
    assert!(
        why.contains("The host changed. Ask for a new link."),
        "{why}"
    );
    wait_within(&h, HANDOVER, |s| s.host == ai).await;
    assert!(h.gate().is_none(), "the old host has no knocks to show");
    let s = wait_within(&a, HANDOVER, |s| s.host == ai).await;
    assert_eq!(s.members.len(), 2, "the knocker never joined");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_to_myself_an_away_member_or_a_stranger_changes_nothing() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let raw = RawGuest::join(&ticket, "bo").await;
    let (hi, ai, bi) = (h.me(), a.me(), raw.me);
    wait_state(&h, |s| s.members.len() == 3).await;
    raw.conn.close(0u32.into(), b"");
    wait_within(&h, HANDOVER, |s| s.members[&bi].is_away()).await;
    let before = h.state().borrow().clone();

    let refused = |e: anyhow::Error| {
        e.downcast_ref::<TransferError>() == Some(&TransferError::Refused(Reject::BadHeir))
    };
    assert!(refused(h.transfer(bi).await.unwrap_err()), "away member");
    assert!(
        refused(h.transfer(MemberIdx(9)).await.unwrap_err()),
        "non-member"
    );
    let me = h.transfer(hi).await.unwrap_err();
    assert!(
        format!("{me:#}").contains("cannot hand the room to yourself"),
        "{me:#}"
    );
    assert!(a.transfer(hi).await.is_err());

    assert!(h.is_host());
    let after = h.state().borrow().clone();
    assert_eq!((after.host, after.term, after.epoch), (hi, 0, before.epoch));
    assert_eq!(after.members, before.members);
    for room in [&h, &a] {
        let seen = tokio::time::timeout(Duration::from_millis(300), room.next_event()).await;
        assert!(
            !matches!(seen, Ok(Some(RoomEvent::HostChanged { .. }))),
            "{seen:?}"
        );
    }
    h.intent(info());
    wait_within(&a, WAIT, |s| s.is_published(key(hi, 1))).await;
    a.subscribe(vec![key(hi, 1)]);
    hears(&h, &a, SourceId(1), 0).await;
    h.transfer(ai).await.unwrap();
    wait_within(&h, HANDOVER, |s| s.host == ai).await;
}

/// The host shares and queues a song with one guest, the only member who could take the room.
async fn a_room_of_two(h: &Room, ticket: &RoomTicket, name: &str) -> RawGuest {
    let guest = RawGuest::join(ticket, name).await;
    h.intent(info());
    h.intent(Intent::Enqueue {
        title: "hosts song".into(),
        duration_ms: None,
    });
    wait_state(h, |s| {
        s.members.len() == 2 && s.is_published(key(h.me(), 1)) && s.queue.len() == 1
    })
    .await;
    guest
}

/// The old host hosts again, at its own index, with its share and its queue entry, at a term
/// above the transfer's.
async fn kept_the_room(h: &Room, before: &RoomState) {
    let hi = before.host;
    let s = wait_within(h, HANDOVER, |s| s.host == hi && s.term > before.term + 1).await;
    assert!(h.is_host());
    assert_eq!(h.me(), hi);
    assert!(s.is_published(key(hi, 1)), "its share is still listed");
    assert_eq!(s.queue.len(), 1, "its queue entry is still queued");
    assert_eq!(s.queue[0].owner, hi);
    let seen = tokio::time::timeout(Duration::from_millis(300), h.next_event()).await;
    assert!(
        !matches!(seen, Ok(Some(RoomEvent::HostChanged { .. }))),
        "{seen:?}"
    );
    assert!(h.invite(InvitePolicy::OPEN, None).await.is_ok(), "it hosts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_old_host_keeps_the_room_when_the_target_never_reads_it() {
    let (h, ticket) = host().await;
    let deaf = a_room_of_two(&h, &ticket, "deaf").await;
    let di = deaf.me;
    let before = h.state().borrow().clone();

    let called = Instant::now();
    let answer = h.transfer(di).await;
    assert!(called.elapsed() < HANDOVER, "{:?}", called.elapsed());
    kept_the_room(&h, &before).await;
    let why = answer.expect_err("a member that never read the state took the room");
    assert_eq!(
        why.downcast_ref(),
        Some(&TransferError::NotTaken),
        "{why:#}"
    );
    let s = h.state().borrow().clone();
    assert!(s.members[&di].is_away(), "the target is away");

    let closed = tokio::time::timeout(HANDOVER, deaf.conn.closed())
        .await
        .unwrap();
    assert!(
        !matches!(&closed, ConnectionError::ApplicationClosed(c) if c.error_code == CLOSE_MOVED.into()),
        "the target was told the room moved: {closed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_old_host_keeps_the_room_when_the_target_leaves_as_it_gets_it() {
    let (h, ticket) = host().await;
    let mut bo = a_room_of_two(&h, &ticket, "bo").await;
    let bi = bo.me;
    let before = h.state().borrow().clone();

    let leaves = tokio::spawn(async move {
        while let Some(msg) = bo.next_msg().await {
            if matches!(msg, HostMsg::State(s) if s.host == bi) {
                bo.conn.close(CLOSE_LEFT.into(), b"left");
                // Its endpoint must outlive the close, or the close is never sent.
                return bo;
            }
        }
        panic!("bo never got the state that names it");
    });
    let answer = h.transfer(bi).await;
    let _bo = tokio::time::timeout(HANDOVER, leaves)
        .await
        .unwrap()
        .unwrap();
    kept_the_room(&h, &before).await;
    let why = answer.expect_err("a member that left took the room");
    assert_eq!(
        why.downcast_ref(),
        Some(&TransferError::NotTaken),
        "{why:#}"
    );
    wait_within(&h, HANDOVER, |s| !s.members.contains_key(&bi)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_transfer_leaves_the_other_guests_where_they_are() {
    let (h, ticket) = host().await;
    let hi = h.me();
    let b = guest(&ticket, "bo").await;
    let bi = b.me();
    let deaf = RawGuest::join(&ticket, "deaf").await;
    h.intent(info());
    h.intent(Intent::Enqueue {
        title: "hosts song".into(),
        duration_ms: None,
    });
    wait_state(&b, |s| {
        s.members.len() == 3 && s.is_published(key(hi, 1)) && s.queue.len() == 1
    })
    .await;
    b.subscribe(vec![key(hi, 1)]);
    hears(&h, &b, SourceId(1), 0).await;
    let before = h.state().borrow().clone();

    let answer = h.transfer(deaf.me).await;
    assert_eq!(
        answer.expect_err("took the room").downcast_ref(),
        Some(&TransferError::NotTaken)
    );
    kept_the_room(&h, &before).await;
    let s = wait_within(&b, HANDOVER, |s| s.term > before.term + 1).await;
    assert_eq!((s.host, b.me()), (hi, bi), "bo still follows the same host");
    let seen = tokio::time::timeout(Duration::from_millis(500), b.next_event()).await;
    assert!(
        !matches!(
            seen,
            Ok(Some(
                RoomEvent::HostChanged { .. } | RoomEvent::Reconnecting
            ))
        ),
        "bo saw {seen:?}"
    );
    assert!(!b.is_host());
    hears(&h, &b, SourceId(1), 1_000_000).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_leaves_as_its_transfer_returns_still_hands_over_the_room() {
    let (h, ticket) = host().await;
    let b = guest(&ticket, "bo").await;
    let c = guest(&ticket, "cy").await;
    let (hi, bi, ci) = (h.me(), b.me(), c.me());
    wait_state(&c, |s| s.members.len() == 3).await;

    h.transfer(bi).await.unwrap();
    h.leave().await;
    assert_eq!(
        host_changed(&c).await,
        changed(Some("host"), Handover::Stayed),
        "cy read the state that names bo"
    );
    // The old host stopped searching before it joined bo, so it says no goodbye: bo lists it as
    // away until `AWAY_GRACE` ends.
    let s = wait_within(&b, HANDOVER, |s| {
        s.host == bi && s.members.get(&ci).is_some_and(|m| !m.is_away())
    })
    .await;
    assert!(s.members.get(&hi).is_none_or(|m| m.is_away()), "{s:?}");
}

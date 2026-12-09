mod common;

use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::ConnectionError;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Reject, RoomState};
use mosh_engine::{CLOSE_MOVED, Handover, Room, RoomEvent, RoomTicket};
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

    let refused = |e: anyhow::Error| e.downcast_ref::<Reject>() == Some(&Reject::BadHeir);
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

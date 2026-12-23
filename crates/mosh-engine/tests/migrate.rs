//! Host migration on real loopback endpoints: the host leaves and the room carries on.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::ConnectionError;
use iroh::{Endpoint, SecretKey};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Member, Profile, RoomState};
use mosh_core::wire::{FrameDecoder, GuestMsg, HostMsg, encode_frame};
use mosh_engine::{CLOSE_MOVED, Handover, Relays, Room, RoomEvent, RoomTicket, bind};
use tokio::sync::oneshot;

/// A graceful hand-off on loopback must be done within this, audio included.
const HANDOFF: Duration = Duration::from_secs(5);
/// A guest dials the member the room was handed to for its 4 s turn, then says it is
/// reconnecting and searches on.
const TURN: Duration = Duration::from_secs(10);

/// The next event, which must not be `HostChanged`.
async fn next_without_host_change(room: &Room, within: Duration) -> RoomEvent {
    match tokio::time::timeout(within, room.next_event()).await {
        Ok(Some(RoomEvent::HostChanged { from, .. })) => panic!("accepted a host after {from:?}"),
        Ok(Some(ev)) => ev,
        Ok(None) => panic!("room closed without an event"),
        Err(_) => panic!("no event"),
    }
}

fn direct(ep: &Endpoint) -> PeerAddr {
    PeerAddr {
        relay: None,
        direct: ep.addr().ip_addrs().copied().collect(),
    }
}

/// Who left, from the next `HostChanged`, skipping other events. It must be a hand-off.
async fn host_changed(room: &Room) -> String {
    tokio::time::timeout(WAIT, async {
        loop {
            match room.next_event().await {
                Some(RoomEvent::HostChanged {
                    from: Some(from),
                    how: Handover::Left,
                }) => return from,
                Some(_) => continue,
                None => panic!("room closed before the host changed"),
            }
        }
    })
    .await
    .expect("no HostChanged")
}

/// Sends audio from `from` until `to` hears it on `key`.
async fn hears(from: &Room, to: &Room, source: SourceId) {
    let key = key(from.me(), source.0);
    tokio::time::timeout(HANDOFF, async {
        let mut seq = 0;
        loop {
            from.send_audio(source, seq, b"pcm");
            seq += 1;
            if let Ok(Some(a)) =
                tokio::time::timeout(Duration::from_millis(50), to.recv_audio()).await
                && a.stream == key
            {
                return;
            }
        }
    })
    .await
    .expect("audio never arrived");
}

#[tokio::test]
async fn the_oldest_guest_takes_over_when_the_host_leaves() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let (hi, ai, bi) = (h.me(), a.me(), b.me());
    h.intent(info());
    a.intent(info());
    b.intent(Intent::Enqueue {
        title: "song".into(),
        duration_ms: None,
    });
    b.subscribe(vec![key(ai, 1)]);
    wait_state(&b, |s| {
        s.is_published(key(hi, 1)) && s.is_published(key(ai, 1)) && s.queue.len() == 1
    })
    .await;
    hears(&a, &b, SourceId(1)).await;

    let started = Instant::now();
    h.leave().await;
    let settled = |s: &RoomState| {
        s.host == ai && s.members.len() == 2 && s.members.values().all(|m| !m.is_away())
    };
    let sa = wait_within(&a, HANDOFF, settled).await;
    let sb = wait_within(&b, HANDOFF, |s| settled(s) && s.epoch == sa.epoch).await;
    assert_eq!(sa, sb, "both guests hold the same room");
    assert_eq!(sa.term, 1);
    assert!(!sa.members.contains_key(&hi), "the old host is gone");
    assert!(sa.is_published(key(ai, 1)), "ann's share carried over");
    assert!(
        !sa.is_published(key(hi, 1)),
        "the old host's share went with it"
    );
    let titles: Vec<&str> = sa.queue.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["song"], "bo's queue entry carried over");
    assert_eq!((a.me(), b.me()), (ai, bi), "indices stay put");

    // Bo's subscription carried over, so ann's audio reaches it through the new host.
    hears(&a, &b, SourceId(1)).await;
    assert!(started.elapsed() < HANDOFF, "took {:?}", started.elapsed());

    // Bo's intents reach the new host. Only the new host invites, and its invites point at it.
    b.intent(Intent::Enqueue {
        title: "next".into(),
        duration_ms: None,
    });
    wait_state(&a, |s| s.queue.len() == 2).await;
    let (_, invite) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    assert_eq!(invite.addr.id.as_bytes(), &sa.members[&ai].peer.0);
    assert!(b.invite(InvitePolicy::OPEN, None).await.is_err());
    assert!(b.gate().is_none());
    assert_eq!(host_changed(&b).await, "host");
    assert_eq!(host_changed(&a).await, "host");
}

#[tokio::test]
async fn a_hand_off_passes_over_a_guest_that_only_listens() {
    let (h, ticket) = host().await;
    let me = Profile::listener("ear", Default::default());
    let ear = Room::join(endpoint().await, &ticket, me).await.unwrap();
    let a = guest(&ticket, "ann").await;
    let (ei, ai) = (ear.me(), a.me());

    h.leave().await;
    let settled = |s: &RoomState| {
        s.host == ai && s.members.len() == 2 && s.members.values().all(|m| !m.is_away())
    };
    let sa = wait_within(&a, HANDOFF, settled).await;
    wait_within(&ear, HANDOFF, |s| settled(s) && s.epoch == sa.epoch).await;
    assert!(sa.members[&ei].listen_only);
}

#[tokio::test]
async fn the_member_the_host_picked_takes_over() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let bi = b.me();
    h.intent(Intent::SetHeir(Some(bi)));
    wait_state(&a, |s| s.heir == Some(bi)).await;
    h.leave().await;
    let s = wait_within(&a, HANDOFF, |s| {
        s.host == bi && s.members.values().all(|m| !m.is_away())
    })
    .await;
    assert_eq!((s.term, s.heir, s.members.len()), (1, None, 2));
}

#[tokio::test]
async fn ending_the_room_ends_it_for_everyone() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&a, |s| s.members.len() == 3).await;
    h.end().await;
    for g in [&a, &b] {
        let ev = tokio::time::timeout(WAIT, g.next_event()).await.unwrap();
        // Its own event, so the app forgets the room instead of offering a rejoin that fails.
        assert!(matches!(&ev, Some(RoomEvent::Ended)), "got {ev:?}");
    }
}

#[tokio::test]
async fn ending_the_room_says_so_on_the_control_stream_before_closing() {
    let (h, ticket) = host().await;
    let mut raw = RawGuest::join(&ticket, "raw").await;
    h.end().await;
    // The close alone can be lost, and a guest that misses it would search for a minute.
    let ended = tokio::time::timeout(WAIT, async {
        while let Some(msg) = raw.next_msg().await {
            if msg == HostMsg::Ended {
                return true;
            }
        }
        false
    })
    .await
    .unwrap();
    assert!(ended, "the stream ended without Ended");
    let closed = tokio::time::timeout(WAIT, raw.conn.closed()).await.unwrap();
    let ConnectionError::ApplicationClosed(c) = closed else {
        panic!("closed with {closed:?}");
    };
    assert_eq!(c.error_code, mosh_engine::CLOSE_ROOM_ENDED.into());
}

#[tokio::test]
async fn a_room_of_two_hands_off_and_admits_new_guests() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    wait_state(&a, |s| s.members.len() == 2).await;
    h.leave().await;
    wait_within(&a, HANDOFF, |s| s.host == ai && s.members.len() == 1).await;
    // The new host's own invite admits a newcomer.
    let (_, invite) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    let c = guest(&invite, "cy").await;
    let s = wait_state(&a, |s| s.members.len() == 2).await;
    assert_eq!(s.members[&c.me()].name, "cy");
}

#[tokio::test]
async fn a_guest_that_does_not_read_the_hand_off_is_told_where_to_go() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    // A guest that never reads the control stream, so it never sees the hand-off snapshot.
    let raw = RawGuest::join(&ticket, "deaf").await;
    wait_state(&a, |s| s.members.len() == 3).await;
    let started = Instant::now();
    h.leave().await;
    let closed = tokio::time::timeout(WAIT, raw.conn.closed()).await.unwrap();
    let ConnectionError::ApplicationClosed(c) = closed else {
        panic!("closed with {closed:?}");
    };
    assert_eq!(c.error_code, CLOSE_MOVED.into());
    assert_eq!(&c.reason[..], &[ai.0], "the close names the new host");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the host waited {:?} for a guest that never read",
        started.elapsed()
    );
}

/// A member's address is only a hint: a guest dials the new host's key, so an endpoint at that
/// address with another key never gets the guest's `Hello`.
#[tokio::test]
async fn a_stranger_at_the_new_host_s_address_never_gets_the_hello() {
    let stranger = endpoint().await;
    let at = *stranger.addr().ip_addrs().next().unwrap();
    let dials = Arc::new(AtomicUsize::new(0));
    let opened = Arc::new(AtomicUsize::new(0));
    let (d, o) = (dials.clone(), opened.clone());
    tokio::spawn(async move {
        while let Some(incoming) = stranger.accept().await {
            d.fetch_add(1, Relaxed);
            let Ok(accepting) = incoming.accept() else {
                continue;
            };
            let o = o.clone();
            tokio::spawn(async move {
                if let Ok(conn) = accepting.await
                    && conn.accept_bi().await.is_ok()
                {
                    o.fetch_add(1, Relaxed);
                }
            });
        }
    });

    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    // Bo claims the stranger's address as its own and is the host's pick.
    let addr = PeerAddr {
        relay: None,
        direct: vec![at],
    };
    let raw = RawGuest::join_with(endpoint().await, &ticket, "bo", addr).await;
    h.intent(Intent::SetHeir(Some(raw.me)));
    wait_state(&a, |s| s.heir == Some(raw.me)).await;
    h.leave().await;
    wait_within(&a, HANDOFF, |s| s.host == raw.me).await;
    // Ann dials bo's key at the hinted address for bo's turn, then searches on. The TLS handshake
    // fails every time, so the stranger never sees a stream, let alone a `Hello`.
    let ev = next_without_host_change(&a, TURN).await;
    assert_eq!(ev, RoomEvent::Reconnecting);
    assert!(dials.load(Relaxed) > 1, "ann did not keep trying");
    assert_eq!(opened.load(Relaxed), 0, "the stranger got a connection");
    assert_eq!(a.me(), ai);
}

/// The member the room was handed to answers with a room that a non-member hosts. The guest
/// refuses it, keeps trying, and searches on; it never shows the forged room.
#[tokio::test]
async fn a_welcome_that_names_a_non_member_as_host_is_refused() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    let bo_ep = endpoint().await;
    let raw = RawGuest::join_with(bo_ep.clone(), &ticket, "bo", direct(&bo_ep)).await;
    h.intent(Intent::SetHeir(Some(raw.me)));
    let trusted = wait_state(&a, |s| s.heir == Some(raw.me)).await;

    // Bo's endpoint answers every Hello with a room hosted by a key nobody knows.
    let mut forged = trusted.clone();
    forged.members.remove(&MemberIdx(0));
    let mallory = MemberIdx(9);
    forged.members.insert(
        mallory,
        Member {
            peer: PeerId([0xee; 32]),
            name: "mallory".into(),
            ..forged.members[&ai].clone()
        },
    );
    forged.host = mallory;
    forged.heir = None;
    forged.term = trusted.term + 1;
    let welcomes = Arc::new(AtomicUsize::new(0));
    let sent = welcomes.clone();
    tokio::spawn(async move {
        while let Some(incoming) = bo_ep.accept().await {
            let Ok(accepting) = incoming.accept() else {
                continue;
            };
            let (forged, sent) = (forged.clone(), sent.clone());
            tokio::spawn(async move {
                let Ok(conn) = accepting.await else { return };
                let Ok((mut send, mut recv)) = conn.accept_bi().await else {
                    return;
                };
                let mut dec = FrameDecoder::<GuestMsg>::new();
                let mut buf = [0u8; 4096];
                while !matches!(dec.next_msg(), Ok(Some(GuestMsg::Hello { .. }))) {
                    let Ok(Some(n)) = recv.read(&mut buf).await else {
                        return;
                    };
                    dec.push(&buf[..n]);
                }
                let welcome = HostMsg::Welcome {
                    you: ai,
                    state: forged,
                };
                if send.write_all(&encode_frame(&welcome)).await.is_ok() {
                    sent.fetch_add(1, Relaxed);
                }
                let _ = conn.closed().await;
            });
        }
    });

    let mut seen = a.state();
    h.leave().await;
    let ev = next_without_host_change(&a, TURN).await;
    assert_eq!(ev, RoomEvent::Reconnecting);
    assert!(
        welcomes.load(Relaxed) > 0,
        "the forged Welcome never went out"
    );
    assert!(
        seen.borrow_and_update().host != mallory,
        "ann shows the forged room"
    );
    drop(raw);
}

/// A member that never reaches the new host keeps its place for 20 s, then is dropped.
#[tokio::test]
async fn a_member_that_does_not_follow_is_dropped_after_the_grace() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    let raw = RawGuest::join(&ticket, "bo").await;
    wait_state(&a, |s| s.members.len() == 3).await;
    h.leave().await;
    let s = wait_within(&a, HANDOFF, |s| s.host == ai).await;
    assert!(s.members[&raw.me].is_away(), "bo keeps its place");
    let started = Instant::now();
    wait_within(&a, Duration::from_secs(25), |s| {
        !s.members.contains_key(&raw.me)
    })
    .await;
    assert!(
        started.elapsed() > Duration::from_secs(15),
        "dropped after {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn the_member_index_is_never_host_by_default() {
    // The host is whoever the state names, not index 0: after a hand-off, index 0 is free and a
    // newcomer that takes it is a guest.
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    wait_state(&a, |s| s.members.len() == 2).await;
    h.leave().await;
    wait_within(&a, HANDOFF, |s| s.host == ai && s.members.len() == 1).await;
    let (_, invite) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    let c = guest(&invite, "cy").await;
    assert_eq!(c.me(), MemberIdx(0));
    c.intent(Intent::SetMode(mosh_core::room::ModeKind::Elected));
    let ev = tokio::time::timeout(WAIT, c.next_event()).await.unwrap();
    assert!(
        matches!(
            ev,
            Some(RoomEvent::Rejected(mosh_core::room::Reject::NotHost))
        ),
        "got {ev:?}"
    );
}

/// Invites die with the host that made them. The new host lets the old host and every member
/// back in on their keys, with no link, and refuses anyone else.
#[tokio::test]
async fn a_new_host_lets_its_room_back_in_on_their_keys_and_no_one_else() {
    let old = SecretKey::generate();
    let ep = bind(old.clone(), Relays::Disabled).await.unwrap();
    let h = Room::host(ep, "host".into()).await.unwrap();
    let (_, ticket) = h.invite(InvitePolicy::OPEN, None).await.unwrap();
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    wait_state(&a, |s| s.members.len() == 2).await;
    h.leave().await;
    wait_within(&a, HANDOFF, |s| s.host == ai && s.members.len() == 1).await;
    assert!(a.gate().unwrap().borrow().invites.is_empty());
    // The old link's token, pointed at the new host.
    let ask = InvitePolicy {
        approval: true,
        ..InvitePolicy::OPEN
    };
    let (_, fresh) = a.invite(ask, None).await.unwrap();
    let moved = RoomTicket {
        addr: fresh.addr,
        invite: ticket.invite,
    };
    let stranger = Room::join(endpoint().await, &moved, "eve".into()).await;
    let why = format!("{:#}", stranger.err().expect("a stranger got in"));
    assert!(why.contains("did not accept this invite"), "{why}");
    let ep = bind(old, Relays::Disabled).await.unwrap();
    let back = Room::join(ep, &moved, "host".into()).await.unwrap();
    wait_state(&a, |s| s.members.contains_key(&back.me())).await;
}

/// A guest knocking at a host that hands off has no state to follow, so its join ends and says
/// why.
#[tokio::test]
async fn a_knock_at_a_host_that_hands_off_ends_and_says_why() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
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
    h.leave().await;
    let joined = tokio::time::timeout(WAIT, knock).await.unwrap().unwrap();
    let why = format!("{:#}", joined.err().expect("the knock got in"));
    assert!(
        why.contains("The host changed. Ask for a new link."),
        "{why}"
    );
}

#[tokio::test]
async fn a_member_s_gate_watch_shows_the_gate_once_it_takes_over() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let ai = a.me();
    let mut gate = a.gate_watch();
    assert!(gate.borrow().invites.is_empty(), "a guest has no gate");
    wait_state(&a, |s| s.members.len() == 2).await;
    h.leave().await;
    wait_within(&a, HANDOFF, |s| s.host == ai).await;
    let (id, _) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    tokio::time::timeout(
        WAIT,
        gate.wait_for(|g| g.invites.iter().any(|i| i.id == id)),
    )
    .await
    .expect("the watch never showed the new host's invite")
    .expect("the watch closed");
}

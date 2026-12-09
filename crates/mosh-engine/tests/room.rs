mod common;

use std::time::{Duration, Instant};

use common::*;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::invite::InviteToken;
use mosh_core::room::{Intent, ModeKind, Reject, START_WAIT_MS};
use mosh_core::wire::{ALPN, ALPN_20, ALPN_21, ALPN_22, ALPN_23, GuestMsg};
use mosh_engine::{CLOSE_LEFT, Room, RoomEvent, RoomTicket};

async fn no_audio_within(room: &mut mosh_engine::Room, ms: u64) -> bool {
    tokio::time::timeout(Duration::from_millis(ms), room.recv_audio())
        .await
        .is_err()
}

#[tokio::test]
async fn host_and_guest_agree_on_two_members() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    let hs = wait_state(&host, |s| s.members.len() == 2).await;
    let gs = wait_state(&g, |s| s.members.len() == 2 && s.epoch == hs.epoch).await;
    assert_eq!(hs, gs);
    assert_ne!(host.me(), g.me());
}

#[tokio::test]
async fn a_made_up_invite_fails_and_host_state_is_unchanged() {
    let (host, ticket) = host().await;
    let before = host.state().borrow().clone();
    let bad = RoomTicket {
        addr: ticket.addr.clone(),
        invite: InviteToken([7; 16]),
    };
    let refused = mosh_engine::Room::join(endpoint().await, &bad, "eve".into()).await;
    let why = format!("{:#}", refused.err().expect("joined with a made-up invite"));
    assert!(why.contains("did not accept this invite"), "{why}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*host.state().borrow(), before);
}

#[tokio::test]
async fn forged_member_byte_is_restamped() {
    let (host, ticket) = host().await;
    let mut raw = RawGuest::join(&ticket, "mallory").await;
    raw.send_msg(&GuestMsg::Intent(info())).await;
    let real = raw.me;
    host.subscribe(vec![key(real, 1)]);
    wait_state(&host, |s| s.is_published(key(real, 1))).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    raw.send_raw_audio(host.me(), 1, 42, b"hello");
    let got = tokio::time::timeout(WAIT, host.recv_audio())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.stream, key(real, 1));
    assert_eq!(got.seq, 42);
    assert_eq!(&got.payload[..], b"hello");
}

#[tokio::test]
async fn unpublished_source_is_not_forwarded() {
    let (mut host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    host.subscribe(vec![key(g.me(), 5)]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    for seq in 0..5 {
        g.send_audio(SourceId(5), seq, b"x");
    }
    assert!(no_audio_within(&mut host, 400).await);
    assert!(host.drops().unpublished >= 1);
}

#[tokio::test]
async fn burst_is_capped_by_the_token_bucket() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    g.intent(info());
    host.subscribe(vec![key(g.me(), 1)]);
    wait_state(&host, |s| s.is_published(key(g.me(), 1))).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let start = Instant::now();
    for seq in 0..500 {
        g.send_audio(SourceId(1), seq, b"x");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut got = 0u32;
    while tokio::time::timeout(Duration::from_millis(20), host.recv_audio())
        .await
        .is_ok()
    {
        got += 1;
    }
    let allowed = 20.0 + 100.0 * start.elapsed().as_secs_f64();
    assert!(got >= 10, "forwarded only {got}");
    assert!(
        f64::from(got) <= allowed.ceil(),
        "forwarded {got}, allowed {allowed}"
    );
    assert!(host.drops().rate_limited > 400);
}

#[tokio::test]
async fn audio_reaches_subscriber_but_not_sender() {
    let (host, ticket) = host().await;
    let mut a = guest(&ticket, "a").await;
    let b = guest(&ticket, "b").await;
    a.intent(info());
    let k = key(a.me(), 1);
    a.subscribe(vec![k]);
    b.subscribe(vec![k]);
    wait_state(&host, |s| s.is_published(k)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    a.send_audio(SourceId(1), 9, b"pcm");
    let got = tokio::time::timeout(WAIT, b.recv_audio())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((got.stream, got.seq, &got.payload[..]), (k, 9, &b"pcm"[..]));
    assert!(no_audio_within(&mut a, 300).await);
}

/// A guest whose connection drops without `Bye` keeps its place while it may reconnect, and is
/// removed once its 20 s grace runs out.
#[tokio::test]
async fn abrupt_disconnect_keeps_the_member_away_then_removes_it() {
    let (host, ticket) = host().await;
    let raw = RawGuest::join(&ticket, "ann").await;
    wait_state(&host, |s| s.members.len() == 2).await;
    raw.conn.close(0u32.into(), b"gone");
    let dropped = Instant::now();
    wait_state(&host, |s| {
        s.members.get(&raw.me).is_some_and(|m| m.is_away())
    })
    .await;
    let mut rx = host.state();
    tokio::time::timeout(
        Duration::from_secs(25),
        rx.wait_for(|s| s.members.len() == 1),
    )
    .await
    .expect("never removed")
    .unwrap();
    assert!(
        dropped.elapsed() > Duration::from_secs(15),
        "removed after {:?}",
        dropped.elapsed()
    );
}

/// A leaving guest's close can overtake its `Bye`. The close code alone says it left.
#[tokio::test]
async fn a_guest_that_closes_as_left_is_removed_at_once() {
    let (host, ticket) = host().await;
    let raw = RawGuest::join(&ticket, "ann").await;
    wait_state(&host, |s| s.members.len() == 2).await;
    raw.conn.close(CLOSE_LEFT.into(), b"left");
    let mut rx = host.state();
    let s = tokio::time::timeout(
        Duration::from_secs(5),
        rx.wait_for(|s| s.members.len() == 1),
    )
    .await
    .expect("kept the member")
    .unwrap()
    .clone();
    assert!(!s.members.contains_key(&raw.me));
}

#[tokio::test]
async fn the_host_can_kick_a_member_that_is_away() {
    let (host, ticket) = host().await;
    let raw = RawGuest::join(&ticket, "ann").await;
    wait_state(&host, |s| s.members.len() == 2).await;
    raw.conn.close(0u32.into(), b"gone");
    wait_state(&host, |s| {
        s.members.get(&raw.me).is_some_and(|m| m.is_away())
    })
    .await;
    host.kick(raw.me).unwrap();
    wait_state(&host, |s| s.members.len() == 1).await;
}

#[tokio::test]
async fn graceful_leave_removes_member() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    wait_state(&host, |s| s.members.len() == 2).await;
    g.leave().await;
    wait_state(&host, |s| s.members.len() == 1).await;
}

#[tokio::test]
async fn refused_intent_comes_back_as_event() {
    let (_host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    let queue = StreamKey {
        member: MemberIdx(0),
        source: SourceId::QUEUE,
    };
    g.intent(Intent::TakeStage(queue));
    let ev = tokio::time::timeout(WAIT, g.next_event())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev, RoomEvent::Rejected(Reject::UnknownStream(queue)));
}

/// An app before `audiomosh/24` plays no queue in Elected, so the host refuses a vote for its
/// queue, and takes one for the queue of an app on `/24`.
#[tokio::test]
async fn a_vote_for_the_queue_of_an_app_before_24_is_refused() {
    let (host, ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Elected));
    let voter = guest(&ticket, "ann").await;
    let mut owners = Vec::new();
    for (name, alpn, takes) in [
        ("bo", ALPN_20, false),
        ("cy", ALPN_21, false),
        ("ed", ALPN_22, false),
        ("fy", ALPN_23, false),
        ("di", ALPN, true),
    ] {
        let mut owner = RawGuest::join_speaking(&ticket, name, alpn).await;
        let song = Intent::Enqueue {
            title: "a".into(),
            duration_ms: None,
        };
        owner.send_msg(&GuestMsg::Intent(song)).await;
        wait_state(&host, |s| s.has_queued(owner.me)).await;
        let queue = StreamKey {
            member: owner.me,
            source: SourceId::QUEUE,
        };
        voter.intent(Intent::Vote(Some(queue)));
        if takes {
            wait_state(&host, |s| s.members[&voter.me()].vote == Some(queue)).await;
        } else {
            let ev = tokio::time::timeout(WAIT, voter.next_event())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(ev, RoomEvent::Rejected(Reject::UnknownStream(queue)));
            assert_eq!(host.state().borrow().members[&voter.me()].vote, None);
        }
        owners.push(owner);
    }
}

fn song() -> Intent {
    Intent::Enqueue {
        title: "a".into(),
        duration_ms: None,
    }
}

fn queue_of(member: MemberIdx) -> StreamKey {
    StreamKey {
        member,
        source: SourceId::QUEUE,
    }
}

/// The refusal `room` hears within `ms`, if any.
async fn refused_within(room: &Room, ms: u64) -> Option<Reject> {
    let told = async {
        while let Some(ev) = room.next_event().await {
            if let RoomEvent::Rejected(r) = ev {
                return Some(r);
            }
        }
        None
    };
    tokio::time::timeout(Duration::from_millis(ms), told)
        .await
        .ok()
        .flatten()
}

/// A vote that puts a queue on stage picks it, so the voter hears when its owner's app never
/// starts it.
#[tokio::test]
async fn the_voter_hears_when_the_queue_it_picked_does_not_start() {
    let (host, ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Elected));
    let ann = guest(&ticket, "ann").await;
    let mut bo = RawGuest::join_speaking(&ticket, "bo", ALPN).await;
    let boq = queue_of(bo.me);
    bo.send_msg(&GuestMsg::Intent(song())).await;
    wait_state(&host, |s| s.has_queued(bo.me)).await;
    ann.intent(Intent::Vote(Some(boq)));
    wait_state(&host, |s| s.first_seat() == Some(boq)).await;
    let told = refused_within(&ann, START_WAIT_MS + 2_000).await;
    assert_eq!(told, Some(Reject::UnknownStream(boq)));
}

/// When the stage falls to a queue by the room's rules, nobody picked it, so nobody hears that it
/// did not start: ann empties her own queue on stage, and the stage falls to bo's.
#[tokio::test]
async fn a_queue_the_stage_falls_to_tells_nobody_when_it_does_not_start() {
    let (host, ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Elected));
    let ann = guest(&ticket, "ann").await;
    let mut bo = RawGuest::join_speaking(&ticket, "bo", ALPN).await;
    let (annq, boq) = (queue_of(ann.me()), queue_of(bo.me));
    ann.intent(song());
    bo.send_msg(&GuestMsg::Intent(song())).await;
    wait_state(&host, |s| s.has_queued(ann.me()) && s.has_queued(bo.me)).await;
    bo.send_msg(&GuestMsg::Intent(Intent::Vote(Some(boq))))
        .await;
    ann.intent(Intent::Vote(Some(annq)));
    host.intent(Intent::Vote(Some(annq)));
    let s = wait_state(&host, |s| {
        s.first_seat() == Some(annq) && s.members[&bo.me].vote == Some(boq)
    })
    .await;

    let id = s.queue.iter().find(|e| e.owner == ann.me()).unwrap().id;
    ann.intent(Intent::RemoveQueued(id));
    wait_state(&host, |s| s.first_seat() == Some(boq)).await;
    let told = refused_within(&ann, START_WAIT_MS + 2_000).await;
    assert_eq!(
        told, None,
        "ann emptied her own queue and never picked bo's"
    );
    let s = host.state().borrow().clone();
    assert_eq!(
        s.members[&bo.me].vote, None,
        "the wait ran out, and the votes for bo's queue went with it"
    );
}

#[tokio::test]
async fn in_multi_a_guest_sets_its_own_seat_level_and_not_another_members() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    host.intent(Intent::SetMode(ModeKind::Multi));
    host.intent(info());
    g.intent(info());
    let (mine, theirs) = (key(g.me(), 1), key(host.me(), 1));
    let seated = wait_state(&g, |s| s.on_stage(mine) && s.on_stage(theirs)).await;
    assert_eq!(
        seated.stage.len(),
        2,
        "both shares took a seat on their own"
    );

    g.intent(Intent::SetSeatLevel {
        key: theirs,
        level: 5,
    });
    let ev = tokio::time::timeout(WAIT, g.next_event())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev, RoomEvent::Rejected(Reject::NotYours));
    g.intent(Intent::SetSeatLevel {
        key: mine,
        level: 30,
    });
    let s = wait_state(&g, |s| s.seat(mine).is_some_and(|t| t.level == 30)).await;
    assert_eq!(
        s.seat(theirs).unwrap().level,
        100,
        "the host's seat is untouched"
    );
    assert_eq!(s.seat(mine).unwrap().set_by, None);

    host.intent(Intent::SetSeatLevel {
        key: mine,
        level: 10,
    });
    let s = wait_state(&g, |s| s.seat(mine).is_some_and(|t| t.level == 10)).await;
    assert_eq!(s.seat(mine).unwrap().set_by, Some(host.me()));
    assert_eq!(wait_state(&host, |h| h.epoch == s.epoch).await, s);
}

#[tokio::test]
async fn kick_removes_and_notifies() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    wait_state(&host, |s| s.members.len() == 2).await;
    assert!(g.kick(MemberIdx(0)).is_err());
    assert!(host.kick(host.me()).is_err());
    host.kick(g.me()).unwrap();
    wait_state(&host, |s| s.members.len() == 1).await;
    let ev = tokio::time::timeout(WAIT, g.next_event())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev, RoomEvent::Kicked);
}

#[tokio::test]
async fn host_intents_use_the_same_reducer() {
    let (host, _ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Elected));
    wait_state(&host, |s| s.epoch > 1).await;
}

/// AudioMosh 0.2 spoke `audiomosh/1`, with a room secret. Peers on two versions part at the TLS
/// handshake, before any frame: the guest says why, and the host goes on serving its own version.
#[tokio::test]
async fn peers_on_another_version_part_at_the_handshake() {
    const V1: &[u8] = b"audiomosh/1";
    let old_host = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .alpns(vec![V1.to_vec()])
        .bind()
        .await
        .unwrap();
    let old_ticket = RoomTicket {
        addr: old_host.addr(),
        invite: InviteToken([1; 16]),
    };
    tokio::spawn(async move {
        while let Some(incoming) = old_host.accept().await {
            if let Ok(connecting) = incoming.accept() {
                let _ = connecting.await;
            }
        }
    });
    let refused = Room::join(endpoint().await, &old_ticket, "ann".into()).await;
    let why = format!(
        "{:#}",
        refused.err().expect("joined a host on another version")
    );
    assert!(why.contains("another version of AudioMosh"), "{why}");

    let (host, ticket) = host().await;
    let old_guest = endpoint().await.connect(ticket.addr.clone(), V1).await;
    assert!(old_guest.is_err(), "a guest on audiomosh/1 connected");
    let _g = guest(&ticket, "bo").await;
    wait_state(&host, |s| s.members.len() == 2).await;
}

#[test]
fn ticket_round_trips_and_rejects_bad_input() {
    use std::str::FromStr;
    let sk = iroh::SecretKey::generate();
    let t = RoomTicket {
        addr: iroh::EndpointAddr::new(sk.public()),
        invite: InviteToken([9; 16]),
    };
    let s = t.to_string();
    assert!(s.starts_with("mosh2"));
    assert_eq!(s, s.to_lowercase());
    let back = RoomTicket::from_str(&s).unwrap();
    assert_eq!(back.addr, t.addr);
    assert_eq!(back.invite, t.invite);
    assert!(RoomTicket::from_str(&s.replacen("mosh2", "mosh1", 1)).is_err());
    assert!(RoomTicket::from_str(&format!("mosh2{}", "a".repeat(5000))).is_err());
    assert!(RoomTicket::from_str(&format!("{s}aa")).is_err());
    assert!(!format!("{t:?}").contains("9, 9"));
}

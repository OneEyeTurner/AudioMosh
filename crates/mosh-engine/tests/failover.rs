//! Fail-over on real loopback endpoints: the host vanishes and the room carries on.
//!
//! A member that must vanish runs on its own runtime thread. Freezing that thread stops every
//! task of the member at once, its endpoint included, so it sends and answers nothing, like a
//! crashed or sleeping machine. Thawing it lets it carry on where it stopped.

mod common;

use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use common::*;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, RoomState, SourceInfo, SourceKind};
use mosh_core::wire::{ALPN, FrameDecoder, GuestMsg, HostMsg, encode_frame};
use mosh_engine::{Handover, Output, Room, RoomEvent, RoomTicket, Session, SourceInput};
use tokio::sync::{mpsc, oneshot};

/// The design's 13 to 15 s bound for a killed host, plus a second for a loaded runner.
const FAIL_OVER: Duration = Duration::from_secs(16);
const LONG: Duration = Duration::from_secs(40);

/// A member on its own runtime thread.
struct Peer {
    room: Room,
    freeze: mpsc::UnboundedSender<std_mpsc::Receiver<()>>,
}

/// Holds a frozen peer. `thaw` lets it go on; dropping this ends it for good.
struct Frozen(std_mpsc::Sender<()>);

impl Frozen {
    fn thaw(self) {
        let _ = self.0.send(());
    }
}

impl Peer {
    async fn start<F, Fut>(make: F) -> (Peer, Option<RoomTicket>)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = (Room, Option<RoomTicket>)>,
    {
        let (ready_tx, ready_rx) = oneshot::channel();
        let (freeze, mut freeze_rx) = mpsc::unbounded_channel::<std_mpsc::Receiver<()>>();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let _ = ready_tx.send(make().await);
                while let Some(thaw) = freeze_rx.recv().await {
                    // Blocks the only thread of this runtime: every task of the member stops.
                    if thaw.recv().is_err() {
                        return;
                    }
                }
            });
            // Dropping the runtime drops its tasks without running them again, so a member that
            // was ended never sends another packet.
            rt.shutdown_background();
        });
        let (room, ticket) = ready_rx.await.unwrap();
        (Peer { room, freeze }, ticket)
    }

    async fn host(name: &'static str) -> (Peer, RoomTicket) {
        let (p, t) = Peer::start(move || async move {
            let room = Room::host(endpoint().await, name.into()).await.unwrap();
            let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
            (room, Some(ticket))
        })
        .await;
        (p, t.unwrap())
    }

    async fn join(ticket: &RoomTicket, name: &'static str) -> Peer {
        let ticket = ticket.clone();
        let (p, _) = Peer::start(move || async move {
            let room = Room::join(endpoint().await, &ticket, name.into())
                .await
                .unwrap();
            (room, None)
        })
        .await;
        p
    }

    fn freeze(&self) -> Frozen {
        let (tx, rx) = std_mpsc::channel();
        self.freeze.send(rx).unwrap();
        Frozen(tx)
    }
}

impl std::ops::Deref for Peer {
    type Target = Room;
    fn deref(&self) -> &Room {
        &self.room
    }
}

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

/// The events up to and including the first that `pred` picks, within `within`.
async fn events_until(
    room: &Room,
    within: Duration,
    mut pred: impl FnMut(&RoomEvent) -> bool,
) -> Vec<RoomEvent> {
    let mut seen = Vec::new();
    tokio::time::timeout(within, async {
        loop {
            match room.next_event().await {
                Some(ev) => {
                    let done = pred(&ev);
                    seen.push(ev);
                    if done {
                        return;
                    }
                }
                None => panic!("room closed after {seen:?}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no matching event; saw {seen:?}"));
    seen
}

/// Sends audio from `from` until `to` hears it.
async fn hears(from: &Room, to: &Room, source: SourceId) {
    let key = key(from.me(), source.0);
    tokio::time::timeout(WAIT, async {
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

fn settled(host: MemberIdx, members: usize) -> impl Fn(&RoomState) -> bool {
    move |s| {
        s.host == host && s.members.len() == members && s.members.values().all(|m| !m.is_away())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_host_fails_over_to_the_oldest_guest() {
    let (h, ticket) = Peer::host("host").await;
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

    let killed = Instant::now();
    let _dead = h.freeze();
    let sa = wait_within(&a, FAIL_OVER, settled(ai, 2)).await;
    let sb = wait_within(&b, FAIL_OVER, |s| settled(ai, 2)(s) && s.epoch == sa.epoch).await;
    let took = killed.elapsed();
    assert!(took < FAIL_OVER, "took {took:?}");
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
    for g in [&a, &b] {
        let seen = events_until(g, WAIT, |e| matches!(e, RoomEvent::HostChanged { .. })).await;
        assert_eq!(seen[0], RoomEvent::Reconnecting, "{seen:?}");
        assert_eq!(
            seen.last(),
            Some(&RoomEvent::HostChanged {
                from: Some("host".into()),
                how: Handover::Lost
            })
        );
    }
    eprintln!("fail-over took {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_member_takes_over_when_the_successor_is_gone_too() {
    let (h, ticket) = Peer::host("host").await;
    let a = Peer::join(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let c = guest(&ticket, "cy").await;
    let (bi, ci) = (b.me(), c.me());
    c.intent(info());
    wait_state(&b, |s| s.members.len() == 4 && s.is_published(key(ci, 1))).await;

    let killed = Instant::now();
    let (_h, _a) = (h.freeze(), a.freeze());
    // Bo hosts once cy is back. Ann keeps her place until her grace runs out.
    let back =
        move |s: &RoomState| s.host == bi && s.members.get(&ci).is_some_and(|m| !m.is_away());
    let sb = wait_within(&b, LONG, back).await;
    wait_within(&c, WAIT, move |s| back(s) && s.epoch >= sb.epoch).await;
    let took = killed.elapsed();
    eprintln!("two gone took {took:?}");
    assert!(took < Duration::from_secs(25), "took {took:?}");
    assert!(sb.is_published(key(ci, 1)), "cy's share carried over");
    assert_eq!(sb.term, 1);
    assert!(sb.members[&a.me()].is_away());
    wait_within(&b, Duration::from_secs(25), settled(bi, 2)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_host_that_comes_back_steps_down_and_joins_as_a_guest() {
    let (h, ticket) = Peer::host("host").await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let ai = a.me();
    h.intent(info());
    wait_state(&a, |s| s.members.len() == 3).await;

    let frozen = h.freeze();
    wait_within(&a, FAIL_OVER + WAIT, settled(ai, 2)).await;
    wait_within(&b, WAIT, settled(ai, 2)).await;
    frozen.thaw();

    // The old host lost every guest. Its probes find ann hosting at a higher term, and it joins
    // her room as a new member, sharing what it shared.
    let s = wait_within(&h, Duration::from_secs(20), |s| s.host == ai && s.term == 1).await;
    let me = h.me();
    assert_ne!(me, ai);
    assert_eq!(s.members[&me].peer, h.peer(), "it joined as itself");
    let sa = wait_within(&a, WAIT, |s| {
        s.members.len() == 3 && s.is_published(key(me, 1))
    })
    .await;
    assert_eq!(sa.members[&me].name, "host");
    assert!(!h.is_host());
    let seen = events_until(&h, WAIT, |e| matches!(e, RoomEvent::HostChanged { .. })).await;
    assert_eq!(
        seen.last(),
        Some(&RoomEvent::HostChanged {
            from: None,
            how: Handover::Lost
        })
    );
}

/// Every host after an old host lets it back in on its key, so it finds the room even after two
/// fail-overs, when the host it lost to is gone too.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_host_finds_the_room_after_two_fail_overs() {
    let (h, ticket) = Peer::host("host").await;
    let a = Peer::join(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let c = guest(&ticket, "cy").await;
    let (ai, bi, ci) = (a.me(), b.me(), c.me());
    h.intent(info());
    wait_state(&c, |s| s.members.len() == 4).await;

    let first = h.freeze();
    wait_within(&b, LONG, settled(ai, 3)).await;
    wait_within(&c, WAIT, settled(ai, 3)).await;
    let _second = a.freeze();
    let back =
        move |s: &RoomState| s.host == bi && s.members.get(&ci).is_some_and(|m| !m.is_away());
    let sb = wait_within(&b, LONG, back).await;
    assert_eq!(sb.term, 2);
    assert!(sb.members.values().all(|m| m.peer != h.peer()));
    first.thaw();

    // The old host's probe finds bo hosting at term 2, and bo let it in on its key. Ann is frozen
    // and cannot reset the old host's connection to her, so the old host must notice her silence
    // itself: QUIC alone would wait up to a minute after a freeze.
    let s = wait_within(&h, Duration::from_secs(20), |s| s.host == bi && s.term == 2).await;
    assert_eq!(s.members[&h.me()].peer, h.peer(), "it joined as itself");
    assert!(!h.is_host());
    let me = h.me();
    wait_within(&c, WAIT, |s| s.is_published(key(me, 1))).await;
}

/// A searcher closes every key that is not in its last trusted state before it reads a word, so
/// a stranger with a live invite can neither make it host nor learn that it is searching.
#[tokio::test(flavor = "multi_thread")]
async fn a_searcher_closes_a_stranger_before_its_hello() {
    let (h, ticket) = Peer::host("host").await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let ai = a.me();
    wait_state(&a, |s| s.members.len() == 3).await;
    let a_addr = {
        let s = a.state();
        let s = s.borrow();
        let m = &s.members[&ai];
        iroh::EndpointAddr::from_parts(
            iroh::EndpointId::from_bytes(&m.peer.0).unwrap(),
            m.addr.direct.iter().copied().map(iroh::TransportAddr::Ip),
        )
    };
    let _dead = h.freeze();
    events_until(&a, FAIL_OVER, |e| *e == RoomEvent::Reconnecting).await;

    let stranger = endpoint().await;
    for first in [
        GuestMsg::Hello {
            invite: ticket.invite,
            name: "eve".into(),
            addr: Default::default(),
            avatar: Default::default(),
        },
        GuestMsg::Probe,
    ] {
        let conn = stranger.connect(a_addr.clone(), ALPN).await.unwrap();
        let answered = tokio::time::timeout(WAIT, async {
            let (mut send, mut recv) = conn.open_bi().await.ok()?;
            send.write_all(&encode_frame(&first)).await.ok()?;
            let mut dec = FrameDecoder::<HostMsg>::new();
            let mut buf = [0u8; 4096];
            loop {
                if let Ok(Some(msg)) = dec.next_msg() {
                    return Some(msg);
                }
                let n = recv.read(&mut buf).await.ok()??;
                dec.push(&buf[..n]);
            }
        })
        .await
        .expect("the searcher left the connection open");
        assert_eq!(answered, None, "a stranger heard {answered:?}");
    }

    // The room fails over without the stranger.
    let s = wait_within(&b, FAIL_OVER, settled(ai, 2)).await;
    assert!(s.members.values().all(|m| m.name != "eve"));
}

/// The first message on a probe connection, or `None` when the other side closed it unanswered.
async fn probe_answer(from: &iroh::Endpoint, to: iroh::EndpointAddr) -> Option<HostMsg> {
    let conn = from.connect(to, ALPN).await.unwrap();
    tokio::time::timeout(WAIT, async {
        let (mut send, mut recv) = conn.open_bi().await.ok()?;
        send.write_all(&encode_frame(&GuestMsg::Probe)).await.ok()?;
        let mut dec = FrameDecoder::<HostMsg>::new();
        let mut buf = [0u8; 4096];
        loop {
            if let Ok(Some(msg)) = dec.next_msg() {
                return Some(msg);
            }
            let n = recv.read(&mut buf).await.ok()??;
            dec.push(&buf[..n]);
        }
    })
    .await
    .expect("the host left the connection open")
}

/// A probe carries nothing, so the host answers only a key that may rejoin it on its own. A
/// stranger, even one holding a live invite, is closed unanswered. A member hears the host's term
/// and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn a_probe_from_a_stranger_hears_nothing() {
    let (h, ticket) = host().await;
    let member = endpoint().await;
    let raw = RawGuest::join_on(member.clone(), &ticket, "ann").await;
    wait_state(&h, |s| s.members.len() == 2).await;
    let stranger = endpoint().await;
    assert_eq!(probe_answer(&stranger, ticket.addr.clone()).await, None);
    assert_eq!(
        probe_answer(&member, ticket.addr.clone()).await,
        Some(HostMsg::Claim { term: 0 })
    );
    drop(raw);
}

/// The guest of a vanished host has nobody to fail over with. It keeps looking for that host, and
/// when the host comes back it rejoins at its index with its share.
#[tokio::test(flavor = "multi_thread")]
async fn a_room_of_two_waits_for_its_host() {
    let (h, ticket) = Peer::host("host").await;
    let a = guest(&ticket, "ann").await;
    let (hi, ai) = (h.me(), a.me());
    a.intent(info());
    wait_state(&a, |s| s.is_published(key(ai, 1))).await;

    let frozen = h.freeze();
    events_until(&a, FAIL_OVER, |e| *e == RoomEvent::Reconnecting).await;
    // Ann is the first in line, but nobody dials her, so she never hosts.
    let quiet = tokio::time::timeout(Duration::from_secs(8), a.next_event()).await;
    assert!(quiet.is_err(), "got {quiet:?}");
    assert_eq!(a.state().borrow().host, hi);
    frozen.thaw();

    events_until(&a, Duration::from_secs(15), |e| {
        *e == RoomEvent::Reconnected
    })
    .await;
    let s = wait_within(&h, WAIT, settled(hi, 2)).await;
    assert_eq!(a.me(), ai);
    assert!(
        s.is_published(key(ai, 1)),
        "ann's share was kept while she was away"
    );
    assert_eq!(s.term, 0);
}

/// A guest whose own connection drops is kept as away, then rejoins at its index and is heard
/// again.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_that_drops_out_comes_back_to_its_place() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = Peer::join(&ticket, "bo").await;
    let bi = b.me();
    b.intent(info());
    a.subscribe(vec![key(bi, 1)]);
    wait_state(&a, |s| s.is_published(key(bi, 1))).await;
    hears(&b, &a, SourceId(1)).await;

    let frozen = b.freeze();
    let s = wait_within(&a, FAIL_OVER, |s| s.members[&bi].is_away()).await;
    assert!(
        s.is_published(key(bi, 1)),
        "bo's share stays while it is away"
    );
    frozen.thaw();
    wait_within(&a, FAIL_OVER, |s| !s.members[&bi].is_away()).await;
    assert_eq!(b.me(), bi);
    assert_eq!(b.state().borrow().host, h.me());
    hears(&b, &a, SourceId(1)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_away_during_a_failed_transfer_comes_back_reconnected() {
    let (h, ticket) = host().await;
    let a = Peer::join(&ticket, "ann").await;
    let deaf = RawGuest::join(&ticket, "deaf").await;
    let (hi, ai) = (h.me(), a.me());
    wait_state(&a, |s| s.members.len() == 3).await;
    let frozen = a.freeze();
    wait_within(&h, FAIL_OVER, |s| {
        s.members.get(&ai).is_some_and(|m| m.is_away())
    })
    .await;
    assert!(
        h.transfer(deaf.me).await.is_err(),
        "deaf never reads the state"
    );
    frozen.thaw();
    let seen = events_until(&a, LONG, |e| {
        matches!(e, RoomEvent::Reconnected | RoomEvent::HostChanged { .. })
    })
    .await;
    let s = a.state().borrow().clone();
    assert_eq!(
        (s.host, s.term, a.me()),
        (hi, 2, ai),
        "the host took the room back"
    );
    assert_eq!(
        seen.last(),
        Some(&RoomEvent::Reconnected),
        "ann saw {seen:?}"
    );
    drop(deaf);
}

/// A member dropped after the away grace comes back under a new index when another member took
/// its old one. A share it publishes meanwhile reaches the host through the restated sources, so
/// the publish waits for it under the index the member has then, not the one it had when it asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_share_published_across_a_rejoin_under_a_new_index_is_found_there() {
    let (h, ticket) = host().await;
    let b = Peer::join(&ticket, "bo").await;
    let old = b.me();
    let frozen = b.freeze();
    wait_within(&h, LONG, |s| !s.members.contains_key(&old)).await;
    let c = guest(&ticket, "cy").await;
    assert_eq!(c.me(), old, "cy takes the index bo had");
    // The peer's runtime thread stays up through `_thread`; the session runs on this one.
    let Peer {
        room,
        freeze: _thread,
    } = b;
    let s = Session::start(room, Output::None).await.unwrap();
    let info = SourceInfo {
        label: "tone".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    let publish = s.publish(SourceId(5), info, SourceInput::Tone { hz: 440.0 });
    // Thawed while the publish waits, bo rejoins under a new index and restates the share there.
    let thaw = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        frozen.thaw();
    };
    let (published, ()) = tokio::join!(publish, thaw);
    published.unwrap();
    let new = s.room().me();
    assert_ne!(new, old);
    assert!(h.state().borrow().is_published(key(new, 5)));
}

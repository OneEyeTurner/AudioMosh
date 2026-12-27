//! Peers that try to exhaust the host, block joins, or outstay their removal.
mod common;

use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::{ConnectionError, QuicTransportConfig, presets};
use iroh::{Endpoint, RelayMode};
use mosh_core::ids::{PeerAddr, PeerId, SourceId};
use mosh_core::invite::InviteToken;
use mosh_core::room::{Intent, Reject, RoomState, SourceInfo, SourceKind, join};
use mosh_core::wire::{ALPN, FrameDecoder, GuestMsg, HostMsg, MAX_CONTROL_FRAME, encode_frame};
use mosh_engine::{Room, RoomEvent, RoomTicket};

/// Long enough for a stream or a dial that is allowed to finish on loopback.
const BLOCKED: Duration = Duration::from_millis(300);

fn publish(src: u8) -> Intent {
    Intent::Publish(
        SourceId(src),
        SourceInfo {
            label: "s".into(),
            kind: SourceKind::System,
            remote: Default::default(),
        },
    )
}

fn enqueue(i: usize) -> Intent {
    Intent::Enqueue {
        title: format!("{i:0>100}"),
        duration_ms: None,
    }
}

#[tokio::test]
async fn a_peer_cannot_open_uni_streams_or_a_second_bidi_stream() {
    let (_host, ticket) = host().await;
    let member = RawGuest::join(&ticket, "mallory").await;
    let ep = endpoint().await;
    let stranger = ep.connect(ticket.addr.clone(), ALPN).await.unwrap();
    for conn in [&member.conn, &stranger] {
        let uni = tokio::time::timeout(BLOCKED, conn.open_uni()).await;
        assert!(uni.is_err(), "a uni stream opened");
    }
    let _control = stranger.open_bi().await.unwrap();
    for conn in [&member.conn, &stranger] {
        let bidi = tokio::time::timeout(BLOCKED, conn.open_bi()).await;
        assert!(bidi.is_err(), "a second bidi stream opened");
    }
}

#[tokio::test]
async fn a_stream_nobody_reads_stalls_after_one_control_frame() {
    let (writer, reader) = (endpoint().await, endpoint().await);
    let addr = reader.addr();
    let hold = tokio::spawn(async move {
        let conn = reader
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let _streams = conn.accept_bi().await.unwrap();
        let _keep = (reader, conn);
        std::future::pending::<()>().await
    });
    let conn = writer.connect(addr, ALPN).await.unwrap();
    let (mut send, _recv) = conn.open_bi().await.unwrap();
    let chunk = vec![0u8; 16 * 1024];
    let mut buffered = 0;
    while let Ok(Ok(n)) = tokio::time::timeout(BLOCKED, send.write(&chunk)).await {
        buffered += n;
    }
    hold.abort();
    assert!(buffered > MAX_CONTROL_FRAME + 4, "{buffered} bytes");
    assert!(buffered <= 2 * MAX_CONTROL_FRAME, "{buffered} bytes");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_connections_cannot_lock_out_a_join() {
    let (host, ticket) = host().await;
    let ep = endpoint().await;
    let mut idle = Vec::new();
    for _ in 0..100 {
        if let Ok(conn) = ep.connect(ticket.addr.clone(), ALPN).await {
            idle.push(conn);
        }
    }
    let g = guest(&ticket, "ann").await;
    wait_state(&host, |s| s.members.contains_key(&g.me())).await;
    assert!(idle[0].close_reason().is_some(), "oldest was not evicted");
    let newest = idle.last().unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), newest.closed()).await;
    assert!(
        closed.is_ok(),
        "an idle connection outlived the Hello deadline"
    );
}

#[tokio::test]
async fn removal_closes_a_guest_that_stopped_reading() {
    let (host, ticket) = host().await;
    let mut kicked = RawGuest::join_on(stingy_endpoint(2048).await, &ticket, "mallory").await;
    let mut quitter = RawGuest::join_on(stingy_endpoint(2048).await, &ticket, "trudy").await;
    // Each change sends both a bigger snapshot that they never read, until the writers stall.
    for i in 0..40 {
        host.intent(enqueue(i));
    }
    wait_state(&host, |s| s.queue.len() == 40).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    host.kick(kicked.me).unwrap();
    // A second Hello is a protocol error, which ends the session.
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name: "trudy".into(),
        addr: PeerAddr::default(),
        avatar: mosh_core::avatar::Avatar::default(),
        listen_only: false,
        pass: None,
    };
    quitter.send_msg(&hello).await;
    wait_state(&host, |s| s.members.len() == 1).await;
    for raw in [&mut kicked, &mut quitter] {
        let closed = tokio::time::timeout(Duration::from_secs(3), raw.conn.closed()).await;
        assert!(closed.is_ok(), "a removed guest is still connected");
    }
}

#[tokio::test]
async fn a_refused_join_hears_why() {
    let (host, ticket) = host().await;
    let bad = Room::join(endpoint().await, &ticket, "a\u{202E}b".into()).await;
    let err = bad.err().unwrap();
    assert_eq!(
        err.downcast_ref::<Reject>(),
        Some(&Reject::BadName),
        "{err:#}"
    );

    let taken = Room::join(endpoint().await, &ticket, " HOST ".into()).await;
    let err = taken.err().unwrap();
    assert_eq!(
        err.downcast_ref::<Reject>(),
        Some(&Reject::NameTaken),
        "{err:#}"
    );

    let mut guests = Vec::new();
    for i in 0..15 {
        guests.push(guest(&ticket, &format!("g{i}")).await);
    }
    wait_state(&host, |s| s.members.len() == 16).await;
    let err = Room::join(endpoint().await, &ticket, "late".into())
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.downcast_ref::<Reject>(),
        Some(&Reject::RoomFull),
        "{err:#}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_commands_get_through_a_guest_intent_flood() {
    let (host, ticket) = host().await;
    let mut flooders = Vec::new();
    for name in ["mallory", "trudy", "eve"] {
        flooders.push(RawGuest::join(&ticket, name).await);
    }
    // A full queue makes every change cost the actor more than it costs a reader. Each of the four
    // members may hold a quarter of it.
    for i in 0..50 {
        host.intent(enqueue(i));
        for raw in &mut flooders {
            raw.send_msg(&GuestMsg::Intent(enqueue(i))).await;
        }
    }
    wait_state(&host, |s| s.queue.len() == 200).await;
    let on = encode_frame(&GuestMsg::Intent(publish(1)));
    let off = encode_frame(&GuestMsg::Intent(Intent::Unpublish(SourceId(1))));
    let burst = [on, off].concat().repeat(500);
    let mallory = flooders[0].me;
    let floods: Vec<_> = flooders
        .into_iter()
        .map(|mut raw| {
            let burst = burst.clone();
            tokio::spawn(async move { while raw.try_send(&burst).await {} })
        })
        .collect();
    tokio::time::sleep(BLOCKED).await;

    for src in 0..8 {
        host.intent(publish(src));
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let me = host.me();
    wait_state(&host, |s| (0..8).all(|src| s.is_published(key(me, src)))).await;
    host.kick(mallory).unwrap();
    wait_state(&host, |s| !s.members.contains_key(&mallory)).await;
    floods.iter().for_each(|f| f.abort());
}

fn labeled(label: String) -> Intent {
    let info = SourceInfo {
        label,
        kind: SourceKind::System,
        remote: Default::default(),
    };
    Intent::Publish(SourceId(1), info)
}

/// Every label is new, so each intent the host lets through changes the state once, and nothing
/// else in these tests bumps the epoch meanwhile.
fn frames(tag: &str, ids: std::ops::Range<u64>) -> Vec<u8> {
    ids.flat_map(|i| encode_frame(&GuestMsg::Intent(labeled(format!("{tag}{i}")))))
        .collect()
}

/// Waits until the host has applied or dropped `sent` intents since `epoch`, and returns how many
/// it applied.
async fn handled(host: &Room, epoch: u64, limited_before: u64, sent: u64) -> u64 {
    let counts = || {
        let passed = host.state().borrow().epoch - epoch;
        (passed, host.drops().intents_rate_limited - limited_before)
    };
    tokio::time::timeout(WAIT, async {
        while counts().0 + counts().1 < sent {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the host never handled the flood");
    counts().0
}

/// Each intent the host applies sends a snapshot to every member, so a guest's intents are cut to
/// 20 a second after a burst of 250. The host's own intents are never limited.
#[tokio::test]
async fn a_guests_intent_flood_is_cut_to_its_rate() {
    const FLOOD: u64 = 2000;
    let (host, ticket) = host().await;
    let mut raw = RawGuest::join(&ticket, "mallory").await;
    let epoch = wait_state(&host, |s| s.members.contains_key(&raw.me))
        .await
        .epoch;
    let start = Instant::now();
    // Half at once to spend the burst, then the rest over a second, where only the rate refills.
    assert!(raw.try_send(&frames("g", 0..FLOOD / 2)).await);
    for first in (FLOOD / 2..FLOOD).step_by(50) {
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(raw.try_send(&frames("g", first..first + 50)).await);
    }
    let passed = handled(&host, epoch, 0, FLOOD).await;
    let limited = host.drops().intents_rate_limited;
    let allowed = 250.0 + 20.0 * start.elapsed().as_secs_f64();
    // The bucket refills by the host's clock, so a runner that stalls the host and then applies
    // the flood at once may refill nothing beyond the burst. `Bucket`'s own test covers the rate.
    assert!(
        passed >= 250 && passed as f64 <= allowed.ceil(),
        "passed {passed} of {FLOOD}, allowed {allowed:.0}"
    );

    let before = host.state().borrow().epoch;
    for i in 0..300 {
        host.intent(labeled(format!("h{i}")));
    }
    let me = host.me();
    let st = wait_state(&host, |s| {
        s.members[&me]
            .sources
            .get(&SourceId(1))
            .is_some_and(|i| i.label == "h299")
    })
    .await;
    assert_eq!(
        st.epoch - before,
        300,
        "the host's own intents were limited"
    );
    assert_eq!(host.drops().intents_rate_limited, limited);
}

/// A guest that drained its intent bucket and left must not hand the empty bucket to the next
/// peer that gets its index.
#[tokio::test]
async fn a_new_peer_at_a_freed_index_starts_with_a_full_intent_burst() {
    let (host, ticket) = host().await;
    let mut mallory = RawGuest::join(&ticket, "mallory").await;
    let idx = mallory.me;
    let epoch = wait_state(&host, |s| s.members.contains_key(&idx))
        .await
        .epoch;
    assert!(mallory.try_send(&frames("m", 0..400)).await);
    handled(&host, epoch, 0, 400).await;
    let limited = host.drops().intents_rate_limited;
    assert!(limited > 0, "the flood never reached the limit");
    mallory.send_msg(&GuestMsg::Bye).await;
    wait_state(&host, |s| !s.members.contains_key(&idx)).await;

    let mut ann = RawGuest::join(&ticket, "ann").await;
    assert_eq!(ann.me, idx, "the index is reused");
    let epoch = wait_state(&host, |s| s.members.contains_key(&idx))
        .await
        .epoch;
    assert!(ann.try_send(&frames("a", 0..200)).await);
    assert_eq!(handled(&host, epoch, limited, 200).await, 200);
    assert_eq!(host.drops().intents_rate_limited, limited);
}

#[tokio::test]
async fn leave_ends_a_guest_whose_host_withholds_credit() {
    let fake = stingy_endpoint(256).await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let fake_host = tokio::spawn(async move {
        let conn = fake
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let (mut send, recv) = conn.accept_bi().await.unwrap();
        let mut state = RoomState::default();
        join(
            &mut state,
            PeerId([0; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = PeerId(*conn.remote_id().as_bytes());
        let you = join(&mut state, guest, "ann".into(), PeerAddr::default()).unwrap();
        let welcome = HostMsg::Welcome { you, state };
        send.write_all(&encode_frame(&welcome)).await.unwrap();
        // `recv` is never read again, so the guest's writes stall at the window.
        (fake, conn, send, recv)
    });
    let g = Room::join(endpoint().await, &ticket, "ann".into())
        .await
        .unwrap();
    let (_fake, conn, _send, _recv) = fake_host.await.unwrap();
    for _ in 0..64 {
        g.intent(Intent::Skip(0));
    }
    tokio::time::sleep(BLOCKED).await;

    let started = Instant::now();
    g.leave().await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(3), "leave took {took:?}");
    let closed = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
    assert!(closed.is_ok(), "the guest kept its connection after leave");
}

#[tokio::test]
async fn a_guest_refuses_incoming_connections() {
    let (_host, ticket) = host().await;
    let ep = endpoint().await;
    let addr = ep.addr();
    let _g = Room::join(ep, &ticket, "ann".into()).await.unwrap();
    let dialer = endpoint().await;
    let dial = tokio::time::timeout(Duration::from_secs(2), dialer.connect(addr, ALPN)).await;
    assert!(dial.is_ok_and(|r| r.is_err()), "a dial to a guest hung");
}

/// The host closes a removed guest after a grace period, which can beat `Kicked` on a slow link.
/// The close code still tells the guest it was kicked.
#[tokio::test]
async fn a_close_with_the_kicked_code_reads_as_kicked() {
    assert_eq!(event_after_close(3).await, Some(RoomEvent::Kicked));
}

/// An `Ended` that a slow link holds past the close: the close code still says the room ended,
/// so the app forgets it.
#[tokio::test]
async fn a_close_with_the_room_ended_code_reads_as_ended() {
    assert_eq!(event_after_close(4).await, Some(RoomEvent::Ended));
}

/// The event a guest hears when a host that welcomed it closes with `code` and says nothing.
async fn event_after_close(code: u32) -> Option<RoomEvent> {
    let fake = endpoint().await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let (joined, wait_joined) = tokio::sync::oneshot::channel::<()>();
    let fake_host = tokio::spawn(async move {
        let conn = fake
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let (mut send, recv) = conn.accept_bi().await.unwrap();
        let mut state = RoomState::default();
        join(
            &mut state,
            PeerId([0; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = PeerId(*conn.remote_id().as_bytes());
        let you = join(&mut state, guest, "ann".into(), PeerAddr::default()).unwrap();
        let welcome = HostMsg::Welcome { you, state };
        send.write_all(&encode_frame(&welcome)).await.unwrap();
        wait_joined.await.unwrap();
        conn.close(code.into(), b"closed");
        (fake, conn, send, recv)
    });
    let g = Room::join(endpoint().await, &ticket, "ann".into())
        .await
        .unwrap();
    joined.send(()).unwrap();
    let _held = fake_host.await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), g.next_event())
        .await
        .unwrap()
}

/// A guest that breaks the protocol is not told the room ended, which would make it forget a
/// room it may rejoin, on a fixed build.
#[tokio::test]
async fn a_guest_that_breaks_the_protocol_hears_the_protocol_code() {
    let (host, ticket) = host().await;
    let mut raw = RawGuest::join(&ticket, "trudy").await;
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name: "trudy".into(),
        addr: PeerAddr::default(),
        avatar: mosh_core::avatar::Avatar::default(),
        listen_only: false,
        pass: None,
    };
    raw.send_msg(&hello).await;
    wait_state(&host, |s| s.members.len() == 1).await;
    let closed = tokio::time::timeout(Duration::from_secs(3), raw.conn.closed())
        .await
        .unwrap();
    match closed {
        ConnectionError::ApplicationClosed(c) => assert_eq!(c.error_code, 2u32.into()),
        e => panic!("closed with {e}"),
    }
}

/// A guest that stops reading and keeps sending refused intents fills its 8-slot control queue,
/// so the host cannot queue `Kicked`. The connection must still close with the kick code.
#[tokio::test]
async fn a_kick_keeps_its_close_code_when_the_writer_is_backed_up() {
    let (host, ticket) = host().await;
    let ep = stingy_endpoint(2048).await;
    let conn = ep.connect(ticket.addr.clone(), ALPN).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name: "slow".into(),
        addr: PeerAddr::default(),
        avatar: mosh_core::avatar::Avatar::default(),
        listen_only: false,
        pass: None,
    };
    send.write_all(&encode_frame(&hello)).await.unwrap();
    let mut dec = FrameDecoder::<HostMsg>::new();
    let mut buf = [0u8; 4096];
    let me = loop {
        if let Some(HostMsg::Welcome { you, .. }) = dec.next_msg().unwrap() {
            break you;
        }
        let n = recv.read(&mut buf).await.unwrap().unwrap();
        dec.push(&buf[..n]);
    };
    // Stop reading while the snapshots grow, so the host's writer stalls on the 2 KiB window.
    for i in 0..40 {
        host.intent(enqueue(i));
    }
    wait_state(&host, |s| s.queue.len() == 40).await;
    let refused = encode_frame(&GuestMsg::Intent(Intent::RemoveQueued(9999)));
    for _ in 0..9 {
        send.write_all(&refused).await.unwrap();
    }
    tokio::time::sleep(BLOCKED).await;
    host.kick(me).unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            while let Ok(Some(_)) = dec.next_msg() {}
            match recv.read(&mut buf).await {
                Ok(Some(n)) => dec.push(&buf[..n]),
                _ => break,
            }
        }
        conn.closed().await
    })
    .await
    .expect("the kicked guest was never closed");
    let code = match closed {
        ConnectionError::ApplicationClosed(c) => c.error_code,
        other => panic!("closed by {other:?}"),
    };
    assert_eq!(code, 3u32.into(), "close code");
}

/// A peer that grants a huge receive window and then stops acknowledging must not make an
/// endpoint queue more than its send window.
#[tokio::test]
async fn a_silent_peer_cannot_make_a_writer_queue_more_than_the_send_window() {
    let (addr_tx, addr_rx) = std::sync::mpsc::channel();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let silent = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let generous = QuicTransportConfig::builder()
                .stream_receive_window((16u32 << 20).into())
                .receive_window((16u32 << 20).into())
                .build();
            let ep = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
                .unwrap()
                .transport_config(generous)
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
                .unwrap();
            addr_tx.send(ep.addr()).unwrap();
            let conn = ep.accept().await.unwrap().accept().unwrap().await.unwrap();
            let stream = conn.accept_bi().await.unwrap();
            ready_tx.send(()).unwrap();
            // Block the only runtime thread, so the endpoint reads no packets and sends no ACKs.
            std::thread::sleep(Duration::from_secs(3));
            drop((stream, conn, ep));
        });
    });
    let writer = endpoint().await;
    let conn = writer.connect(addr_rx.recv().unwrap(), ALPN).await.unwrap();
    let (mut send, _recv) = conn.open_bi().await.unwrap();
    send.write_all(b"x").await.unwrap();
    ready_rx.await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let chunk = vec![0u8; 16 * 1024];
    let mut queued = 0;
    while let Ok(Ok(n)) = tokio::time::timeout(BLOCKED, send.write(&chunk)).await {
        queued += n;
        if queued > 4 << 20 {
            break;
        }
    }
    assert!(
        queued <= 2 * MAX_CONTROL_FRAME + 64 * 1024,
        "queued {} KiB toward a silent peer",
        queued / 1024
    );
    conn.close(0u32.into(), b"");
    silent.join().unwrap();
}

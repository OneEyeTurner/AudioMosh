//! How far each share has played, on real loopback endpoints: aged by the host to the moment it
//! sends, never sent to or by a peer on `audiomosh/20`, and refused from one as a protocol error.

mod common;

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use common::*;
use iroh::endpoint::{ConnectionError, presets};
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::ids::{SourceId, StreamKey};
use mosh_core::invite::InvitePolicy;
use mosh_core::playing::Playing;
use mosh_core::progress::Progress;
use mosh_core::room::{Intent, SourceInfo, SourceKind};
use mosh_core::wire::{ALPN_20, ALPN_21, GuestMsg, HostMsg};
use mosh_engine::{Progresses, Room, RoomTicket};

/// A change waits at most 2 s, plus a host tick and the loopback.
const LANDS: Duration = Duration::from_secs(4);

fn p(at_ms: u32) -> Progress {
    Progress {
        at_ms,
        length_ms: 200_000,
        paused: false,
    }
}

fn song(title: &str) -> Playing {
    Playing {
        title: title.into(),
        artist: String::new(),
        art: None,
        paused: false,
    }
}

async fn wait_progress(room: &Room, mut pred: impl FnMut(&Progresses) -> bool) -> Progresses {
    let mut rx = room.progress();
    tokio::time::timeout(LANDS, rx.wait_for(|s| pred(s)))
        .await
        .expect("never showed")
        .unwrap()
        .clone()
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

/// Everything `raw` reads until it hears nothing for half a second.
async fn drain(raw: &mut RawGuest) -> Vec<HostMsg> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), raw.next_msg()).await
    {
        read.push(msg);
    }
    read
}

/// A loopback endpoint that accepts only `audiomosh/20`, as AudioMosh 0.4.0 binds.
async fn old_endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(SecretKey::generate())
        .alpns(vec![ALPN_20.to_vec()])
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_0_4_0_guest_reads_everything_but_progress_and_stays() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let k = key(a.me(), 1);
    a.set_playing(SourceId(1), Some(song("One"))).unwrap();
    a.set_progress(SourceId(1), Some(p(10_000))).unwrap();
    let set = Instant::now();
    wait_progress(&host, |m| m.contains_key(&k)).await;
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_20).await;
    assert_eq!(old.conn.alpn(), ALPN_20);
    assert!(old.state.is_published(k));
    // A guest on this build, in the same room, gets the progress aged to when it was sent.
    let b = guest(&ticket, "bo").await;
    let got = wait_progress(&b, |m| m.contains_key(&k)).await[&k];
    let now = 10_000 + set.elapsed().as_millis() as u32;
    assert!(got.now().at_ms.abs_diff(now) < 500, "{got:?} vs {now}");
    // A seek after both joined reaches bo, never the old guest.
    a.set_progress(SourceId(1), Some(p(150_000))).unwrap();
    wait_progress(&b, |m| m[&k].progress.at_ms >= 150_000).await;
    let read = drain(&mut old).await;
    assert!(
        read.iter()
            .any(|m| matches!(m, HostMsg::Playing(s, Some(p)) if *s == k && p.title == "One")),
        "{read:?}"
    );
    assert!(
        read.iter()
            .any(|m| matches!(m, HostMsg::State(s) if s.members.contains_key(&b.me()))),
        "{read:?}"
    );
    assert!(
        !read.iter().any(|m| matches!(m, HostMsg::Progress(..))),
        "{read:?}"
    );
    assert!(old.conn.close_reason().is_none());
    assert!(!host.state().borrow().members[&old.me].is_away());
}

#[tokio::test]
async fn a_21_guest_reads_progress_and_stays() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let k = key(a.me(), 1);
    a.set_playing(SourceId(1), Some(song("One"))).unwrap();
    a.set_progress(SourceId(1), Some(p(10_000))).unwrap();
    wait_progress(&host, |m| m.contains_key(&k)).await;
    let mut dev = RawGuest::join_speaking(&ticket, "dev", ALPN_21).await;
    assert_eq!(dev.conn.alpn(), ALPN_21);
    a.set_progress(SourceId(1), Some(p(150_000))).unwrap();
    let read = drain(&mut dev).await;
    let at = |m: &HostMsg| match m {
        HostMsg::Progress(s, Some(p)) if *s == k => Some(p.at_ms),
        _ => None,
    };
    let seen: Vec<u32> = read.iter().filter_map(at).collect();
    assert!(seen.first().is_some_and(|ms| *ms >= 10_000), "{read:?}");
    assert!(seen.last().is_some_and(|ms| *ms >= 150_000), "{read:?}");
    assert!(dev.conn.close_reason().is_none());
    assert!(!host.state().borrow().members[&dev.me].is_away());
}

#[tokio::test]
async fn a_guest_of_a_0_4_0_host_sends_no_progress_and_stays() {
    let host = Room::host(old_endpoint().await, "host".into())
        .await
        .unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let g = sharer(&host, &ticket, "ann").await;
    let k = key(g.me(), 1);
    // The host reads at `audiomosh/20`: a progress frame would end the guest's session.
    assert_eq!(g.set_progress(SourceId(1), Some(p(10_000))), Ok(()));
    g.set_playing(SourceId(1), Some(song("After"))).unwrap();
    tokio::time::timeout(LANDS, host.playing().wait_for(|s| s.contains_key(&k)))
        .await
        .expect("the song after the progress never landed")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(host.progress().borrow().is_empty());
    assert!(g.progress().borrow().is_empty());
    let state = host.state().borrow().clone();
    assert!(state.members.get(&g.me()).is_some_and(|m| !m.is_away()));
    assert!(g.state().borrow().members.contains_key(&host.me()));
}

#[tokio::test]
async fn a_progress_on_a_20_connection_ends_the_senders_session() {
    let (host, ticket) = host().await;
    let mut old = RawGuest::join_speaking(&ticket, "mallory", ALPN_20).await;
    old.send_msg(&GuestMsg::Intent(info())).await;
    let me = old.me;
    wait_state(&host, |s| s.is_published(key(me, 1))).await;
    old.send_msg(&GuestMsg::Progress(SourceId(1), Some(p(0))))
        .await;
    wait_state(&host, |s| !s.members.contains_key(&me)).await;
    tokio::time::timeout(WAIT, old.conn.closed()).await.unwrap();
    assert!(matches!(
        old.conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == 2u32.into()
    ));
    assert!(host.progress().borrow().is_empty());
}

#[tokio::test]
async fn a_late_joiner_gets_progress_advanced_to_now() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let k = key(a.me(), 1);
    a.set_progress(SourceId(1), Some(p(10_000))).unwrap();
    let set = Instant::now();
    wait_progress(&host, |m| m.contains_key(&k)).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let late = guest(&ticket, "late").await;
    let got = wait_progress(&late, |m| m.contains_key(&k)).await[&k];
    // As sent: 1.5 s on from where it was set, and no further than the moment it arrived.
    let by_arrival = 10_000 + got.at.duration_since(set).as_millis() as u32;
    assert!(got.progress.at_ms >= 11_400, "{got:?}");
    assert!(got.progress.at_ms <= by_arrival, "{got:?} vs {by_arrival}");
    // A paused play holds where it stands.
    a.set_progress(
        SourceId(1),
        Some(Progress {
            paused: true,
            ..p(40_000)
        }),
    )
    .unwrap();
    let got = wait_progress(&late, |m| m[&k].progress.paused).await[&k];
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(got.now().at_ms, 40_000);
}

#[tokio::test]
async fn the_hosts_own_queue_progress_reaches_its_guests() {
    let (host, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    let queue = Intent::Publish(
        SourceId::QUEUE,
        SourceInfo {
            label: "Queue".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        },
    );
    host.intent(queue);
    let k = key(host.me(), SourceId::QUEUE.0);
    wait_state(&g, |s| s.is_published(k)).await;
    host.set_progress(SourceId::QUEUE, Some(p(5_000))).unwrap();
    for room in [&host, &g] {
        let got = wait_progress(room, |m| m.contains_key(&k)).await[&k];
        assert!(got.progress.at_ms >= 5_000);
    }
    host.set_progress(SourceId::QUEUE, None).unwrap();
    wait_progress(&g, |m| m.is_empty()).await;
}

#[tokio::test]
async fn set_progress_refuses_what_the_host_would_refuse() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    assert!(
        a.set_progress(SourceId(2), Some(p(0))).is_err(),
        "not shared"
    );
    for bad in [
        Progress {
            at_ms: 0,
            length_ms: 0,
            paused: false,
        },
        Progress {
            at_ms: 201,
            length_ms: 200,
            paused: false,
        },
    ] {
        assert!(a.set_progress(SourceId(1), Some(bad)).is_err(), "{bad:?}");
    }
    a.intent(Intent::Unpublish(SourceId(1)));
    let k = key(a.me(), 1);
    wait_state(&a, |s| !s.is_published(k)).await;
    assert!(a.set_progress(SourceId(1), Some(p(0))).is_err(), "stopped");
}

#[tokio::test]
async fn unpublishing_a_share_clears_its_progress_everywhere() {
    let (host, ticket) = host().await;
    let a = sharer(&host, &ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let k = key(a.me(), 1);
    a.set_progress(SourceId(1), Some(p(0))).unwrap();
    wait_progress(&b, |m| m.contains_key(&k)).await;
    a.intent(Intent::Unpublish(SourceId(1)));
    for room in [&host, &a, &b] {
        wait_progress(room, |m| m.is_empty()).await;
    }
}

#[tokio::test]
async fn a_new_host_hears_every_members_progress_again_aged() {
    let (host, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = sharer(&host, &ticket, "bo").await;
    let k: StreamKey = key(b.me(), 1);
    b.set_progress(SourceId(1), Some(p(10_000))).unwrap();
    let set = Instant::now();
    let before = wait_progress(&a, |m| m.contains_key(&k)).await[&k].at;
    let old = host.me();
    host.leave().await;
    // ann joined first, so she takes over, and bo restates his progress, aged.
    wait_state(&a, |s| s.host == a.me() && !s.members.contains_key(&old)).await;
    let got = tokio::time::timeout(Duration::from_secs(8), async {
        let mut rx = a.progress();
        let again = |m: &Progresses| m.get(&k).is_some_and(|t| t.at > before);
        rx.wait_for(again).await.unwrap()[&k]
    })
    .await
    .expect("the progress did not come back after the host change");
    let now = 10_000 + set.elapsed().as_millis() as u32;
    assert!(got.now().at_ms.abs_diff(now) < 500, "{got:?} vs {now}");
}

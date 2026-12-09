//! Latency to the host on real loopback endpoints: the host reads each guest's round trip, each
//! guest says its own buffer and output delay, and every member ends up with the table. A guest
//! that holds its packets reports a larger own delay, and a guest on `audiomosh/28` is listed
//! with a round trip only and is sent no table.

mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::MemberIdx;
use mosh_core::latency::{self, Delay};
use mosh_core::wire::{ALPN_28, HostMsg};
use mosh_engine::{Delays, Output, Room, Session};

/// Two reports at 2 s, a round trip read, and the loopback.
const LONG: Duration = Duration::from_secs(12);

async fn wait_delays(room: &Room, mut pred: impl FnMut(&Delays) -> bool) -> Delays {
    let mut rx = room.delays();
    tokio::time::timeout(LONG, rx.wait_for(|d| pred(d)))
        .await
        .expect("the table never matched")
        .unwrap()
        .clone()
}

fn row(table: &Delays, who: MemberIdx) -> Option<Delay> {
    table.iter().find(|(m, _)| *m == who).map(|(_, d)| *d)
}

fn wav(name: &str) -> Output {
    Output::Wav(
        std::env::temp_dir().join(format!("mosh-latency-{}-{name}.wav", std::process::id())),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_member_sees_each_guests_delay_and_a_held_guest_is_later() {
    let (h, ticket) = host().await;
    let quick = Session::start(guest(&ticket, "quick").await, wav("quick"))
        .await
        .unwrap();
    let held = Session::start(guest(&ticket, "held").await, wav("held"))
        .await
        .unwrap();
    held.set_hold(Duration::from_millis(600));
    let (q, s) = (quick.room().me(), held.room().me());

    let ready = |d: &Delays| {
        [q, s]
            .iter()
            .all(|m| row(d, *m).is_some_and(|d| d.own_ms.is_some()))
            && row(d, s).and_then(|d| d.own_ms) >= Some(700)
    };
    let table = wait_delays(&h, ready).await;
    assert_eq!(
        table.len(),
        2,
        "the host is not in its own table: {table:?}"
    );
    assert!(table.windows(2).all(|w| w[0].0 < w[1].0), "{table:?}");
    let (quick_own, held_own) = (
        row(&table, q).unwrap().own_ms.unwrap(),
        row(&table, s).unwrap().own_ms.unwrap(),
    );
    // The 200 ms target and nothing else for a WAV, and the hold on top.
    assert!(quick_own >= 150 && quick_own < 400, "{quick_own}");
    assert!(
        held_own >= quick_own + 500,
        "{held_own} against {quick_own}"
    );
    for (_, d) in &table {
        assert!(d.rtt_ms < 500, "loopback: {d:?}");
    }
    // The same table reaches both guests.
    for g in [&quick, &held] {
        let seen = wait_delays(g.room(), |d| *d == table).await;
        assert_eq!(seen, table);
    }
    assert!(latency::check(&table).is_ok());

    // The lever ends: the held guest falls back to the room's own delay.
    held.set_hold(Duration::ZERO);
    let table = wait_delays(&h, |d| {
        row(d, s).and_then(|d| d.own_ms).is_some_and(|o| o < 400)
    })
    .await;
    assert_eq!(table.len(), 2);

    quick.close().await;
    held.close().await;
    wait_delays(&h, |d| d.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_on_28_is_listed_without_its_own_delay_and_sent_no_table() {
    let (h, ticket) = host().await;
    let new = Session::start(guest(&ticket, "new").await, wav("new"))
        .await
        .unwrap();
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_28).await;
    assert_eq!(old.conn.alpn(), ALPN_28);
    let (n, o) = (new.room().me(), old.me);

    let table = wait_delays(&h, |d| {
        row(d, n).is_some_and(|d| d.own_ms.is_some()) && row(d, o).is_some()
    })
    .await;
    assert_eq!(row(&table, o).unwrap().own_ms, None, "{table:?}");
    // The guest on this build sees it too, and the host reads the old guest's network half.
    let seen = wait_delays(new.room(), |d| row(d, o).is_some() && row(d, n).is_some()).await;
    assert_eq!(row(&seen, o).unwrap().own_ms, None);
    assert!(row(&seen, o).unwrap().heard().ms() < 250);

    // Another guest joins and the table changes: a guest on this build is sent both, the `/28`
    // guest the new state and no table.
    let extra = guest(&ticket, "extra").await;
    let e = extra.me();
    wait_delays(&h, |d| row(d, e).is_some()).await;
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(700), old.next_msg()).await
    {
        read.push(msg);
    }
    assert!(
        read.iter()
            .any(|m| matches!(m, HostMsg::State(s) if s.members.len() == 4)),
        "{read:?}"
    );
    assert!(
        !read.iter().any(|m| matches!(m, HostMsg::Delays(_))),
        "{read:?}"
    );
    assert!(old.conn.close_reason().is_none());
    new.close().await;
    extra.leave().await;
    h.leave().await;
}

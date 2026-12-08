//! Forwarding latency on loopback. Run with
//! `cargo test -p mosh-engine --release --test perf -- --ignored --nocapture`.
mod common;

use std::time::{Duration, Instant};

use bytes::Bytes;
use common::*;
use iroh::endpoint::Connection;
use mosh_core::ids::SourceId;
use mosh_core::wire::ALPN;

const PACKETS: usize = 10_000;
const SOURCES: u8 = 8;
// 8 sources at 83 packets per second each stay under the 100 per second cap.
const GAP: Duration = Duration::from_micros(1500);

fn stamp(base: Instant) -> [u8; 8] {
    (base.elapsed().as_nanos() as u64).to_le_bytes()
}

fn since(base: Instant, payload: &[u8]) -> Duration {
    let sent = u64::from_le_bytes(payload[..8].try_into().unwrap());
    base.elapsed() - Duration::from_nanos(sent)
}

fn report(name: &str, mut v: Vec<Duration>) -> (Duration, Duration) {
    v.sort();
    let p = |q: f64| v[((v.len() as f64 * q) as usize).min(v.len() - 1)];
    println!(
        "{name}: n={} p50={:?} p99={:?} max={:?}",
        v.len(),
        p(0.5),
        p(0.99),
        v[v.len() - 1]
    );
    (p(0.5), p(0.99))
}

#[tokio::test]
#[ignore = "10,000 paced packets, about 15 seconds"]
async fn host_forwarding_latency() {
    let base = Instant::now();

    // Baseline: guest A to guest B over one direct connection, no host in between.
    let (ea, eb) = (endpoint().await, endpoint().await);
    let addr = eb.addr();
    let accept = tokio::spawn(async move {
        let conn: Connection = eb.accept().await.unwrap().accept().unwrap().await.unwrap();
        let mut lat = Vec::with_capacity(PACKETS);
        while lat.len() < PACKETS * 99 / 100 {
            let Ok(dg) = tokio::time::timeout(Duration::from_secs(2), conn.read_datagram()).await
            else {
                break;
            };
            lat.push(since(base, &dg.unwrap()));
        }
        lat
    });
    let conn = ea.connect(addr, ALPN).await.unwrap();
    let mut tick = tokio::time::interval(GAP);
    for _ in 0..PACKETS {
        tick.tick().await;
        conn.send_datagram(Bytes::copy_from_slice(&stamp(base)))
            .unwrap();
    }
    let direct = report("direct  A->B", accept.await.unwrap());

    // Through the host router.
    let (host, ticket) = host().await;
    let a = guest(&ticket, "a").await;
    let b = guest(&ticket, "b").await;
    let keys: Vec<_> = (0..SOURCES).map(|s| key(a.me(), s)).collect();
    for s in 0..SOURCES {
        a.intent(mosh_core::room::Intent::Publish(
            SourceId(s),
            mosh_core::room::SourceInfo {
                label: "t".into(),
                kind: mosh_core::room::SourceKind::System,
                remote: Default::default(),
            },
        ));
    }
    b.subscribe(keys.clone());
    wait_state(&host, |s| keys.iter().all(|k| s.is_published(*k))).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let recv = tokio::spawn(async move {
        let mut lat = Vec::with_capacity(PACKETS);
        while lat.len() < PACKETS * 99 / 100 {
            let Ok(Some(p)) = tokio::time::timeout(Duration::from_secs(2), b.recv_audio()).await
            else {
                break;
            };
            lat.push(since(base, &p.payload));
        }
        lat
    });
    let mut tick = tokio::time::interval(GAP);
    for i in 0..PACKETS {
        tick.tick().await;
        a.send_audio(
            SourceId((i % SOURCES as usize) as u8),
            i as u32,
            &stamp(base),
        );
    }
    let via = report("via host A->B", recv.await.unwrap());
    println!(
        "host adds: p50={:?} p99={:?}; router drops {:?}",
        via.0.saturating_sub(direct.0),
        via.1.saturating_sub(direct.1),
        host.drops()
    );
}

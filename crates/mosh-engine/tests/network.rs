//! The figures Settings shows under Network, Right now, read from a real loopback room. Run with
//! `cargo test -p mosh-engine --test network -- --nocapture` for the numbers.
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use common::wavcheck::TempWav;
use common::*;
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::send::Sender;
use mosh_core::ids::SourceId;
use mosh_engine::{HostLink, HostPath, NetworkNow, Output, Session};

/// The window is 10 s and the figures come once a second, so each wait has many times what it needs.
const LONG: Duration = Duration::from_secs(60);

const EVERY_PACKET: u8 = 0;
/// One packet in five never leaves the host.
const FOUR_OF_FIVE: u8 = 1;
const NO_PACKET: u8 = 2;
const DONE: u8 = 3;

async fn wait_now(s: &Session, what: &str, pred: impl Fn(&NetworkNow) -> bool) -> NetworkNow {
    let mut now = s.network_now();
    let seen = tokio::time::timeout(LONG, now.wait_for(|n| pred(n))).await;
    let seen = seen.map(|n| n.unwrap().clone());
    seen.unwrap_or_else(|_| panic!("{what}: never, last {:?}", s.network_now().borrow()))
}

fn lost(n: &NetworkNow) -> Option<f64> {
    Some(n.heard?.loss?.lost_pct)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_reads_its_way_its_buffer_and_a_loss_that_passes() {
    let (host_room, ticket) = host().await;
    let host = Arc::new(Session::start(host_room, Output::None).await.unwrap());
    let path = TempWav::new("network");
    let guest = Session::start(guest(&ticket, "g").await, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();

    // The trip is read once a second, and the first reading can be the handshake's own, taken
    // while a runner stalled. So wait for a loopback figure, not for the first figure.
    let near = |n: &NetworkNow| matches!(&n.link, HostLink::Guest { rtt_ms, .. } if *rtt_ms < 500);
    let quiet = wait_now(&guest, "a short way to the host", near).await;
    assert_eq!(quiet.heard, None, "nothing is on stage");
    assert_eq!(
        (quiet.output_ms, quiet.wireless),
        (None, None),
        "a WAV is no device"
    );
    let HostLink::Guest { rtt_ms, path } = quiet.link else {
        panic!("{quiet:?}");
    };
    assert_eq!(path, HostPath::Direct);

    host.room().intent(info());
    let key = key(host.room().me(), 1);
    wait_state(host.room(), |s| s.first_seat() == Some(key)).await;
    let send = Arc::new(AtomicU8::new(EVERY_PACKET));
    let sender = std::thread::spawn({
        let (host, send) = (host.clone(), send.clone());
        move || {
            let mut sender = Sender::new(0);
            let (start, frame) = (Instant::now(), vec![0.1; FRAME_LEN]);
            for n in 1.. {
                let mode = send.load(Ordering::Relaxed);
                if mode == DONE {
                    return;
                }
                if mode != NO_PACKET {
                    sender.push(&frame, |seq, p| {
                        if mode == EVERY_PACKET || seq % 5 != 0 {
                            host.room().send_audio(SourceId(1), seq, p);
                        }
                    });
                }
                let due = start + Duration::from_millis(20) * n;
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
        }
    });

    let steady = wait_now(&guest, "a full buffer and no loss", |n| {
        lost(n) == Some(0.0)
            && n.heard
                .is_some_and(|h| h.buffer_ms.abs_diff(h.target_ms) <= 60)
    })
    .await;
    assert_eq!(steady.heard.unwrap().target_ms, 200);

    send.store(FOUR_OF_FIVE, Ordering::Relaxed);
    let lossy = wait_now(&guest, "a loss", |n| lost(n) >= Some(5.0)).await;
    assert!(lost(&lossy) <= Some(40.0), "{lossy:?}");
    send.store(EVERY_PACKET, Ordering::Relaxed);
    let mended = Instant::now();
    wait_now(&guest, "the loss passes", |n| lost(n) == Some(0.0)).await;
    let passed = mended.elapsed();

    send.store(NO_PACKET, Ordering::Relaxed);
    wait_now(&guest, "nothing plays", |n| n.heard.is_none()).await;
    let hosts = wait_now(&host, "the host's figures", |n| n.link != HostLink::Down).await;
    assert_eq!(hosts.link, HostLink::Hosting);
    println!(
        "round trip {rtt_ms} ms, {:?}, then {:?}, and none {passed:.1?} after the last drop",
        steady.heard, lossy.heard
    );

    send.store(DONE, Ordering::Relaxed);
    sender.join().unwrap();
    guest.close().await;
    Session::close_shared(host).await;
}

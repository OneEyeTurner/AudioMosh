//! End-to-end delay: timed tone bursts from a host session to a guest session's WAV, both in
//! this process on one clock. Run with `cargo test -p mosh-engine --test delay -- --nocapture`.
mod common;

use std::time::{Duration, Instant};

use common::wavcheck;
use common::*;
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::send::Sender;
use mosh_core::ids::SourceId;
use mosh_core::wire::SAMPLE_RATE;
use mosh_engine::{Output, Session};

const BURSTS: u64 = 8;
const BURST_SAMPLES: u64 = 2_400; // 50 ms
const FRAME: u64 = 960;
const HZ: f64 = 440.0;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn burst_delay_is_inside_the_playout_target() {
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let guest_room = guest(&ticket, "g").await;
    let path = std::env::temp_dir().join(format!("mosh-delay-{}.wav", std::process::id()));
    // The WAV thread starts a few hundred microseconds after this instant.
    let t0 = Instant::now();
    let guest = Session::start(guest_room, Output::Wav(path.clone()))
        .await
        .unwrap();

    host.room().intent(info());
    let key = key(host.room().me(), 1);
    wait_state(host.room(), |s| s.stage == Some(key)).await;
    // Wait for the guest to subscribe to the stage before the first sound.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let (sends, start, log) = tokio::task::block_in_place(|| {
        let room = host.room();
        let mut sender = Sender::new(rand::random());
        let mut onsets = Vec::new();
        let mut log: Vec<(u64, u32, Instant, Instant, Instant, Instant)> = Vec::new();
        let start = Instant::now();
        let mut frame = vec![0.0; FRAME_LEN];
        for n in 0..(BURSTS + 1) * SAMPLE_RATE as u64 / FRAME {
            let due = start + Duration::from_millis(20) * n as u32;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let woke = Instant::now();
            let first = n * FRAME;
            for (i, pair) in frame.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let s = first + i as u64;
                let on = s >= SAMPLE_RATE as u64 && s % SAMPLE_RATE as u64 / BURST_SAMPLES == 0;
                let v = if on {
                    (s as f64 * HZ / f64::from(SAMPLE_RATE) * std::f64::consts::TAU).sin() as f32
                        * 0.5
                } else {
                    0.0
                };
                pair.fill(v);
            }
            if first >= SAMPLE_RATE as u64 && first.is_multiple_of(SAMPLE_RATE as u64) {
                // Audio is as old as its frame, as a capture device records it. A sender that
                // wakes late sends it late, and the receiver's buffer absorbs the wait.
                onsets.push(due);
            }
            sender.push(&frame, |seq, p| {
                let emit = Instant::now();
                room.send_audio(SourceId(1), seq, p);
                log.push((n, seq, due, woke, emit, Instant::now()));
            });
        }
        (onsets, start, log)
    });
    tokio::time::sleep(Duration::from_millis(600)).await;
    let streams = guest.stats().streams;
    let underruns: u64 = streams.iter().map(|s| s.1.underruns).sum();
    let late: u64 = streams.iter().map(|s| s.1.jitter.late).sum();
    guest.close().await;
    host.close().await;

    let wav = wavcheck::read(&path);
    let left = wav.left();
    let mut delays = Vec::new();
    for sent in sends {
        let from = ((sent - t0).as_secs_f64() * wavcheck::RATE) as usize;
        let at = left[from..]
            .iter()
            .position(|s| s.abs() > 0.15)
            .expect("burst missing from the WAV");
        delays.push(((from + at) as f64 / wavcheck::RATE - (sent - t0).as_secs_f64()) * 1000.0);
    }
    println!(
        "delay per burst (ms): {delays:.1?}, underruns {underruns} (1 is the stream's end), late {late} (backlog skips on loopback)"
    );
    {
        let ms = |a: Instant, b: Instant| {
            if a >= b {
                (a - b).as_secs_f64() * 1000.0
            } else {
                -((b - a).as_secs_f64() * 1000.0)
            }
        };
        let wav_start = mosh_engine::diag::WAV_START.lock().unwrap().unwrap();
        println!(
            "DIAG wav_start-t0 {:.2} ms, sender start-wav_start {:.2} ms",
            ms(wav_start, t0),
            ms(start, wav_start)
        );
        for l in mosh_audio::receive::diag::LOG.lock().unwrap().iter() {
            println!("DIAG {l}");
        }
        let at: std::collections::HashMap<u32, Instant> = mosh_engine::diag::AT
            .lock()
            .unwrap()
            .iter()
            .copied()
            .collect();
        let (mut wake, mut send, mut pipe, mut arrive) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut rows = Vec::new();
        for &(n, seq, due, woke, emit, sent) in &log {
            wake.push(ms(woke, due));
            send.push(ms(sent, emit));
            if let Some(&a) = at.get(&seq) {
                pipe.push(ms(a, sent));
                arrive.push(ms(a, due));
            }
            if n < 16 {
                rows.push(format!("{n}:{:.1}/{:.1}", ms(woke, due), ms(sent, emit)));
            }
        }
        let summary = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            format!(
                "mean {mean:.1} p50 {:.1} p90 {:.1} max {:.1}",
                v[v.len() / 2],
                v[v.len() * 9 / 10],
                v[v.len() - 1]
            )
        };
        println!("DIAG frame:wake_late/send_call ms {}", rows.join(" "));
        println!("DIAG wake_late {}", summary(&mut wake));
        println!("DIAG send_call {}", summary(&mut send));
        println!("DIAG pipeline {}", summary(&mut pipe));
        println!("DIAG arrive_late {}", summary(&mut arrive));
    }
    std::fs::remove_file(path).unwrap();
    assert_eq!(delays.len() as u64, BURSTS);
    for d in &delays {
        assert!((150.0..=250.0).contains(d), "{d} ms");
    }
}

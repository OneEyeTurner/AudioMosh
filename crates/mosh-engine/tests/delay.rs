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

/// The least delay the playout target allows, and the most when every packet left on time.
const ON_TIME_MS: std::ops::RangeInclusive<f64> = 150.0..=250.0;
/// The least lateness that can lift a delay past the on-time bound. Playback starts with the
/// 200 ms target queued behind the newest packet, so that packet's lateness adds to the delay:
/// 250 ms less the 200 ms target.
const LATE_MS: f64 = 50.0;
/// The stall rules trim a delay of 260 ms or more and leave less to drift correction
/// (`ARCHITECTURE.md`, Stalls).
const UNTRIMMED_MS: f64 = 260.0;
/// How long a late packet can hold the delay up: the trim waits for a second of playback, and the
/// 200 ms already queued plays before the cut is heard. A second late packet in that time starts
/// the wait again. The rule allows for one such restart, so it counts the wait twice.
const HEAL_MS: f64 = 2.0 * 1_200.0;
/// The receiver skips audio only after a stall ran its queue dry, or nearly: after a packet this
/// late.
const SKIP_MS: f64 = 150.0;

/// One 20 ms frame, in ms on the WAV's clock. Audio is as old as its frame, as a capture device
/// records it, so `due` is when its first sample was made and `sent` is when it left.
struct Sent {
    due: f64,
    sent: f64,
}

/// How late the latest packet was that left in `during`.
fn worst_late(sends: &[Sent], during: std::ops::RangeInclusive<f64>) -> f64 {
    sends
        .iter()
        .filter(|s| during.contains(&s.sent))
        .map(|s| s.sent - s.due)
        .fold(0.0, f64::max)
}

/// When each burst in `left` starts, in ms: the first loud sample after 50 ms of quiet.
fn onsets(left: &[f32]) -> Vec<f64> {
    let (mut found, mut loud) = (Vec::new(), f64::NEG_INFINITY);
    for (i, s) in left.iter().enumerate() {
        let ms = i as f64 * 1_000.0 / wavcheck::RATE;
        if s.abs() > 0.15 {
            if ms - loud >= 50.0 {
                found.push(ms);
            }
            loud = ms;
        }
    }
    found
}

/// Each burst's delay in ms, `None` for one that was not heard. `dues` are the bursts' own times.
/// A sound that comes once the next burst could be heard belongs to the next burst.
fn delays(dues: &[f64], onsets: &[f64]) -> Vec<Option<f64>> {
    let mut onsets = onsets.iter().peekable();
    dues.iter()
        .enumerate()
        .map(|(i, due)| {
            while onsets.next_if(|at| *at < due).is_some() {}
            let end = dues
                .get(i + 1)
                .map_or(f64::INFINITY, |next| next + ON_TIME_MS.start());
            onsets.next_if(|at| **at < end).map(|at| at - due)
        })
        .collect()
}

/// Checks a burst against what the sender did. The receiver cannot play audio before it comes, so
/// it adds the lateness of a late sender to the delay. An average hides that: one long stall
/// empties the buffer, and the delay then follows the latest packets until the stall rules trim it.
fn check(due: f64, delay: Option<f64>, sends: &[Sent]) -> Result<(), String> {
    let Some(delay) = delay else {
        let late = worst_late(sends, due - HEAL_MS..=due + HEAL_MS);
        return if late >= SKIP_MS {
            Ok(())
        } else {
            Err(format!(
                "not heard, and no packet near it was over {late:.1} ms late"
            ))
        };
    };
    let heard = due + delay;
    let most = if worst_late(sends, f64::NEG_INFINITY..=heard) < LATE_MS {
        *ON_TIME_MS.end()
    } else {
        UNTRIMMED_MS + worst_late(sends, heard - HEAL_MS..=heard)
    };
    if (*ON_TIME_MS.start()..=most).contains(&delay) {
        Ok(())
    } else {
        Err(format!(
            "{delay:.1} ms, and the sender allows {} to {most:.1} ms",
            ON_TIME_MS.start()
        ))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn burst_delay_is_inside_the_playout_target() {
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let guest_room = guest(&ticket, "g").await;
    let path = wavcheck::TempWav::new("delay");
    // The WAV's clock starts when `Session::start` is called, right after this instant, however
    // long the file and its writer thread take to start.
    let t0 = Instant::now();
    let guest = Session::start(guest_room, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();

    host.room().intent(info());
    let key = key(host.room().me(), 1);
    wait_state(host.room(), |s| s.first_seat() == Some(key)).await;
    // Wait for the guest to subscribe to the stage before the first sound.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let frames = (BURSTS + 1) * SAMPLE_RATE as u64 / FRAME;
    let sends = tokio::task::block_in_place(|| {
        let room = host.room();
        let mut sender = Sender::new(rand::random());
        let mut sends = Vec::new();
        let ms = |at: Instant| at.duration_since(t0).as_secs_f64() * 1_000.0;
        let start = Instant::now();
        let mut frame = vec![0.0; FRAME_LEN];
        for n in 0..frames {
            let due = start + Duration::from_millis(20) * n as u32;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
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
            sender.push(&frame, |seq, p| {
                sends.push(Sent {
                    due: ms(due),
                    sent: ms(Instant::now()),
                });
                room.send_audio(SourceId(1), seq, p);
            });
        }
        sends
    });
    tokio::time::sleep(Duration::from_millis(600)).await;
    let streams = guest.stats().streams;
    let underruns: u64 = streams.iter().map(|s| s.1.underruns).sum();
    let late: u64 = streams.iter().map(|s| s.1.jitter.late).sum();
    guest.close().await;
    host.close().await;

    let wav = wavcheck::read(&path);
    assert_eq!(sends.len() as u64, frames);
    let dues: Vec<f64> = (1..=BURSTS as usize)
        .map(|s| sends[s * (SAMPLE_RATE as usize / FRAME as usize)].due)
        .collect();
    let delays = delays(&dues, &onsets(&wav.left()));
    let heard: Vec<f64> = delays.iter().map(|d| d.unwrap_or(f64::NAN)).collect();
    let sender_late: Vec<f64> = dues
        .iter()
        .map(|due| worst_late(&sends, due - 800.0..=due + 200.0))
        .collect();
    println!(
        "delay per burst (ms): {heard:.1?} (NaN was not heard), latest packet from 800 ms before each to 200 ms after (ms): {sender_late:.1?}, underruns {underruns} (1 is the stream's end), late {late} (backlog skips on loopback)"
    );
    for (i, (due, delay)) in dues.iter().zip(&delays).enumerate() {
        if let Err(e) = check(*due, *delay, &sends) {
            panic!("burst {i}: {e}");
        }
    }
}

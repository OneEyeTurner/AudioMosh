//! The mixer builds its four seat analyzers with itself, so following streams from seat to seat
//! and measuring every block allocate nothing. Neither does a stream that skips packets, or one that a
//! listener joins.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::TAU;

use mosh_audio::receive::{Measured, Mixer};
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, MAX_STAGE};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(p, l, size) }
    }
}
#[global_allocator]
static A: Counting = Counting;

fn note() {
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            let _ = ALLOCS.try_with(|n| n.set(n.get() + 1));
        }
    });
}

fn allocs(f: impl FnOnce()) -> usize {
    let before = ALLOCS.with(Cell::get);
    COUNTING.with(|on| on.set(true));
    f();
    COUNTING.with(|on| on.set(false));
    ALLOCS.with(Cell::get) - before
}

fn key(member: u8) -> StreamKey {
    StreamKey {
        member: MemberIdx(member),
        source: SourceId(0),
    }
}

fn packets(hz: f64, count: usize) -> Vec<(u32, Vec<u8>)> {
    let mut sender = Sender::new(0);
    let mut out = Vec::new();
    for k in 0..count {
        let pcm: Vec<f32> = (0..FRAME_SAMPLES)
            .flat_map(|i| {
                let t = (k * FRAME_SAMPLES + i) as f64 / 48_000.0;
                [(0.5 * (TAU * hz * t).sin()) as f32; CHANNELS]
            })
            .collect();
        sender.push(&pcm, |seq, p| out.push((seq, p.to_vec())));
    }
    out
}

/// Each seat's tone and the band of the seven it lights.
const TONES: [(f64, usize); MAX_STAGE] = [(150.0, 1), (440.0, 3), (1_400.0, 4), (3_000.0, 5)];
/// Blocks of 10 ms rendered in all, with a 20 ms packet of each tone every other block.
const BLOCKS: usize = 180;
/// Blocks that fill the jitter buffers and start the players, before any block must not allocate.
const WARMUP_BLOCKS: usize = 40;
/// Blocks between two changes of the seats.
const BLOCKS_PER_ORDER: usize = 10;

#[test]
fn following_streams_from_seat_to_seat_allocates_nothing() {
    let streams: [StreamKey; MAX_STAGE] = std::array::from_fn(|i| key(i as u8 + 1));
    let tones: Vec<_> = streams
        .iter()
        .zip(TONES)
        .map(|(k, (hz, _))| (*k, packets(hz, BLOCKS / 2)))
        .collect();
    let mut mixer = Mixer::new(48_000).unwrap();
    mixer.subscribe(&streams);
    let levels = mixer.levels();
    let mut out = vec![0.0; mixer.block_frames() * CHANNELS];
    let full = [Some(0), Some(1), Some(2), Some(3)];
    let first_left = [Some(1), Some(2), Some(3), None];
    let two_swapped = [Some(2), Some(1), Some(3), Some(0)];
    let empty = [None; MAX_STAGE];
    let turned = [Some(3), Some(0), Some(1), Some(2)];
    let halves_swapped = [Some(2), Some(3), Some(0), Some(1)];
    let orders = [full, first_left, two_swapped, empty, turned, halves_swapped];
    assert_eq!(
        BLOCKS % (BLOCKS_PER_ORDER * orders.len()),
        0,
        "ends on the last order"
    );
    for block in 0..BLOCKS {
        if block % 2 == 0 {
            for (k, p) in &tones {
                let (seq, payload) = p[block / 2].clone();
                mixer.push_packet(*k, seq, payload);
            }
        }
        let order = orders[(block / BLOCKS_PER_ORDER) % orders.len()];
        let measured: Measured = order.map(|i| i.map(|i| streams[i]));
        let n = allocs(|| {
            if block % BLOCKS_PER_ORDER == 0 {
                mixer.analyze(measured);
            }
            mixer.render(&mut out);
        });
        if block >= WARMUP_BLOCKS {
            assert_eq!(n, 0, "block {block} allocated {n} times");
        }
    }
    for (seat, held) in halves_swapped.iter().enumerate() {
        let bands = levels[seat].load().bands;
        let loudest = (0..bands.len()).max_by(|&a, &b| bands[a].total_cmp(&bands[b]));
        assert_eq!(loudest, held.map(|i| TONES[i].1), "seat {seat}: {bands:?}");
    }
}

#[test]
fn a_skip_a_restart_and_a_new_encoder_allocate_nothing() {
    let first = packets(440.0, 120);
    let second = packets(440.0, 40).into_iter();
    let far = second.map(|(seq, p)| (seq + 1_000_000, p));
    // One packet every other block, but 30 come at once at the 40th, which skips 20, the 80th to the
    // 99th never come, and a new encoder takes over after the 119th.
    let first = first.into_iter().enumerate();
    let mut arrivals: Vec<_> = first
        .filter(|(k, _)| !(80..100).contains(k))
        .map(|(k, p)| (2 * if (40..70).contains(&k) { 40 } else { k }, p))
        .chain(far.enumerate().map(|(k, p)| (2 * (120 + k), p)))
        .collect();
    arrivals.sort_by_key(|(block, _)| *block);
    let mut arrivals = arrivals.into_iter().peekable();
    let mut mixer = Mixer::new(48_000).unwrap();
    mixer.subscribe(&[key(1)]);
    let mut out = vec![0.0; mixer.block_frames() * CHANNELS];
    for block in 0..320 {
        while let Some((_, (seq, p))) = arrivals.next_if(|(at, _)| *at <= block) {
            mixer.push_packet(key(1), seq, p);
        }
        let n = allocs(|| mixer.render(&mut out));
        if block >= WARMUP_BLOCKS {
            assert_eq!(n, 0, "block {block} allocated {n} times");
        }
    }
    let stats = mixer.stats()[0].1;
    let what = (stats.jitter.dropped, stats.jitter.lost);
    assert_eq!(what, (20, 20), "packets dropped and lost: {stats:?}");
    assert!(stats.underruns > 0, "the stream never ran dry: {stats:?}");
}

/// A new stream's player is built as its first packet comes, and from there on it needs no more memory: not for the
/// packets it decodes before it sounds, nor to start.
#[test]
fn a_listener_who_joins_a_running_stream_allocates_nothing() {
    const JOINS: usize = 60;
    let (old, new) = (packets(440.0, 80), packets(880.0, 120));
    let mut mixer = Mixer::new(48_000).unwrap();
    mixer.subscribe(&[key(1)]);
    let mut out = vec![0.0; mixer.block_frames() * CHANNELS];
    for block in 0..160 {
        if block == JOINS {
            mixer.subscribe(&[key(2)]);
        }
        if block % 2 == 0 {
            let (to, (seq, p)) = if block < JOINS {
                (key(1), &old[block / 2])
            } else {
                (key(2), &new[40 + (block - JOINS) / 2])
            };
            mixer.push_packet(to, *seq, p.clone());
        }
        let n = allocs(|| mixer.render(&mut out));
        if block >= WARMUP_BLOCKS {
            assert_eq!(n, 0, "block {block} allocated {n} times");
        }
    }
    let (joined, stats) = mixer.stats()[0];
    assert!(joined == key(2) && stats.blocks > 50, "{stats:?}");
}

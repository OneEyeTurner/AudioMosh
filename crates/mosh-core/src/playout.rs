//! Jitter buffer and drift controller for received streams.

/// A newest buffered packet this many sequence numbers ahead makes a missing expected packet `Lost`.
pub const REORDER_WINDOW: u32 = 3;
/// Most packets held at once. A jump further than this resyncs.
pub const CAPACITY: usize = 64;

/// Serial-number distance `a - b`, correct across `u32` wraparound.
fn dist(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// What the receiver should do for the next frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// The encoded payload for the expected sequence.
    Packet(Vec<u8>),
    /// The expected packet is gone. Conceal one frame.
    Lost,
    /// Wait for more datagrams.
    NotYet,
}

/// Counters for stats. `received` counts every `push`, including duplicates and late packets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JitterStats {
    pub received: u64,
    pub duplicates: u64,
    pub late: u64,
    pub lost: u64,
}

/// Reorders one stream's packets by wrapping `seq`.
#[derive(Debug)]
pub struct JitterBuffer {
    // Slot `seq % CAPACITY` holds `seq`. 2^32 is a multiple of CAPACITY, so wraparound keeps slots consistent.
    slots: [Option<Vec<u8>>; CAPACITY],
    started: bool,
    expected: u32,
    newest: u32,
    stats: JitterStats,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl JitterBuffer {
    pub fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            started: false,
            expected: 0,
            newest: 0,
            stats: JitterStats::default(),
        }
    }

    pub fn stats(&self) -> JitterStats {
        self.stats
    }

    fn slot(seq: u32) -> usize {
        seq as usize % CAPACITY
    }

    /// Stores a datagram payload. Duplicates and packets older than the expected sequence are dropped.
    pub fn push(&mut self, seq: u32, payload: Vec<u8>) {
        self.stats.received += 1;
        let mut d = dist(seq, self.expected);
        if !self.started || d.unsigned_abs() as usize > CAPACITY {
            // First packet, or the sender restarted: start over at `seq`.
            self.slots.fill_with(|| None);
            self.started = true;
            self.expected = seq;
            self.newest = seq;
            d = 0;
        } else if d < 0 {
            self.stats.late += 1;
            return;
        } else if d as usize == CAPACITY {
            // Full: give up on the expected packet so the window moves forward.
            self.slots[Self::slot(self.expected)] = None;
            self.expected = self.expected.wrapping_add(1);
            self.stats.lost += 1;
        }
        let slot = &mut self.slots[Self::slot(seq)];
        if slot.is_some() {
            self.stats.duplicates += 1;
            return;
        }
        *slot = Some(payload);
        if d > 0 && dist(seq, self.newest) > 0 {
            self.newest = seq;
        }
    }

    /// Next frame decision. Advances the expected sequence on `Packet` and `Lost`.
    pub fn pop(&mut self) -> Next {
        if !self.started {
            return Next::NotYet;
        }
        if let Some(p) = self.slots[Self::slot(self.expected)].take() {
            self.expected = self.expected.wrapping_add(1);
            return Next::Packet(p);
        }
        if dist(self.newest, self.expected) >= REORDER_WINDOW as i32 {
            self.expected = self.expected.wrapping_add(1);
            self.stats.lost += 1;
            return Next::Lost;
        }
        Next::NotYet
    }

    /// Drops every pending sequence but the newest `keep`, then the gap that leads them, so the next `pop` is a
    /// `Packet`. Counts dropped packets as late and missing ones as lost. Returns false when `keep` or fewer were
    /// pending and nothing changed. A receiver calls it to resume at its target delay after an underrun.
    pub fn catch_up(&mut self, keep: u32) -> bool {
        if !self.started || dist(self.newest, self.expected) < keep as i32 {
            return false;
        }
        let head = self.newest.wrapping_add(1).wrapping_sub(keep);
        while self.expected != self.newest
            && (dist(head, self.expected) > 0 || self.slots[Self::slot(self.expected)].is_none())
        {
            match self.slots[Self::slot(self.expected)].take() {
                Some(_) => self.stats.late += 1,
                None => self.stats.lost += 1,
            }
            self.expected = self.expected.wrapping_add(1);
        }
        true
    }

    /// Payload of the packet that follows the one `pop` last returned, for FEC after a `Lost`.
    pub fn next_payload(&self) -> Option<&[u8]> {
        self.slots[Self::slot(self.expected)].as_deref()
    }
}

/// Steers the resample ratio so the PCM queue fill settles at a target.
///
/// Units: fill and target are samples per channel at `sample_rate`.
/// Cadence: `update` runs once per 10 ms output block (480 samples at 48 kHz); the constants assume it.
#[derive(Debug)]
pub struct DriftController {
    target: f64,
    rate: f64,
    smoothed: f64,
    integral: f64,
    primed: bool,
}

impl DriftController {
    const BLOCK_S: f64 = 0.01;
    /// EMA weight per update, a 0.5 s time constant.
    const ALPHA: f64 = Self::BLOCK_S / 0.5;
    /// Proportional gain, ratio offset per second of fill error.
    const KP: f64 = 0.4;
    /// Integral gain per second of fill error per second. It absorbs the steady clock offset.
    const KI: f64 = 0.04;
    const MAX_DEV: f64 = 0.005;

    pub fn new(target_samples: usize, sample_rate: u32) -> Self {
        Self {
            target: target_samples as f64,
            rate: f64::from(sample_rate),
            smoothed: target_samples as f64,
            integral: 0.0,
            primed: false,
        }
    }

    /// Takes the raw queue fill and returns output samples per input sample for the next block.
    /// Above target the ratio is below 1, so the queue drains faster.
    pub fn update(&mut self, fill_samples: usize) -> f64 {
        let fill = fill_samples as f64;
        if self.primed {
            self.smoothed += Self::ALPHA * (fill - self.smoothed);
        } else {
            self.smoothed = fill;
            self.primed = true;
        }
        let err_s = (self.smoothed - self.target) / self.rate;
        self.integral =
            (self.integral + Self::KI * Self::BLOCK_S * err_s).clamp(-Self::MAX_DEV, Self::MAX_DEV);
        (1.0 - (Self::KP * err_s + self.integral)).clamp(1.0 - Self::MAX_DEV, 1.0 + Self::MAX_DEV)
    }

    /// Smoothed fill minus target, in milliseconds. Positive means too full.
    pub fn error_ms(&self) -> f64 {
        (self.smoothed - self.target) / self.rate * 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(seq: u32) -> Vec<u8> {
        seq.to_le_bytes().to_vec()
    }

    fn pop_all(jb: &mut JitterBuffer) -> Vec<Next> {
        let mut out = Vec::new();
        loop {
            match jb.pop() {
                Next::NotYet => return out,
                n => out.push(n),
            }
        }
    }

    #[test]
    fn in_order() {
        let mut jb = JitterBuffer::new();
        assert_eq!(jb.pop(), Next::NotYet);
        for s in 10..13 {
            jb.push(s, p(s));
        }
        assert_eq!(
            pop_all(&mut jb),
            vec![
                Next::Packet(p(10)),
                Next::Packet(p(11)),
                Next::Packet(p(12))
            ]
        );
    }

    #[test]
    fn reorder_within_window() {
        let mut jb = JitterBuffer::new();
        jb.push(0, p(0));
        jb.push(2, p(2));
        jb.push(3, p(3));
        jb.push(1, p(1));
        let got = pop_all(&mut jb);
        assert_eq!(got.len(), 4);
        assert!(got.iter().all(|n| matches!(n, Next::Packet(_))));
        assert_eq!(got[1], Next::Packet(p(1)));
        assert_eq!(jb.stats().lost, 0);
    }

    #[test]
    fn single_loss_waits_for_window_then_reports_lost() {
        let mut jb = JitterBuffer::new();
        jb.push(0, p(0));
        jb.push(2, p(2));
        jb.push(3, p(3));
        assert_eq!(jb.pop(), Next::Packet(p(0)));
        assert_eq!(jb.pop(), Next::NotYet);
        jb.push(4, p(4));
        assert_eq!(jb.pop(), Next::Lost);
        assert_eq!(jb.next_payload(), Some(&p(2)[..]));
        assert_eq!(jb.pop(), Next::Packet(p(2)));
        assert_eq!(jb.stats().lost, 1);
    }

    #[test]
    fn burst_loss() {
        let mut jb = JitterBuffer::new();
        jb.push(0, p(0));
        for s in 5..8 {
            jb.push(s, p(s));
        }
        assert_eq!(jb.pop(), Next::Packet(p(0)));
        let got = pop_all(&mut jb);
        assert_eq!(got[..4], [Next::Lost, Next::Lost, Next::Lost, Next::Lost]);
        assert_eq!(
            got[4..],
            [Next::Packet(p(5)), Next::Packet(p(6)), Next::Packet(p(7))]
        );
        assert_eq!(jb.stats().lost, 4);
    }

    #[test]
    fn duplicate_is_dropped() {
        let mut jb = JitterBuffer::new();
        jb.push(0, p(0));
        jb.push(0, p(0));
        jb.push(1, p(1));
        jb.push(1, p(1));
        assert_eq!(pop_all(&mut jb).len(), 2);
        assert_eq!(jb.stats().duplicates, 2);
    }

    #[test]
    fn late_packet_is_dropped() {
        let mut jb = JitterBuffer::new();
        for s in [0, 2, 3, 4] {
            jb.push(s, p(s));
        }
        assert_eq!(
            pop_all(&mut jb),
            vec![
                Next::Packet(p(0)),
                Next::Lost,
                Next::Packet(p(2)),
                Next::Packet(p(3)),
                Next::Packet(p(4))
            ]
        );
        jb.push(1, p(1));
        jb.push(4, p(4));
        assert_eq!(jb.pop(), Next::NotYet);
        assert_eq!(jb.stats().late, 2);
    }

    #[test]
    fn wraparound() {
        let mut jb = JitterBuffer::new();
        let start = u32::MAX - 2;
        // Arrive out of order across the wrap, with the packet at u32::MAX missing.
        for s in [start, start.wrapping_add(1), 0, 1, 2, 3] {
            jb.push(s, p(s));
        }
        assert_eq!(
            pop_all(&mut jb),
            vec![
                Next::Packet(p(u32::MAX - 2)),
                Next::Packet(p(u32::MAX - 1)),
                Next::Lost,
                Next::Packet(p(0)),
                Next::Packet(p(1)),
                Next::Packet(p(2)),
                Next::Packet(p(3)),
            ]
        );
    }

    #[test]
    fn overflow_skips_expected_forward() {
        let mut jb = JitterBuffer::new();
        jb.push(0, p(0));
        assert_eq!(jb.pop(), Next::Packet(p(0)));
        // Packet 1 never arrives. The window fills, and the last push forces a skip past 1.
        for s in 2..=(CAPACITY as u32 + 1) {
            jb.push(s, p(s));
        }
        let got = pop_all(&mut jb);
        assert_eq!(got.len(), CAPACITY);
        assert_eq!(got[0], Next::Packet(p(2)));
        assert_eq!(got[CAPACITY - 1], Next::Packet(p(CAPACITY as u32 + 1)));
        assert_eq!(jb.stats().lost, 1);
    }

    #[test]
    fn catch_up_keeps_the_newest_and_skips_the_gap_before_them() {
        let mut jb = JitterBuffer::new();
        assert!(!jb.catch_up(3));
        jb.push(0, p(0));
        assert_eq!(jb.pop(), Next::Packet(p(0)));
        // 1 to 4 and 7 never arrive.
        for s in [5, 6, 8, 9] {
            jb.push(s, p(s));
        }
        // The newest 3 are 7 to 9. 7 is missing, so playback resumes at 8.
        assert!(jb.catch_up(3));
        assert_eq!(
            pop_all(&mut jb),
            vec![Next::Packet(p(8)), Next::Packet(p(9))]
        );
        assert_eq!((jb.stats().late, jb.stats().lost), (2, 5));
        jb.push(10, p(10));
        jb.push(11, p(11));
        assert!(!jb.catch_up(3), "within the window");
        assert_eq!(pop_all(&mut jb).len(), 2);
    }

    #[test]
    fn resync_after_large_jump() {
        for jump in [1_000_000u32, 0u32.wrapping_sub(1_000_000)] {
            let mut jb = JitterBuffer::new();
            jb.push(100, p(100));
            assert_eq!(jb.pop(), Next::Packet(p(100)));
            let new = 100u32.wrapping_add(jump);
            jb.push(new, p(new));
            jb.push(new + 1, p(new + 1));
            assert_eq!(
                pop_all(&mut jb),
                vec![Next::Packet(p(new)), Next::Packet(p(new + 1))]
            );
        }
    }

    struct Rng(u64);
    impl Rng {
        // splitmix64
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    const TARGET: usize = 9_600; // 200 ms at 48 kHz
    const FRAME: usize = 960;
    const BLOCK: f64 = 480.0;
    const SETTLE_BLOCKS: usize = 500; // 5 s
    const RUN_BLOCKS: usize = 60_000; // 10 min

    /// Returns (worst smoothed error in ms after settle, minimum raw fill after settle).
    fn simulate(drift: f64, seed: u64) -> (f64, usize) {
        let mut rng = Rng(seed);
        let period = FRAME as f64 / (48_000.0 * (1.0 + drift));
        let frames = (RUN_BLOCKS as f64 * 0.01 / period) as usize + 400;
        let first_seq = u32::MAX - 5_000; // the run crosses the wrap
        let mut pkts: Vec<(f64, u32)> = (0..frames)
            .filter_map(|k| {
                if rng.unit() < 0.05 {
                    return None;
                }
                let delay = 0.020 + rng.unit() * 0.060;
                Some((k as f64 * period + delay, first_seq.wrapping_add(k as u32)))
            })
            .collect();
        pkts.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut jb = JitterBuffer::new();
        let mut ctl = DriftController::new(TARGET, 48_000);
        let (mut queue, mut carry, mut next_pkt) = (0usize, 0.0f64, 0usize);
        let (mut started_at, mut worst, mut min_fill) = (None, 0.0f64, usize::MAX);
        for b in 0usize.. {
            let now = (b + 1) as f64 * 0.01;
            while next_pkt < pkts.len() && pkts[next_pkt].0 <= now {
                jb.push(pkts[next_pkt].1, vec![0; 80]);
                next_pkt += 1;
            }
            while queue < TARGET {
                match jb.pop() {
                    Next::Packet(_) | Next::Lost => queue += FRAME,
                    Next::NotYet => break,
                }
            }
            if started_at.is_none() && queue >= TARGET {
                started_at = Some(b);
            }
            let Some(start) = started_at else { continue };
            let measuring = b - start >= SETTLE_BLOCKS;
            let ratio = ctl.update(queue);
            let need = BLOCK / ratio + carry;
            let take = need.floor();
            carry = need - take;
            let take = take as usize;
            let left = queue.saturating_sub(take);
            if measuring {
                worst = worst.max(ctl.error_ms().abs());
                min_fill = min_fill.min(queue).min(if take > queue { 0 } else { left });
            }
            queue = left;
            if b - start >= RUN_BLOCKS {
                return (worst, min_fill);
            }
        }
        unreachable!()
    }

    #[test]
    fn drift_simulation_keeps_fill_near_target() {
        for (name, drift, seed) in [
            ("sender fast +0.1%", 0.001, 1),
            ("no drift", 0.0, 2),
            ("sender slow -0.1%", -0.001, 3),
        ] {
            let (worst, min_fill) = simulate(drift, seed);
            println!("{name}: worst smoothed error {worst:.2} ms, min raw fill {min_fill} samples");
            assert!(worst <= 40.0, "{name}: smoothed error {worst} ms");
            assert!(min_fill > 0, "{name}: queue ran dry");
        }
    }
}

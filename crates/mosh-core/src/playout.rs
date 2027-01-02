//! Jitter buffer and drift controller for received streams.

/// A newest buffered packet this many sequence numbers ahead makes a missing expected packet `Lost`.
pub const REORDER_WINDOW: u32 = 3;
/// Most packets held at once. A confirmed jump further than this resyncs.
pub const CAPACITY: usize = 64;
/// Frames past the target delay that `pop` lets the queue and the pending sequences reach before it counts them as
/// excess.
pub const TRIM_SLACK: u32 = 2;
/// Calls in a row that must find excess before `pop` skips it: one second of 20 ms frames. Jitter, a stray packet or a
/// render catch-up clears sooner. A stall backlog or a shorter network path does not.
pub const TRIM_AFTER: u32 = 50;
/// Skipped sequences `pop` still hands out at the end of a skip, so the decoder is back in step with the encoder when
/// the next packet plays. After 16 it plays tones, music, voice and a lone kick within 0.1 dB of a decoder that heard
/// every packet. After 8 it can play the quiet after a kick 15 dB too loud.
pub const SETTLE: u32 = 16;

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
    /// A packet there is no time to play, or `None` where packets never came. Decode or conceal it, then throw the
    /// sound away: the next packet was encoded against it. A skip hands out its first sequence and its last [`SETTLE`].
    Skipped(Option<Vec<u8>>),
    /// The packets from here on are not a sequel to the last ones: the sender started over, or was gone for more than
    /// `CAPACITY` packets. Start the decoder over.
    Resync,
    /// Wait for more datagrams.
    NotYet,
}

/// Counters for stats. `received` counts every `push`, including duplicates and late packets.
/// `lost` counts sequence numbers skipped without a packet. `late` counts packets that came after their turn, or were
/// dropped unplayed to cap the delay or by a resync, and `dropped` counts only the second kind. A packet that misses its
/// turn and comes after all is in both `lost` and `late`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JitterStats {
    pub received: u64,
    pub duplicates: u64,
    pub late: u64,
    pub dropped: u64,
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
    /// The sequence that plays next after a skip. `pop` hands out the ones before it as `Skipped`.
    resume: u32,
    /// The last call returned `Skipped`. The frame after a skip plays without another look at the delay.
    skipping: bool,
    resynced: bool,
    max_delay: u32,
    /// A packet too far from `expected` to store, kept until the next sequence number confirms the jump.
    probation: Option<(u32, Vec<u8>)>,
    excess_run: u32,
    lowest_total: u32,
    stats: JitterStats,
}

impl JitterBuffer {
    /// `max_delay` is the receiver's target delay in frames. After a stall `pop` skips the backlog past it, so the
    /// delay returns to the target instead of growing by the stall.
    pub fn new(max_delay: u32) -> Self {
        assert!(
            (REORDER_WINDOW + 1..=CAPACITY as u32).contains(&max_delay),
            "max_delay {max_delay} must exceed the reorder window and fit the buffer"
        );
        Self {
            slots: std::array::from_fn(|_| None),
            started: false,
            expected: 0,
            newest: 0,
            resume: 0,
            skipping: false,
            resynced: false,
            max_delay,
            probation: None,
            excess_run: 0,
            lowest_total: 0,
            stats: JitterStats::default(),
        }
    }

    pub fn stats(&self) -> JitterStats {
        self.stats
    }

    /// Moves the target delay, in frames. A run of excess counted against the old one starts again.
    pub fn set_max_delay(&mut self, max_delay: u32) {
        assert!(
            (REORDER_WINDOW + 1..=CAPACITY as u32).contains(&max_delay),
            "max_delay {max_delay} must exceed the reorder window and fit the buffer"
        );
        if max_delay != self.max_delay {
            self.max_delay = max_delay;
            self.excess_run = 0;
        }
    }

    /// Sequence numbers from the expected one to the newest, held or still awaited.
    pub fn pending(&self) -> u32 {
        if !self.started {
            return 0;
        }
        (dist(self.newest, self.expected) + 1).max(0) as u32
    }

    fn slot(seq: u32) -> usize {
        seq as usize % CAPACITY
    }

    /// Stores a datagram payload. Duplicates and packets older than the expected sequence are dropped.
    /// A packet more than `CAPACITY` away waits for the next sequence number before the buffer jumps to it.
    pub fn push(&mut self, seq: u32, payload: Vec<u8>) {
        self.stats.received += 1;
        let d = dist(seq, self.expected);
        if !self.started {
            self.restart(seq);
        } else if d.unsigned_abs() as usize > CAPACITY {
            // A sender restart or a long outage, confirmed by two in a row. One stray packet is ignored.
            match self.probation.take() {
                Some((prev, first)) if prev.wrapping_add(1) == seq => {
                    self.restart(prev);
                    self.slots[Self::slot(prev)] = Some(first);
                }
                _ => {
                    self.probation = Some((seq, payload));
                    return;
                }
            }
        } else if d < 0 {
            self.stats.late += 1;
            return;
        } else if d as usize == CAPACITY {
            // Full: give up on the expected packet so the window moves forward.
            self.skip();
        }
        let slot = &mut self.slots[Self::slot(seq)];
        if slot.is_some() {
            self.stats.duplicates += 1;
            return;
        }
        *slot = Some(payload);
        if dist(seq, self.newest) > 0 {
            self.newest = seq;
        }
    }

    /// Starts over at `seq`, counting the packets it drops as late.
    fn restart(&mut self, seq: u32) {
        let held = self.slots.iter().filter(|s| s.is_some()).count() as u64;
        self.stats.late += held;
        self.stats.dropped += held;
        self.slots.fill_with(|| None);
        self.resynced = self.started;
        self.started = true;
        self.expected = seq;
        self.newest = seq;
        self.resume = seq;
    }

    /// Gives up on the expected sequence number: lost if it never arrived, late if its packet is dropped unplayed.
    fn skip(&mut self) -> Option<Vec<u8>> {
        let packet = self.slots[Self::slot(self.expected)].take();
        if packet.is_some() {
            self.stats.late += 1;
            self.stats.dropped += 1;
        } else {
            self.stats.lost += 1;
        }
        self.expected = self.expected.wrapping_add(1);
        packet
    }

    /// Sequences still to skip before the next one plays.
    fn to_skip(&self) -> u32 {
        dist(self.resume, self.expected).max(0) as u32
    }

    /// Skips the expected sequence and returns its packet, then goes on past those the decoder can do without: all but
    /// the last `SETTLE`, and of a run that never came all but the last, which the packet after it may carry as FEC.
    fn skip_one(&mut self) -> Option<Vec<u8>> {
        let packet = self.skip();
        while self.to_skip() > SETTLE {
            self.skip();
        }
        if packet.is_none() {
            let held = |jb: &Self, seq| jb.slots[Self::slot(seq)].is_some();
            while self.to_skip() > 1
                && !held(self, self.expected)
                && !held(self, self.expected.wrapping_add(1))
            {
                self.skip();
            }
        }
        packet
    }

    /// Sets how far to skip, if at all. Pending counts every sequence number from the expected one to the newest, held
    /// or awaited. Two rules cap the delay, and neither skips the newest:
    /// - More than `max_delay` pending: skip the older ones and the gap before the next held packet at once.
    /// - Queued plus pending above `max_delay + TRIM_SLACK` on `TRIM_AFTER` calls in a row since either rule last
    ///   fired: skip the oldest pending ones by as much as the lowest of those totals exceeded `max_delay`.
    fn cap_delay(&mut self, queued: u32) {
        let pending = self.pending();
        let total = queued.saturating_add(pending);
        if pending > self.max_delay {
            let head = self.newest.wrapping_add(1).wrapping_sub(self.max_delay);
            while self.resume != self.newest
                && (dist(head, self.resume) > 0 || self.slots[Self::slot(self.resume)].is_none())
            {
                self.resume = self.resume.wrapping_add(1);
            }
            self.excess_run = 0;
        } else if total > self.max_delay + TRIM_SLACK {
            self.lowest_total = if self.excess_run == 0 {
                total
            } else {
                self.lowest_total.min(total)
            };
            self.excess_run += 1;
            if self.excess_run == TRIM_AFTER {
                let excess = (self.lowest_total - self.max_delay).min(pending.saturating_sub(1));
                self.resume = self.expected.wrapping_add(excess);
                self.excess_run = 0;
            }
        } else {
            self.excess_run = 0;
        }
    }

    /// Next frame decision. Advances the expected sequence on all but `NotYet` and `Resync`. `queued` is the frames the
    /// receiver has decoded and not played yet. Once the delay is past its cap, the calls return `Skipped` until it is
    /// back under, and then the packet to play.
    pub fn pop(&mut self, queued: u32) -> Next {
        if !self.started {
            return Next::NotYet;
        }
        if std::mem::take(&mut self.resynced) {
            return Next::Resync;
        }
        if !self.skipping {
            // Left where the last skip ended, it would read as ahead once 2^31 packets have played.
            self.resume = self.expected;
            self.cap_delay(queued);
        }
        self.skipping = self.to_skip() > 0;
        if self.skipping {
            return Next::Skipped(self.skip_one());
        }
        if let Some(p) = self.slots[Self::slot(self.expected)].take() {
            self.expected = self.expected.wrapping_add(1);
            return Next::Packet(p);
        }
        if dist(self.newest, self.expected) >= REORDER_WINDOW as i32 {
            self.skip();
            return Next::Lost;
        }
        Next::NotYet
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
    pub const BLOCK_S: f64 = 0.01;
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
        let integral =
            (self.integral + Self::KI * Self::BLOCK_S * err_s).clamp(-Self::MAX_DEV, Self::MAX_DEV);
        // While the ratio is pinned at its limit, as on the way to a moved target, the integral
        // only grows toward zero: what it gathered meanwhile would carry the fill past the target.
        if (Self::KP * err_s + integral).abs() <= Self::MAX_DEV
            || integral.abs() < self.integral.abs()
        {
            self.integral = integral;
        }
        (1.0 - (Self::KP * err_s + self.integral)).clamp(1.0 - Self::MAX_DEV, 1.0 + Self::MAX_DEV)
    }

    /// Steers to a new target from the next update on. The fill gets there at the ratio's limit,
    /// 5 ms per second, and the clock offset learned so far is kept.
    pub fn retarget(&mut self, target_samples: usize) {
        self.target = target_samples as f64;
    }

    /// The smoothed fill, in samples per channel.
    pub fn smoothed(&self) -> f64 {
        self.smoothed
    }

    /// Smoothed fill minus target, in milliseconds. Positive means too full.
    pub fn error_ms(&self) -> f64 {
        (self.smoothed - self.target) / self.rate * 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 200 ms target in 20 ms frames, as the receiver passes it.
    const MAX: u32 = 10;

    fn p(seq: u32) -> Vec<u8> {
        seq.to_le_bytes().to_vec()
    }

    /// The next frame to play, past what is only handed to the decoder.
    fn pop_played(jb: &mut JitterBuffer, queued: u32) -> Next {
        loop {
            match jb.pop(queued) {
                Next::Skipped(_) | Next::Resync => {}
                n => return n,
            }
        }
    }

    fn pop_all(jb: &mut JitterBuffer) -> Vec<Next> {
        let mut out = Vec::new();
        loop {
            match pop_played(jb, 0) {
                Next::NotYet => return out,
                n => out.push(n),
            }
        }
    }

    #[test]
    fn in_order() {
        let mut jb = JitterBuffer::new(MAX);
        assert_eq!(jb.pop(0), Next::NotYet);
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
        let mut jb = JitterBuffer::new(MAX);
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
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        jb.push(2, p(2));
        jb.push(3, p(3));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        assert_eq!(jb.pop(0), Next::NotYet);
        jb.push(4, p(4));
        assert_eq!(jb.pop(0), Next::Lost);
        assert_eq!(jb.next_payload(), Some(&p(2)[..]));
        assert_eq!(jb.pop(0), Next::Packet(p(2)));
        assert_eq!(jb.stats().lost, 1);
    }

    #[test]
    fn burst_loss() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        for s in 5..8 {
            jb.push(s, p(s));
        }
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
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
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        jb.push(0, p(0));
        jb.push(1, p(1));
        jb.push(1, p(1));
        assert_eq!(pop_all(&mut jb).len(), 2);
        assert_eq!(jb.stats().duplicates, 2);
    }

    #[test]
    fn late_packet_is_dropped() {
        let mut jb = JitterBuffer::new(MAX);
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
        assert_eq!(jb.pop(0), Next::NotYet);
        assert_eq!(jb.stats().late, 2);
    }

    #[test]
    fn wraparound() {
        let mut jb = JitterBuffer::new(MAX);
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
        let mut jb = JitterBuffer::new(CAPACITY as u32);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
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
    fn resync_after_large_jump() {
        for jump in [1_000_000u32, 0u32.wrapping_sub(1_000_000)] {
            let mut jb = JitterBuffer::new(MAX);
            jb.push(100, p(100));
            assert_eq!(jb.pop(0), Next::Packet(p(100)));
            let new = 100u32.wrapping_add(jump);
            jb.push(new, p(new));
            jb.push(new + 1, p(new + 1));
            assert_eq!(
                pop_all(&mut jb),
                vec![Next::Packet(p(new)), Next::Packet(p(new + 1))]
            );
        }
    }

    #[test]
    fn a_stray_far_packet_is_ignored_until_the_next_one_confirms_the_jump() {
        // One far ahead, one far behind (a stale duplicate).
        for stray in [1_000_000u32, 900] {
            let mut jb = JitterBuffer::new(MAX);
            for s in 1000..1003 {
                jb.push(s, p(s));
            }
            assert_eq!(jb.pop(0), Next::Packet(p(1000)));
            jb.push(stray, p(stray));
            jb.push(1003, p(1003));
            assert_eq!(
                pop_all(&mut jb),
                vec![
                    Next::Packet(p(1001)),
                    Next::Packet(p(1002)),
                    Next::Packet(p(1003))
                ],
                "stray {stray}"
            );
        }
    }

    #[test]
    fn a_resync_counts_the_buffered_packets_it_drops() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        // 50 packets wait while the receiver's queue is full. Then 51 to 65 never arrive.
        for s in 1..=50 {
            jb.push(s, p(s));
        }
        jb.push(66, p(66));
        jb.push(67, p(67));
        assert_eq!(
            pop_all(&mut jb),
            vec![Next::Packet(p(66)), Next::Packet(p(67))]
        );
        assert_eq!(jb.stats().late, 50);
    }

    #[test]
    fn a_full_buffer_counts_a_held_expected_packet_as_late_not_lost() {
        let mut jb = JitterBuffer::new(CAPACITY as u32);
        for s in 0..=CAPACITY as u32 {
            jb.push(s, p(s));
        }
        assert_eq!((jb.stats().late, jb.stats().lost), (1, 0));
        assert_eq!(jb.pop(0), Next::Packet(p(1)));
    }

    #[test]
    fn a_loss_after_long_in_order_flow_is_still_reported() {
        // Loss detection measures from the newest packet, so the newest must follow in-order flow, across the wrap.
        let start = u32::MAX - 500;
        let mut jb = JitterBuffer::new(MAX);
        for k in 0..1000 {
            let s = start.wrapping_add(k);
            jb.push(s, p(s));
            assert_eq!(jb.pop(0), Next::Packet(p(s)));
        }
        let gone = start.wrapping_add(1000);
        for s in (1..=REORDER_WINDOW).map(|k| gone.wrapping_add(k)) {
            jb.push(s, p(s));
        }
        assert_eq!(jb.pop(0), Next::Lost);
        assert_eq!(jb.pop(0), Next::Packet(p(gone.wrapping_add(1))));
    }

    #[test]
    fn a_backlog_that_lasts_is_trimmed_by_its_smallest_excess() {
        for (held, late, skipped) in [
            (TRIM_SLACK, 0..0, 0),
            (TRIM_SLACK + 1, 0..0, TRIM_SLACK),
            (8, 0..0, 7),
            (8, 20..23, 5),
        ] {
            let mut jb = JitterBuffer::new(MAX);
            let mut arrived = 0;
            for k in 0..TRIM_AFTER {
                if !late.contains(&k) {
                    for s in arrived..held + k {
                        jb.push(s, p(s));
                    }
                    arrived = held + k;
                }
                let first = if k + 1 == TRIM_AFTER { k + skipped } else { k };
                assert_eq!(
                    pop_played(&mut jb, MAX),
                    Next::Packet(p(first)),
                    "{held} held, frame {k}"
                );
            }
            assert_eq!(jb.stats().late, u64::from(skipped), "{held} held");
        }
    }

    #[test]
    fn a_stray_packet_far_ahead_of_a_full_queue_skips_nothing() {
        let mut jb = JitterBuffer::new(MAX);
        for s in 0..40 {
            jb.push(s, p(s));
            if s == 12 {
                jb.push(20, p(20));
            }
            assert_eq!(jb.pop(MAX), Next::Packet(p(s)), "packet {s}");
        }
    }

    #[test]
    fn excess_that_keeps_clearing_never_trims_however_often_it_recurs() {
        let mut jb = JitterBuffer::new(MAX);
        for s in 0..1000 {
            jb.push(s, p(s));
            // Ahead of a full queue this sits over the threshold for 8 calls, then clears.
            if s % 20 == 5 {
                jb.push(s + 8, p(s + 8));
            }
            assert_eq!(jb.pop(MAX), Next::Packet(p(s)), "packet {s}");
        }
    }

    #[test]
    fn a_full_queue_with_nothing_pending_neither_skips_nor_spins() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        for _ in 0..100 {
            assert_eq!(jb.pop(MAX + TRIM_SLACK + 4), Next::NotYet);
        }
        assert_eq!(jb.stats().lost, 0);
    }

    #[test]
    fn pop_skips_a_stall_backlog_and_the_gap_ahead_of_the_next_packet() {
        let mut jb = JitterBuffer::new(4);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        // 1 to 4 and 7 never arrive.
        for s in [5, 6, 8, 9] {
            jb.push(s, p(s));
        }
        // Only 6 to 9 are within 4 of the newest. 5 is dropped and 1 to 4 are lost.
        assert_eq!(pop_all(&mut jb), vec![Next::Packet(p(6))]);
        // A single loss inside the window is still concealed.
        jb.push(10, p(10));
        assert_eq!(
            pop_all(&mut jb),
            vec![
                Next::Lost,
                Next::Packet(p(8)),
                Next::Packet(p(9)),
                Next::Packet(p(10))
            ]
        );
        assert_eq!((jb.stats().late, jb.stats().lost), (1, 5));
    }

    #[test]
    fn a_skip_hands_the_decoder_its_first_packet_and_its_last_ones() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        for s in 1..=40 {
            jb.push(s, p(s));
        }
        // 1 to 30 are too old to play.
        let handed = std::iter::once(1).chain(31 - SETTLE..31);
        for s in handed {
            assert_eq!(jb.pop(0), Next::Skipped(Some(p(s))), "packet {s}");
        }
        assert_eq!(jb.pop(0), Next::Packet(p(31)));
        assert_eq!((jb.stats().late, jb.stats().dropped), (30, 30));
    }

    #[test]
    fn a_skipped_run_that_never_came_is_concealed_at_most_twice() {
        for (gone, concealed) in [(1, 1), (2, 2), (5, 2), (40, 2)] {
            let mut jb = JitterBuffer::new(4);
            jb.push(0, p(0));
            assert_eq!(jb.pop(0), Next::Packet(p(0)));
            let back = gone + 1;
            for s in back..back + 4 {
                jb.push(s, p(s));
            }
            for _ in 0..concealed {
                assert_eq!(jb.pop(0), Next::Skipped(None), "{gone} gone");
            }
            // The last one is next to the packet that may carry it as FEC.
            assert_eq!(jb.pop(0), Next::Packet(p(back)), "{gone} gone");
            assert_eq!(jb.stats().lost, u64::from(gone));
        }
    }

    #[test]
    fn a_far_jump_resyncs_once_and_a_first_packet_does_not() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(100, p(100));
        assert_eq!(jb.pop(0), Next::Packet(p(100)));
        jb.push(9000, p(9000));
        jb.push(9001, p(9001));
        assert_eq!(jb.pop(0), Next::Resync);
        assert_eq!(jb.pop(0), Next::Packet(p(9000)));
        assert_eq!(jb.pop(0), Next::Packet(p(9001)));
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

    #[test]
    fn a_stream_that_played_past_the_wrap_without_a_skip_skips_nothing() {
        let mut jb = JitterBuffer::new(MAX);
        jb.push(0, p(0));
        assert_eq!(jb.pop(0), Next::Packet(p(0)));
        // As after another 2^32 - 6 packets that played in turn, too many to push here.
        let seq = u32::MAX - 4;
        (jb.expected, jb.newest) = (seq, seq.wrapping_sub(1));
        for s in (0..10).map(|k| seq.wrapping_add(k)) {
            jb.push(s, p(s));
            assert_eq!(jb.pop(0), Next::Packet(p(s)));
        }
        assert_eq!((jb.stats().late, jb.stats().lost), (0, 0));
    }

    /// `pop` as it was before it handed out what it skips (#365): it skips at once and says nothing of it.
    fn pop_at_once(jb: &mut JitterBuffer, queued: u32) -> Next {
        if !jb.started {
            return Next::NotYet;
        }
        let pending = jb.pending();
        let total = queued.saturating_add(pending);
        if pending > jb.max_delay {
            let head = jb.newest.wrapping_add(1).wrapping_sub(jb.max_delay);
            while jb.expected != jb.newest
                && (dist(head, jb.expected) > 0
                    || jb.slots[JitterBuffer::slot(jb.expected)].is_none())
            {
                jb.skip();
            }
            jb.excess_run = 0;
        } else if total > jb.max_delay + TRIM_SLACK {
            jb.lowest_total = if jb.excess_run == 0 {
                total
            } else {
                jb.lowest_total.min(total)
            };
            jb.excess_run += 1;
            if jb.excess_run == TRIM_AFTER {
                for _ in 0..(jb.lowest_total - jb.max_delay).min(pending.saturating_sub(1)) {
                    jb.skip();
                }
                jb.excess_run = 0;
            }
        } else {
            jb.excess_run = 0;
        }
        if let Some(p) = jb.slots[JitterBuffer::slot(jb.expected)].take() {
            jb.expected = jb.expected.wrapping_add(1);
            return Next::Packet(p);
        }
        if dist(jb.newest, jb.expected) >= REORDER_WINDOW as i32 {
            jb.skip();
            return Next::Lost;
        }
        Next::NotYet
    }

    /// Random links with loss, jitter, duplicates, stalls, outages, sender restarts and moved targets, played as the
    /// receiver plays them. What plays, when, the packet a loss may recover from, and every counter stay as they were.
    #[test]
    fn handing_out_what_is_skipped_changes_nothing_that_plays() {
        let (mut resyncs, mut trims, mut lost) = (0u64, 0u64, 0u64);
        for seed in 0..3_000 {
            let mut rng = Rng(seed);
            let (loss, jitter) = (rng.unit() * 0.2, rng.unit() * 12.0);
            let (mut seq, mut held_until) = (rng.next() as u32, 0.0);
            let mut pkts: Vec<(f64, u32)> = Vec::new();
            for k in 0..400 {
                // Blocks of 10 ms, and a packet every other one.
                let sent = f64::from(k) * 2.0;
                match rng.next() % 300 {
                    0 => held_until = sent + rng.unit() * 120.0,
                    1 => seq = seq.wrapping_add(rng.next() as u32 % 90),
                    2 => seq = rng.next() as u32,
                    _ => {}
                }
                seq = seq.wrapping_add(1);
                let copies = 1 + usize::from(rng.unit() < 0.02);
                for _ in 0..copies {
                    if rng.unit() >= loss {
                        pkts.push((sent.max(held_until) + rng.unit() * jitter, seq));
                    }
                }
            }
            pkts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut pkts = pkts.into_iter().peekable();
            let (mut new, mut old) = (JitterBuffer::new(MAX), JitterBuffer::new(MAX));
            // The queue in blocks: a packet fills two.
            let (mut queue, mut cap, mut playing) = (0, MAX, false);
            for block in 0..900 {
                while let Some((_, s)) = pkts.next_if(|(at, _)| *at <= f64::from(block)) {
                    new.push(s, p(s));
                    old.push(s, p(s));
                }
                if rng.next().is_multiple_of(200) {
                    cap = REORDER_WINDOW + 2 + rng.next() as u32 % 30;
                    new.set_max_delay(cap);
                    old.set_max_delay(cap);
                }
                while queue < 2 * (cap + 1) {
                    let plays = loop {
                        match new.pop(queue / 2) {
                            Next::Skipped(_) => {}
                            Next::Resync => resyncs += 1,
                            next => break next,
                        }
                    };
                    let what = format!("stream {seed}, block {block}");
                    assert_eq!(plays, pop_at_once(&mut old, queue / 2), "{what}");
                    assert_eq!(new.stats(), old.stats(), "{what}");
                    assert_eq!(new.pending(), old.pending(), "{what}");
                    assert_eq!(new.next_payload(), old.next_payload(), "{what}");
                    if plays == Next::NotYet {
                        break;
                    }
                    queue += 2;
                }
                playing = queue > 0 && (playing || queue >= 2 * cap);
                queue -= u32::from(playing);
            }
            trims += new.stats().dropped;
            lost += new.stats().lost;
        }
        let seen = (resyncs, trims, lost);
        assert!(
            resyncs > 1_000 && trims > 10_000 && lost > 10_000,
            "the links are too kind: {seen:?} resyncs, dropped, lost"
        );
    }

    const TARGET: usize = 9_600; // 200 ms at 48 kHz
    const TARGET_MS: f64 = 200.0;
    const FRAME: usize = 960;
    const JITTER_S: f64 = 0.060;
    const SETTLED_MS: f64 = TARGET_MS + JITTER_S * 1_000.0 + FRAME as f64 / 48.0;
    const SETTLED_WITHIN_S: f64 = 1.5;
    const BLOCK: f64 = 480.0;

    struct Run {
        /// Seconds and delay in ms of each played block. The delay is the PCM queue plus 20 ms for each sequence from
        /// the expected one to the newest, held or awaited.
        delays: Vec<(f64, f64)>,
        /// Seconds at which the queue ran dry.
        underruns: Vec<f64>,
        stats: JitterStats,
        /// Packets the network dropped among the sequences the jitter buffer moved past.
        drops: u64,
    }

    #[derive(Default)]
    struct Link {
        outages: Vec<(f64, f64)>,
        stalls: Vec<(f64, f64)>,
        faster_at: f64,
        faster_by: f64,
    }

    /// Plays one stream for `seconds` the way `mosh-audio` does. It decodes ahead to the target plus one frame, plays
    /// 10 ms blocks at the controller's ratio, and when the queue runs dry it stops until the queue refills to the
    /// target. The sender's clock runs `drift` fast. The network drops 5% of packets at random and every packet sent
    /// inside a `link.outages` window, and delays the rest by 20 to 80 ms. A `link.stalls` window holds the link: when
    /// it ends, the link delivers its backlog in send order, one packet per 3 ms and each up to 10 ms late, so the
    /// backlog arrives across several blocks and partly out of order. Packets sent meanwhile wait behind it.
    fn simulate(drift: f64, seed: u64, seconds: f64, link: &Link) -> Run {
        let mut rng = Rng(seed);
        let period = FRAME as f64 / (48_000.0 * (1.0 + drift));
        let first_seq = u32::MAX - 5_000; // the run crosses the wrap
        let mut dropped = vec![false; (seconds / period) as usize + 100];
        let mut pkts = Vec::new();
        for (k, lost) in dropped.iter_mut().enumerate() {
            let sent = k as f64 * period;
            let (random_loss, delay) = (rng.unit() < 0.05, 0.020 + rng.unit() * JITTER_S);
            // Frame 0 arrives first, so the stream starts at `first_seq` and no earlier frame straggles in late.
            let delay = if k == 0 { 0.020 } else { delay };
            *lost =
                k > 0 && (random_loss || link.outages.iter().any(|&(a, b)| (a..b).contains(&sent)));
            let mut arrival = sent
                + delay
                + if sent < link.faster_at {
                    link.faster_by
                } else {
                    0.0
                };
            for &(a, b) in &link.stalls {
                let behind = b + (sent - a) / period * 0.003;
                if sent >= a && behind > arrival {
                    arrival = behind + rng.unit() * 0.01;
                }
            }
            if !*lost {
                pkts.push((arrival, first_seq.wrapping_add(k as u32)));
            }
        }
        pkts.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut jb = JitterBuffer::new(MAX);
        let mut ctl = DriftController::new(TARGET, 48_000);
        let (mut queue, mut carry, mut next_pkt, mut playing) = (0usize, 0.0f64, 0usize, false);
        let (mut delays, mut underruns) = (Vec::new(), Vec::new());
        for b in 0usize.. {
            let now = (b + 1) as f64 * 0.01;
            if now > seconds {
                break;
            }
            while next_pkt < pkts.len() && pkts[next_pkt].0 <= now {
                jb.push(pkts[next_pkt].1, vec![0; 80]);
                next_pkt += 1;
            }
            while queue < TARGET + FRAME {
                match jb.pop((queue / FRAME) as u32) {
                    Next::Packet(_) | Next::Lost => queue += FRAME,
                    Next::Skipped(_) | Next::Resync => {}
                    Next::NotYet => break,
                }
            }
            if !playing {
                if queue < TARGET {
                    continue;
                }
                (playing, ctl, carry) = (true, DriftController::new(TARGET, 48_000), 0.0);
            }
            let need = BLOCK / ctl.update(queue) + carry;
            let take = need.floor();
            carry = need - take;
            let Some(left) = queue.checked_sub(take as usize) else {
                playing = false;
                underruns.push(now);
                continue;
            };
            queue = left;
            let pending = (dist(jb.newest, jb.expected) + 1).max(0);
            delays.push((now, queue as f64 / 48.0 + f64::from(pending) * 20.0));
        }
        let passed = dist(jb.expected, first_seq) as usize;
        let drops = dropped[..passed].iter().filter(|&&d| d).count() as u64;
        Run {
            delays,
            underruns,
            stats: jb.stats(),
            drops,
        }
    }

    #[test]
    fn drift_simulation_holds_the_delay_at_target() {
        const SECONDS: f64 = 600.0;
        let mut means = Vec::new();
        for (name, drift, seed) in [
            ("sender fast +0.1%", 0.001, 1),
            ("no drift", 0.0, 2),
            ("sender slow -0.1%", -0.001, 3),
        ] {
            let run = simulate(drift, seed, SECONDS, &Link::default());
            // Jitter moves single blocks by tens of ms, so bound the peak and hold the mean to the target.
            let settled: Vec<f64> = run
                .delays
                .iter()
                .filter(|d| d.0 >= 5.0)
                .map(|d| d.1)
                .collect();
            let peak = settled.iter().fold(0.0f64, |a, &d| a.max(d));
            let tail = &settled[settled.len() - 30_000..];
            let last = tail.iter().sum::<f64>() / tail.len() as f64;
            println!(
                "{name}: peak delay {peak:.0} ms, mean of the last 5 min {last:.1} ms, {:?}, drops {}",
                run.stats, run.drops
            );
            assert!(
                run.underruns.is_empty(),
                "{name}: underruns at {:?} s",
                run.underruns
            );
            assert!(peak <= TARGET_MS + 60.0, "{name}: delay reached {peak} ms");
            assert!(
                (last - TARGET_MS).abs() <= 5.0,
                "{name}: steady delay {last} ms"
            );
            assert_eq!(
                run.stats.lost - run.stats.late,
                run.drops,
                "{name}: {:?}",
                run.stats
            );
            means.push(last);
        }
        // The integral term absorbs the clock offset, so the steady delay does not depend on it.
        let spread = means.iter().fold(0.0f64, |a, &m| a.max(m))
            - means.iter().fold(f64::MAX, |a, &m| a.min(m));
        assert!(spread <= 2.0, "steady delays {means:?} ms");
    }

    #[test]
    fn delay_is_back_at_target_when_playback_resumes_after_an_outage() {
        for outages in [
            vec![(10.0, 10.6)],
            vec![(10.0, 11.2)],
            // The second drop starts while the first one's backlog could still be buffered.
            vec![(10.0, 10.6), (11.0, 11.6)],
        ] {
            let link = Link {
                outages: outages.clone(),
                ..Link::default()
            };
            let run = simulate(0.0, 2, 30.0, &link);
            let end = outages.last().unwrap().1;
            let after = run.delays.iter().filter(|d| d.0 >= end);
            let worst = after.map(|d| d.1).fold(0.0f64, f64::max);
            println!(
                "outages {outages:?}: worst delay {worst:.0} ms after, {:?}, drops {}",
                run.stats, run.drops
            );
            assert!(
                worst <= TARGET_MS + 60.0,
                "outages {outages:?}: delay {worst} ms"
            );
            assert_eq!(
                run.stats.lost - run.stats.late,
                run.drops,
                "outages {outages:?}: {:?}",
                run.stats
            );
        }
    }

    #[test]
    fn delay_is_back_near_target_soon_after_a_stall_backlog_has_arrived() {
        // A short stall drains part of the queue. The longer ones run it dry, then refill it from their own backlog.
        for stall in [(10.0, 10.15), (10.0, 10.6), (10.0, 11.2)] {
            let link = Link {
                stalls: vec![stall],
                ..Link::default()
            };
            let run = simulate(0.0, 2, 30.0, &link);
            let after = run
                .delays
                .iter()
                .filter(|d| d.0 >= stall.1 + SETTLED_WITHIN_S);
            let worst = after.map(|d| d.1).fold(0.0f64, f64::max);
            println!(
                "stall {stall:?}: worst delay {worst:.0} ms after, underruns at {:?} s, {:?}",
                run.underruns, run.stats
            );
            assert!(worst <= SETTLED_MS, "stall {stall:?}: delay {worst} ms");
        }
    }

    #[test]
    fn delay_is_back_near_target_soon_after_the_path_gets_faster() {
        for faster in [0.1, 0.15] {
            let link = Link {
                faster_at: 10.0,
                faster_by: faster,
                ..Link::default()
            };
            let run = simulate(0.0, 2, 30.0, &link);
            let after = run
                .delays
                .iter()
                .filter(|d| d.0 >= link.faster_at + SETTLED_WITHIN_S);
            let worst = after.map(|d| d.1).fold(0.0f64, f64::max);
            println!(
                "{faster} s faster: worst delay {worst:.0} ms after, underruns at {:?} s, {:?}",
                run.underruns, run.stats
            );
            assert!(
                run.underruns.is_empty() && worst <= SETTLED_MS,
                "{faster} s faster: delay {worst} ms, underruns at {:?} s",
                run.underruns
            );
        }
    }

    /// Runs the controller for `seconds` against a queue that gains one block each 10 ms and
    /// loses what the ratio plays, with the sender's clock `clock` fast. Returns the fill in ms
    /// after each block, from `fill_ms`.
    fn steer(c: &mut DriftController, fill_ms: f64, clock: f64, seconds: f64) -> Vec<f64> {
        let block = 48_000.0 * DriftController::BLOCK_S;
        let mut fill = fill_ms * 48.0;
        (0..(seconds / DriftController::BLOCK_S) as usize)
            .map(|_| {
                let ratio = c.update(fill.round() as usize);
                assert!((0.995..=1.005).contains(&ratio), "ratio {ratio}");
                fill += block * (1.0 + clock) - block / ratio;
                fill / 48.0
            })
            .collect()
    }

    #[test]
    fn a_moved_target_is_reached_at_the_ratio_limit_and_not_passed() {
        for (from, to) in [(200.0, 300.0), (300.0, 200.0), (200.0, 700.0)] {
            for clock in [-0.001, 0.0, 0.001] {
                let mut c = DriftController::new((from * 48.0) as usize, 48_000);
                let settled = *steer(&mut c, from, clock, 60.0).last().unwrap();
                assert!(
                    (settled - from).abs() < 2.0,
                    "{from} ms at clock {clock}: {settled}"
                );
                c.retarget((to * 48.0) as usize);
                // 5 ms a second is the limit, less what a clock offset takes of it.
                let limit = (to - from).abs() / (5.0 - 1000.0 * clock.abs());
                let fills = steer(&mut c, settled, clock, limit * 1.5 + 20.0);
                let near = |f: &f64| (f - to).abs() < 5.0;
                let arrived = fills.iter().position(near).expect("arrives");
                let secs = arrived as f64 * DriftController::BLOCK_S;
                assert!(secs < limit + 2.0, "{from} to {to} at {clock}: {secs} s");
                assert!(fills[arrived..].iter().all(near), "leaves again");
                let past = fills.iter().map(|f| (f - to) * (to - from).signum());
                let past = past.fold(0.0, f64::max);
                assert!(
                    past < 4.0,
                    "{from} to {to} at {clock}: {past} ms past the target"
                );
            }
        }
    }
}

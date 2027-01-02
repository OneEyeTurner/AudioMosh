//! The share of a stream's packets that were lost or late over the last few seconds, from the
//! jitter buffer's running counters.

use std::collections::VecDeque;

use crate::playout::JitterStats;

/// How far back a [`LossWindow`] looks.
pub const WINDOW_MS: u64 = 10_000;

/// Shares in percent of the packets the sender sent, as far as this member can tell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loss {
    /// Never arrived.
    pub lost_pct: f64,
    /// Arrived after its turn, or was dropped unplayed to cap the delay.
    pub late_pct: f64,
}

impl Loss {
    /// What happened from `a` to `b`, or `None` when no packet was due.
    fn between(a: JitterStats, b: JitterStats) -> Option<Loss> {
        let since = |f: fn(&JitterStats) -> u64| f(&b).saturating_sub(f(&a));
        let late = since(|s| s.late);
        // The buffer counts a packet that misses its turn as lost then, and as late once it comes.
        let missed_turn = late.saturating_sub(since(|s| s.dropped));
        let lost = since(|s| s.lost).saturating_sub(missed_turn);
        let sent = since(|s| s.received).saturating_sub(since(|s| s.duplicates)) + lost;
        // A resync can drop packets that came before the window's first reading, so cap it.
        let pct = |n: u64| (n as f64 * 100.0 / sent as f64).min(100.0);
        (sent > 0).then(|| Loss {
            lost_pct: pct(lost),
            late_pct: pct(late),
        })
    }
}

/// One stream's counters over the last [`WINDOW_MS`].
#[derive(Debug, Default)]
pub struct LossWindow(VecDeque<(u64, JitterStats)>);

impl LossWindow {
    /// Takes the counters as they read at `now_ms`, and gives the shares since the oldest reading
    /// of at most [`WINDOW_MS`] ago. `None` until two readings have packets between them. Counters
    /// that fell are a new player's, so the window starts over.
    pub fn read(&mut self, now_ms: u64, stats: JitterStats) -> Option<Loss> {
        if self
            .0
            .back()
            .is_some_and(|(_, s)| stats.received < s.received)
        {
            self.0.clear();
        }
        self.0.push_back((now_ms, stats));
        self.0
            .retain(|(at, _)| now_ms.saturating_sub(*at) <= WINDOW_MS);
        Loss::between(self.0.front()?.1, stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playout::{JitterBuffer, Next};

    /// Plays 50 packets a second through a jitter buffer, one reading a second. `arrives` says how
    /// many packets later than its turn to arrive a packet comes, or `None` for never.
    fn readings(seconds: u32, arrives: impl Fn(u32) -> Option<u32>) -> Vec<Option<Loss>> {
        let (mut jitter, mut window) = (JitterBuffer::new(10), LossWindow::default());
        let mut shown = vec![window.read(0, jitter.stats())];
        for n in 0..seconds * 50 {
            for seq in n.saturating_sub(20)..=n {
                if arrives(seq).is_some_and(|after| seq + after == n) {
                    jitter.push(seq, vec![0]);
                }
            }
            while jitter.pop(0) != Next::NotYet {}
            if (n + 1) % 50 == 0 {
                shown.push(window.read(u64::from(n + 1) * 20, jitter.stats()));
            }
        }
        shown
    }

    #[test]
    fn a_loss_shows_as_its_share_and_is_gone_ten_seconds_later() {
        // Every 10th packet of the 3rd second is lost: 5 of 50.
        let lost = |seq: u32| (100..150).contains(&seq) && seq % 10 == 5;
        let shown = readings(20, |seq| (!lost(seq)).then_some(0));
        assert_eq!(shown[0], None, "nothing was due yet");
        let at = |s: usize| shown[s].unwrap().lost_pct;
        assert_eq!(at(2), 0.0);
        assert!((at(3) - 5.0 / 150.0 * 100.0).abs() < 0.01, "{}", at(3));
        assert!((at(12) - 1.0).abs() < 0.01, "5 of 500, not {}", at(12));
        assert_eq!(at(13), 0.0, "the window has passed it");
        assert!(shown.iter().flatten().all(|l| l.late_pct == 0.0));
    }

    #[test]
    fn a_packet_that_comes_too_late_is_late_and_not_lost() {
        let shown = readings(4, |seq| Some(if seq == 60 { 6 } else { 0 }));
        let last = shown[4].unwrap();
        assert_eq!(last.lost_pct, 0.0);
        assert!((last.late_pct - 0.5).abs() < 0.01, "1 of 200: {last:?}");
    }

    #[test]
    fn a_dropped_backlog_is_late_and_hides_no_loss() {
        let a = JitterStats::default();
        let b = JitterStats {
            received: 96,
            late: 6,
            dropped: 6,
            lost: 4,
            ..a
        };
        let loss = Loss::between(a, b).unwrap();
        assert_eq!((loss.lost_pct, loss.late_pct), (4.0, 6.0));
    }

    #[test]
    fn a_new_player_or_a_silence_past_the_window_starts_over() {
        let at = |received, lost| JitterStats {
            received,
            lost,
            ..JitterStats::default()
        };
        let mut w = LossWindow::default();
        w.read(0, at(100, 0));
        assert!(w.read(1_000, at(140, 10)).unwrap().lost_pct > 0.0);
        assert_eq!(w.read(2_000, at(5, 0)), None, "a new player");
        assert_eq!(w.read(3_000, at(55, 0)).unwrap().lost_pct, 0.0);
        assert_eq!(w.read(60_000, at(105, 9)), None, "nothing to compare with");
    }
}

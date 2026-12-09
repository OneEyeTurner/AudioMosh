//! How far the song on a share has played: its position and length, in the time the play takes
//! at its rate, and whether it holds paused.
//!
//! A queued track's position and length are divided by its speed, a player's by its playback
//! rate, so a receiver advances a progress by its own clock alone ([`Progress::after`]). The
//! sharer sends a progress only when the play [`jumped`] from what it last sent, and the host
//! keeps a [`Board`] that lands each progress with its share's song.
//! Every receiver checks [`check`] at the wire boundary.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::StreamKey;
use crate::room::RoomState;

/// The longest play a progress may describe: a day.
pub const MAX_LENGTH_MS: u32 = 24 * 60 * 60 * 1000;
/// How far a read may stray from where the last progress sent says the play is before it is
/// sent again. Players report their position coarsely, and a receiver's clock drifts little in
/// the seconds between reads.
pub const DRIFT_MS: u64 = 1_500;

/// Where a play stands, in the time it takes at its rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// At most `length_ms`.
    pub at_ms: u32,
    /// 1 to [`MAX_LENGTH_MS`].
    pub length_ms: u32,
    /// The play holds still. Postcard reads a `bool` only from a 0 or 1 byte, so any other byte
    /// fails the frame at decode.
    pub paused: bool,
}

impl Progress {
    /// Where the play stands `elapsed_ms` later: held while paused, else advanced, never past
    /// its end.
    pub fn after(self, elapsed_ms: u64) -> Progress {
        if self.paused {
            return self;
        }
        let at = u64::from(self.at_ms)
            .saturating_add(elapsed_ms)
            .min(u64::from(self.length_ms));
        Progress {
            at_ms: at as u32,
            ..self
        }
    }
}

/// Where a play stands that is `position_ms` into a track of `length_ms`, both in the track's
/// own time, while it plays at `rate` times its own speed: both divided by the rate, to the
/// nearest millisecond. A position outside the track is taken to its nearer end. `None` for a
/// length or rate that is not a positive finite number, a position that is not finite, or a
/// length at that rate under 1 ms or over [`MAX_LENGTH_MS`].
pub fn at_rate(position_ms: f64, length_ms: f64, rate: f64, paused: bool) -> Option<Progress> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(length_ms) || !positive(rate) || !position_ms.is_finite() {
        return None;
    }
    let length = (length_ms / rate).round();
    if !(1.0..=f64::from(MAX_LENGTH_MS)).contains(&length) {
        return None;
    }
    let at = (position_ms / rate).round().clamp(0.0, length);
    Some(Progress {
        at_ms: at as u32,
        length_ms: length as u32,
        paused,
    })
}

/// Why a [`Progress`] is refused.
pub fn check(p: &Progress) -> Result<(), &'static str> {
    if !(1..=MAX_LENGTH_MS).contains(&p.length_ms) {
        return Err("progress length out of range");
    }
    if p.at_ms > p.length_ms {
        return Err("progress past its length");
    }
    Ok(())
}

/// Whether a play read at `now_ms` has left the course that `sent`, sent at `sent_at_ms`, set:
/// it paused or played on, its length changed, or it stands more than [`DRIFT_MS`] from where
/// `sent` says it should. A clock that ran back counts no time.
pub fn jumped(sent: &Progress, sent_at_ms: u64, read: &Progress, now_ms: u64) -> bool {
    let expected = sent.after(now_ms.saturating_sub(sent_at_ms));
    sent.paused != read.paused
        || sent.length_ms != read.length_ms
        || u64::from(expected.at_ms.abs_diff(read.at_ms)) > DRIFT_MS
}

/// Whether a play read now is news to a room that heard `told` `ago_ms` before: it came, it went,
/// or it left the course `told` set.
pub fn news(told: Option<Progress>, ago_ms: u64, read: Option<Progress>) -> bool {
    match (told, read) {
        (Some(sent), Some(read)) => jumped(&sent, 0, &read, ago_ms),
        (sent, read) => sent.is_some() != read.is_some(),
    }
}

/// A progress and the host's `now_ms` when it arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamped {
    pub progress: Progress,
    pub at_ms: u64,
}

impl Stamped {
    /// Where the play stands at `now_ms`.
    pub fn aged(&self, now_ms: u64) -> Progress {
        self.progress.after(now_ms.saturating_sub(self.at_ms))
    }
}

/// The host's record of each share's progress. A progress lands with its share's song: while
/// the host holds a newer song for the share back (see [`crate::playing::Board`]), its progress
/// waits too, so a title never shows beside another song's line. Otherwise it lands at once, so
/// a seek or the next queued track shows now. The reader's limit on songs bounds how often a
/// member's progress can change. A progress that waits keeps its arrival time, so it lands aged
/// by its wait. Unlike songs, the queue source carries progress, and it never waits. Pure: time
/// is `now_ms`, the host's monotonic clock.
#[derive(Debug, Default)]
pub struct Board {
    shown: BTreeMap<StreamKey, Stamped>,
    /// The newest progress that waits for its share's song, per share. `None` inside clears.
    held: BTreeMap<StreamKey, Option<Stamped>>,
}

impl Board {
    pub fn shown(&self) -> &BTreeMap<StreamKey, Stamped> {
        &self.shown
    }

    /// Each share's progress at `now_ms`.
    pub fn aged(&self, now_ms: u64) -> BTreeMap<StreamKey, Progress> {
        self.shown
            .iter()
            .map(|(k, s)| (*k, s.aged(now_ms)))
            .collect()
    }

    /// The share's owner says where its play stands now. Held, in place of any progress held
    /// before, while `wait`: the host holds a newer song for the share. Else applied at once. A
    /// progress that has not [`jumped`] from what the share shows changes nothing and drops a
    /// held one. The caller checks that the sender owns `key` and publishes it. True when the
    /// board changed.
    pub fn offer(
        &mut self,
        key: StreamKey,
        progress: Option<Progress>,
        now_ms: u64,
        wait: bool,
    ) -> bool {
        let same = match (self.shown.get(&key), &progress) {
            (Some(s), Some(p)) => !jumped(&s.progress, s.at_ms, p, now_ms),
            (None, None) => true,
            _ => false,
        };
        if same {
            self.held.remove(&key);
            return false;
        }
        let stamped = progress.map(|progress| Stamped {
            progress,
            at_ms: now_ms,
        });
        if wait {
            self.held.insert(key, stamped);
            return false;
        }
        self.held.remove(&key);
        self.set(key, stamped);
        true
    }

    fn set(&mut self, key: StreamKey, stamped: Option<Stamped>) {
        match stamped {
            Some(s) => self.shown.insert(key, s),
            None => self.shown.remove(&key),
        };
    }

    /// Applies each held progress whose share no longer `waits` for its song. True when the
    /// board changed.
    pub fn tick(&mut self, waits: impl Fn(StreamKey) -> bool) -> bool {
        let due: Vec<StreamKey> = self.held.keys().filter(|k| !waits(**k)).copied().collect();
        for key in &due {
            if let Some(s) = self.held.remove(key) {
                self.set(*key, s);
            }
        }
        !due.is_empty()
    }

    /// Forgets the progress of each share `state` no longer publishes. True when the board
    /// changed.
    pub fn retain(&mut self, state: &RoomState) -> bool {
        let before = self.shown.len();
        self.shown.retain(|k, _| state.is_published(*k));
        self.held.retain(|k, _| state.is_published(*k));
        self.shown.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{MemberIdx, PeerAddr, PeerId, SourceId};
    use crate::room::{Intent, SourceInfo, SourceKind, apply, join, leave};

    fn p(at_ms: u32, length_ms: u32) -> Progress {
        Progress {
            at_ms,
            length_ms,
            paused: false,
        }
    }

    fn paused(at_ms: u32, length_ms: u32) -> Progress {
        Progress {
            paused: true,
            ..p(at_ms, length_ms)
        }
    }

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    #[test]
    fn a_progress_needs_a_length_of_a_day_at_most_and_a_position_inside_it() {
        assert_eq!(check(&p(0, 1)), Ok(()));
        assert_eq!(check(&p(1, 1)), Ok(()));
        assert_eq!(check(&p(MAX_LENGTH_MS, MAX_LENGTH_MS)), Ok(()));
        assert_eq!(check(&paused(0, 200_000)), Ok(()));
        assert!(check(&p(0, 0)).is_err(), "no length");
        assert!(check(&p(0, MAX_LENGTH_MS + 1)).is_err(), "over a day");
        assert!(check(&p(0, u32::MAX)).is_err());
        assert!(check(&p(2, 1)).is_err(), "past its end");
        assert!(check(&p(u32::MAX, MAX_LENGTH_MS)).is_err());
    }

    #[test]
    fn a_play_advances_to_its_end_and_holds_while_paused() {
        assert_eq!(p(1_000, 10_000).after(0), p(1_000, 10_000));
        assert_eq!(p(1_000, 10_000).after(2_500), p(3_500, 10_000));
        assert_eq!(p(1_000, 10_000).after(9_000), p(10_000, 10_000));
        assert_eq!(p(1_000, 10_000).after(60_000), p(10_000, 10_000));
        assert_eq!(p(1_000, 10_000).after(u64::MAX), p(10_000, 10_000));
        assert_eq!(
            p(MAX_LENGTH_MS - 1, MAX_LENGTH_MS).after(u64::MAX),
            p(MAX_LENGTH_MS, MAX_LENGTH_MS)
        );
        assert_eq!(paused(1_000, 10_000).after(5_000), paused(1_000, 10_000));
    }

    #[test]
    fn a_play_at_a_rate_takes_the_time_it_takes_at_that_rate() {
        assert_eq!(
            at_rate(60_000.0, 200_000.0, 1.0, false),
            Some(p(60_000, 200_000))
        );
        // Twice as fast: half the time; at half speed, twice.
        assert_eq!(
            at_rate(60_000.0, 200_000.0, 2.0, false),
            Some(p(30_000, 100_000))
        );
        assert_eq!(
            at_rate(60_000.0, 200_000.0, 0.5, true),
            Some(paused(120_000, 400_000))
        );
        // 125 %: to the nearest millisecond.
        assert_eq!(at_rate(1_000.0, 3_001.0, 1.25, false), Some(p(800, 2_401)));
        // A position before the start or past the end is taken to that end.
        assert_eq!(at_rate(-5.0, 1_000.0, 1.0, false), Some(p(0, 1_000)));
        assert_eq!(at_rate(1_500.0, 1_000.0, 1.0, false), Some(p(1_000, 1_000)));
        assert_eq!(
            at_rate(0.0, f64::from(MAX_LENGTH_MS), 1.0, false),
            Some(p(0, MAX_LENGTH_MS))
        );
        for (position, length, rate) in [
            (0.0, 0.0, 1.0),
            (0.0, -1.0, 1.0),
            (0.0, f64::NAN, 1.0),
            (0.0, f64::INFINITY, 1.0),
            (0.0, 1_000.0, 0.0),
            (0.0, 1_000.0, -1.0),
            (0.0, 1_000.0, f64::NAN),
            (0.0, 1_000.0, f64::INFINITY),
            (f64::NAN, 1_000.0, 1.0),
            (f64::NEG_INFINITY, 1_000.0, 1.0),
            // Under a millisecond, or over a day, at its rate.
            (0.0, 0.4, 1.0),
            (0.0, 1_000.0, 4_000.0),
            (0.0, f64::from(MAX_LENGTH_MS) + 1.0, 1.0),
            (0.0, f64::from(MAX_LENGTH_MS), 0.5),
        ] {
            assert_eq!(
                at_rate(position, length, rate, false),
                None,
                "{position} {length} {rate}"
            );
        }
        assert!(at_rate(0.0, 1_000.0, 1.0, false).is_some_and(|p| check(&p).is_ok()));
    }

    #[test]
    fn a_play_that_comes_goes_or_jumps_is_news() {
        let sent = Some(p(10_000, 200_000));
        assert!(!news(None, 5_000, None));
        assert!(news(None, 0, sent));
        assert!(news(sent, 0, None));
        assert!(!news(sent, 5_000, Some(p(15_000, 200_000))));
        assert!(news(sent, 5_000, Some(p(60_000, 200_000))));
    }

    #[test]
    fn a_read_jumps_on_a_pause_flip_a_new_length_or_drift_past_the_limit() {
        let sent = p(10_000, 200_000);
        // On course, give or take the drift.
        assert!(!jumped(&sent, 1_000, &p(15_000, 200_000), 6_000));
        assert!(!jumped(&sent, 1_000, &p(16_500, 200_000), 6_000));
        assert!(!jumped(&sent, 1_000, &p(13_500, 200_000), 6_000));
        // Seeked forward or back.
        assert!(jumped(&sent, 1_000, &p(16_501, 200_000), 6_000));
        assert!(jumped(&sent, 1_000, &p(13_499, 200_000), 6_000));
        assert!(jumped(&sent, 1_000, &p(0, 200_000), 6_000));
        // Paused, or played on.
        assert!(jumped(&sent, 1_000, &paused(15_000, 200_000), 6_000));
        assert!(jumped(
            &paused(10_000, 200_000),
            1_000,
            &p(10_000, 200_000),
            6_000
        ));
        assert!(!jumped(
            &paused(10_000, 200_000),
            1_000,
            &paused(10_000, 200_000),
            60_000
        ));
        // Another length: a new track, or a new speed.
        assert!(jumped(&sent, 1_000, &p(15_000, 199_999), 6_000));
        // At the end the play stays put.
        assert!(!jumped(
            &p(199_000, 200_000),
            0,
            &p(200_000, 200_000),
            30_000
        ));
        // A clock that ran back counts no time.
        assert!(!jumped(&sent, 9_000, &sent, 1_000));
    }

    #[test]
    fn a_progress_lands_at_once_unless_its_song_waits_and_then_lands_aged_with_it() {
        let mut b = Board::default();
        let k = key(1, 0);
        assert!(b.offer(k, Some(p(0, 200_000)), 1_000, false));
        // A seek a moment later shows at once.
        assert!(b.offer(k, Some(p(50_000, 200_000)), 1_500, false));
        assert_eq!(b.aged(2_000)[&k], p(50_500, 200_000));
        // The next song waits at the host, so its progress waits with it, and a newer one
        // replaces it.
        assert!(!b.offer(k, Some(p(0, 240_000)), 2_000, true));
        assert!(!b.offer(k, Some(p(400, 240_000)), 2_400, true));
        assert_eq!(b.aged(2_400)[&k], p(50_900, 200_000), "the old song's line");
        assert!(!b.tick(|_| true), "its song still waits");
        assert!(b.tick(|_| false));
        // It arrived at 2 400 and its song landed at 3 500, so it stands 1.1 s further on.
        assert_eq!(b.aged(3_500)[&k], p(1_500, 240_000));
        assert!(!b.tick(|_| false), "nothing left to apply");
        // The track ends and the next starts 300 ms later: both show at once.
        assert!(b.offer(k, None, 200_000, false));
        assert!(b.shown().is_empty());
        assert!(b.offer(k, Some(p(0, 1_000)), 200_300, false));
        assert_eq!(b.aged(200_300)[&k], p(0, 1_000));
        // A clear waits for its song like any change.
        assert!(!b.offer(k, None, 200_500, true));
        assert!(b.tick(|_| false));
        assert!(b.shown().is_empty());
    }

    #[test]
    fn a_progress_on_course_changes_nothing_and_drops_a_held_one() {
        let mut b = Board::default();
        let k = key(1, 0);
        assert!(b.offer(k, Some(p(0, 200_000)), 0, false));
        assert!(
            !b.offer(k, Some(p(1_000, 200_000)), 1_000, false),
            "on course"
        );
        assert_eq!(b.shown()[&k].at_ms, 0, "the first word stands");
        assert!(
            !b.offer(k, Some(p(60_000, 200_000)), 1_100, true),
            "a seek, held"
        );
        assert!(!b.offer(k, None, 1_200, true), "a clear, held in its place");
        assert!(
            !b.offer(k, Some(p(1_300, 200_000)), 1_300, true),
            "back on course"
        );
        assert!(!b.tick(|_| false), "the held clear was dropped");
        assert_eq!(b.aged(6_000)[&k], p(6_000, 200_000));
        assert!(!b.offer(key(1, 1), None, 0, false), "clearing nothing");
    }

    #[test]
    fn each_share_waits_for_its_own_song_and_the_queue_source_carries_progress() {
        let mut b = Board::default();
        assert!(b.offer(key(1, 0), Some(p(0, 1_000)), 0, false));
        assert!(b.offer(key(1, 1), Some(p(0, 1_000)), 1, false));
        assert!(b.offer(key(1, SourceId::QUEUE.0), Some(p(0, 1_000)), 2, false));
        assert!(b.offer(key(2, 0), Some(p(0, 1_000)), 3, false));
        assert_eq!(b.shown().len(), 4);
        assert!(!b.offer(key(1, 0), Some(p(0, 2_000)), 4, true));
        assert!(!b.offer(key(2, 0), Some(p(0, 2_000)), 4, true));
        assert!(b.tick(|k| k == key(1, 0)));
        assert_eq!(b.shown()[&key(2, 0)].progress, p(0, 2_000));
        assert_eq!(b.shown()[&key(1, 0)].progress, p(0, 1_000), "still waits");
    }

    #[test]
    fn a_clock_that_runs_backwards_counts_no_time() {
        let mut b = Board::default();
        let k = key(0, 0);
        assert!(b.offer(k, Some(p(0, 100_000)), 10_000, false));
        assert!(b.offer(k, Some(p(50_000, 100_000)), 5, false), "a seek");
        assert_eq!(b.aged(0)[&k], p(50_000, 100_000));
        assert!(b.offer(k, Some(p(0, 100_000)), u64::MAX - 1, false));
        assert_eq!(b.aged(u64::MAX)[&k], p(1, 100_000));
    }

    #[test]
    fn unpublished_shares_and_leavers_are_forgotten() {
        let mut s = RoomState::default();
        let ann = join(&mut s, PeerId([1; 32]), "ann".into(), PeerAddr::default()).unwrap();
        let bo = join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        for who in [ann, bo] {
            apply(&mut s, who, Intent::Publish(SourceId(0), info.clone()), 0).unwrap();
        }
        apply(
            &mut s,
            ann,
            Intent::Publish(SourceId::QUEUE, info.clone()),
            0,
        )
        .unwrap();
        let mut b = Board::default();
        assert!(b.offer(key(ann.0, 0), Some(p(0, 1_000)), 0, false));
        assert!(b.offer(key(ann.0, SourceId::QUEUE.0), Some(p(0, 1_000)), 0, false));
        assert!(b.offer(key(bo.0, 0), Some(p(0, 1_000)), 0, false));
        assert!(!b.offer(key(bo.0, 0), Some(paused(0, 1_000)), 1, true));
        assert!(!b.retain(&s), "all published");
        apply(&mut s, bo, Intent::Unpublish(SourceId(0)), 0).unwrap();
        assert!(b.retain(&s));
        assert_eq!(b.shown().len(), 2);
        assert!(!b.tick(|_| false), "the held progress went with its share");
        apply(&mut s, bo, Intent::Publish(SourceId(0), info), 0).unwrap();
        assert!(b.offer(key(bo.0, 0), Some(p(0, 1_000)), 1_000, false));
        leave(&mut s, bo);
        assert!(b.retain(&s));
        assert_eq!(b.shown().len(), 2);
    }
}

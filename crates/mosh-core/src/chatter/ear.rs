//! What an alien hears of the song on air: a passage that turns loud or quiet, and a beat that
//! runs fast or slow. Pure: the readings and the time come in as arguments.
//!
//! Every hold and window counts time with sound in it, so a rest or a silence in the song counts
//! for nothing and never reads as a quiet passage.

use std::collections::{HashSet, VecDeque};

use super::Cue;

/// A reading below this mean level is silence. It counts no time and breaks no hold.
pub const SILENT: f32 = 0.05;
/// The most time one reading counts, so a stall or a pause in the readings never counts more.
pub const GAP_MS: u64 = 1_000;
/// The shortest time between two bass onsets the beat count can show.
const ONSET_MS: u64 = 270;
/// Sound heard before any cue: a song says what it is before the alien judges it.
pub const SETTLE_MS: u64 = 20_000;
/// The time constant of the song's running level.
pub const RUNNING_MS: f32 = 30_000.0;
/// The time constant of the passage level.
pub const PASSAGE_MS: f32 = 3_000.0;
/// How far the passage sits from the running level to count as loud or quiet: 6 dB on the bars'
/// 40 dB scale.
pub const STEP: f32 = 0.15;
/// How long the passage holds that far from the running level, in sound.
pub const HOLD_MS: u64 = 4_000;
/// The window the onset rate is taken over, in sound.
pub const PACE_MS: u64 = 40_000;
/// The onset rate, per minute, from which the beat is fast.
pub const FAST_PER_MIN: u64 = 140;
/// The onset rate, per minute, up to which the beat is slow.
pub const SLOW_PER_MIN: u64 = 60;
/// The onsets a window needs to be a pace for slow: a beatless tone or talk is none.
pub const SLOW_LEAST: u64 = 6;

/// One reading of the stage as this member hears it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    /// The mean of the stage bars' seven band levels, 0 to 1 (each band maps -50 to -10 dB).
    pub level: f32,
    /// The count of bass onsets, which wraps from 255 to 0.
    pub beats: u8,
}

/// The mean of the readings, each weighted by the time it covers and fading over a time constant:
/// until that time has passed, close to the plain mean of every reading.
#[derive(Clone, Copy, Debug, Default)]
struct Mean {
    /// The readings, each times its weight.
    sum: f32,
    /// The weights: below 1 until the time constant has passed.
    weight: f32,
}

impl Mean {
    /// Adds `level`, heard for `dt_ms`, and gives the mean: `level` itself while no time counted.
    fn add(&mut self, level: f32, dt_ms: u64, tau_ms: f32) -> f32 {
        let kept = (-(dt_ms as f32) / tau_ms).exp();
        self.sum = self.sum * kept + level * (1.0 - kept);
        self.weight = self.weight * kept + (1.0 - kept);
        if self.weight > 0.0 {
            self.sum / self.weight
        } else {
            level
        }
    }
}

/// What an alien heard of the song on air. Reset for each song.
#[derive(Debug, Default)]
pub struct Ear {
    last_ms: Option<u64>,
    last_beats: Option<u8>,
    /// Time heard with sound.
    sound_ms: u64,
    /// The onsets heard, not wrapped.
    onsets: u32,
    /// The passage's level, over `PASSAGE_MS`.
    passage: Mean,
    /// The song's level: the passage's once the ear has heard `PASSAGE_MS` of sound, so no single
    /// reading stands for the song, then following over `RUNNING_MS`.
    running: Option<f32>,
    /// Sound time the passage has held above the running level by `STEP`.
    louder_ms: u64,
    /// Sound time the passage has held below it.
    softer_ms: u64,
    /// The sound time and onset count of the readings over the last `PACE_MS` of sound.
    paces: VecDeque<(u64, u32)>,
    said: HashSet<Cue>,
}

impl Ear {
    /// Hears `heard` at `now_ms`, and names the cue it completes, if any. Each cue comes once.
    pub fn hear(&mut self, heard: Heard, now_ms: u64) -> Option<Cue> {
        let dt = self
            .last_ms
            .map_or(0, |t| now_ms.saturating_sub(t).min(GAP_MS));
        let onsets = self.last_beats.map_or(0, |b| {
            let d = u32::from(heard.beats.wrapping_sub(b));
            let restarted = u64::from(d) > dt / ONSET_MS + 1;
            if restarted { 0 } else { d }
        });
        self.last_ms = Some(now_ms);
        self.last_beats = Some(heard.beats);
        if heard.level.is_nan() || heard.level < SILENT {
            return None;
        }
        self.sound_ms += dt;
        self.onsets = self.onsets.wrapping_add(onsets);

        let passage = self.passage.add(heard.level, dt, PASSAGE_MS);
        self.running = match self.running {
            Some(r) => Some(r + (heard.level - r) * (1.0 - (-(dt as f32) / RUNNING_MS).exp())),
            None => (self.sound_ms as f32 >= PASSAGE_MS).then_some(passage),
        };
        self.paces.push_back((self.sound_ms, self.onsets));
        while self
            .paces
            .get(1)
            .is_some_and(|&(t, _)| t + PACE_MS <= self.sound_ms)
        {
            self.paces.pop_front();
        }

        let hold = |ms: &mut u64, held: bool| {
            *ms = if held { *ms + dt } else { 0 };
            *ms >= HOLD_MS
        };
        let gap = self.running.map_or(0.0, |r| passage - r);
        let loud = hold(&mut self.louder_ms, gap >= STEP);
        let quiet = hold(&mut self.softer_ms, gap <= -STEP);
        if self.sound_ms < SETTLE_MS {
            return None;
        }
        let (span, count) = self.pace();
        let paced = span >= PACE_MS;
        let per_min = u64::from(count) * 60_000;
        let by_priority = [
            (Cue::Loud, loud),
            (Cue::Quiet, quiet),
            (Cue::Fast, paced && per_min >= FAST_PER_MIN * span),
            (
                Cue::Slow,
                paced && u64::from(count) >= SLOW_LEAST && per_min <= SLOW_PER_MIN * span,
            ),
        ];
        by_priority
            .into_iter()
            .find(|&(cue, due)| due && !self.said.contains(&cue))
            .map(|(cue, _)| {
                self.said.insert(cue);
                cue
            })
    }

    /// The sound time the pace window spans, and the onsets in it.
    fn pace(&self) -> (u64, u32) {
        match (self.paces.front(), self.paces.back()) {
            (Some(&(t0, o0)), Some(&(t1, o1))) => (t1 - t0, o1.wrapping_sub(o0)),
            _ => (0, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const STEP_MS: u64 = 250;

    /// A song heard every 250 ms of synthetic time, with the cues it gave and when.
    #[derive(Default)]
    struct Rig {
        ear: Ear,
        now: u64,
        beats: u8,
        owed: u64,
        cues: Vec<(u64, Cue)>,
    }

    impl Rig {
        /// Plays `secs` of the song at `level` with `per_min` onsets a minute.
        fn play(&mut self, secs: u64, level: f32, per_min: u64) -> &mut Self {
            for _ in 0..secs * 1000 / STEP_MS {
                self.owed += per_min * STEP_MS;
                while self.owed >= 60_000 {
                    self.owed -= 60_000;
                    self.beats = self.beats.wrapping_add(1);
                }
                self.now += STEP_MS;
                let heard = Heard {
                    level,
                    beats: self.beats,
                };
                if let Some(cue) = self.ear.hear(heard, self.now) {
                    self.cues.push((self.now, cue));
                }
            }
            self
        }

        /// Hears one reading of `level`, a quarter second.
        fn once(&mut self, level: f32) -> &mut Self {
            self.now += STEP_MS;
            let heard = Heard {
                level,
                beats: self.beats,
            };
            if let Some(cue) = self.ear.hear(heard, self.now) {
                self.cues.push((self.now, cue));
            }
            self
        }

        fn said(&self) -> Vec<Cue> {
            self.cues.iter().map(|&(_, c)| c).collect()
        }
    }

    #[test]
    fn a_steady_song_says_nothing_while_the_beat_count_wraps() {
        let mut rig = Rig::default();
        rig.play(600, 0.5, 100);
        assert_eq!(rig.said(), []);
    }

    #[test]
    fn a_louder_passage_after_the_settle_time_gives_loud_once() {
        let mut rig = Rig::default();
        rig.play(30, 0.4, 100);
        assert_eq!(rig.said(), []);
        rig.play(10, 0.7, 100);
        assert_eq!(rig.said(), [Cue::Loud]);
        let late = rig.cues[0].0 - 30_000;
        assert!(
            late <= PASSAGE_MS as u64 + HOLD_MS,
            "{late} ms after it turned loud"
        );
        rig.play(120, 0.7, 100);
        assert_eq!(rig.said(), [Cue::Loud], "once");
    }

    #[test]
    fn a_join_as_a_bar_falls_into_its_rest_hears_a_steady_song_then_its_hush() {
        let mut rig = Rig::default();
        rig.play(1, 0.0, 0).once(0.15).play(2, 0.0, 0);
        for _ in 0..4 {
            rig.play(8, 0.52, 100).play(2, 0.0, 0);
        }
        assert_eq!(rig.said(), [], "the song is steady");
        for _ in 0..3 {
            rig.play(8, 0.19, 100).play(2, 0.0, 0);
        }
        assert_eq!(rig.said(), [Cue::Quiet]);
    }

    #[test]
    fn a_softer_passage_gives_quiet_once() {
        let mut rig = Rig::default();
        rig.play(30, 0.7, 100).play(10, 0.4, 100);
        assert_eq!(rig.said(), [Cue::Quiet]);
        rig.play(120, 0.4, 100);
        assert_eq!(rig.said(), [Cue::Quiet], "once");
    }

    #[test]
    fn nothing_comes_before_the_settle_time_of_sound() {
        let mut rig = Rig::default();
        rig.play(5, 0.2, 100).play(10, 0.9, 240);
        assert!(rig.now < SETTLE_MS);
        assert_eq!(rig.said(), []);
        let mut rest = Rig::default();
        rest.play(10, 0.2, 240).play(60, 0.0, 0).play(9, 0.9, 240);
        assert_eq!(rest.said(), []);
    }

    #[test]
    fn rests_and_silence_count_no_time_and_never_read_as_quiet() {
        let mut rig = Rig::default();
        rig.play(30, 0.5, 100).play(120, 0.0, 0).play(60, 0.5, 100);
        assert_eq!(rig.said(), []);
        let mut held = Rig::default();
        held.play(30, 0.4, 100)
            .play(2, 0.8, 100)
            .play(30, 0.0, 0)
            .play(1, 0.8, 100);
        assert_eq!(held.said(), []);
        held.play(3, 0.8, 100);
        assert_eq!(held.said(), [Cue::Loud]);
    }

    #[test]
    fn a_hold_broken_partway_restarts() {
        let mut rig = Rig::default();
        rig.play(30, 0.5, 100)
            .play(3, 0.8, 100)
            .play(2, 0.5, 100)
            .play(3, 0.8, 100);
        assert_eq!(rig.said(), [], "two short holds are not one");
        rig.play(5, 0.8, 100);
        assert_eq!(rig.said(), [Cue::Loud]);
    }

    #[test]
    fn a_fast_beat_gives_fast_a_slow_one_slow_and_none_neither() {
        let said = |per_min| {
            let mut rig = Rig::default();
            rig.play(60, 0.5, per_min);
            rig.said()
        };
        assert_eq!(said(240), [Cue::Fast]);
        assert_eq!(said(30), [Cue::Slow]);
        assert_eq!(said(100), []);
        assert_eq!(said(0), [], "no beat is no pace");
        assert_eq!(said(3), [], "a handful of onsets is no pace");
    }

    #[test]
    fn a_pace_needs_its_whole_window_of_sound() {
        let mut rig = Rig::default();
        rig.play(39, 0.5, 30);
        assert_eq!(rig.said(), []);
        rig.play(2, 0.5, 30);
        assert_eq!(rig.said(), [Cue::Slow]);
    }

    #[test]
    fn a_passage_comes_before_a_pace() {
        let mut rig = Rig::default();
        rig.play(25, 0.7, 30).play(15, 0.4, 30);
        rig.play(10, 0.4, 30);
        assert_eq!(rig.said(), [Cue::Quiet, Cue::Slow]);
    }

    #[test]
    fn a_long_gap_between_readings_counts_at_most_the_gap() {
        let mut ear = Ear::default();
        let mut hear = |level, now| ear.hear(Heard { level, beats: 0 }, now);
        let first: Vec<_> = (0..10).filter_map(|i| hear(0.3, i * 3_600_000)).collect();
        let loud: Vec<_> = (10..15).filter_map(|i| hear(0.9, i * 3_600_000)).collect();
        assert_eq!((first, loud), (vec![], vec![]));
        let more: Vec<_> = (15..40).filter_map(|i| hear(0.9, i * 3_600_000)).collect();
        assert_eq!(more, [Cue::Loud]);
    }

    #[test]
    fn a_jump_in_the_beat_count_counts_no_onsets() {
        let mut rig = Rig::default();
        rig.play(30, 0.5, 100);
        rig.beats = rig.beats.wrapping_add(100);
        rig.play(40, 0.5, 100);
        assert_eq!(rig.said(), []);
    }

    proptest! {
        #[test]
        fn each_cue_comes_at_most_once_a_song(
            readings in prop::collection::vec((0.0f32..1.0, any::<u8>(), 0u64..3_000), 0..400),
        ) {
            let mut ear = Ear::default();
            let mut now = 0;
            let mut seen = HashSet::new();
            for (level, beats, step) in readings {
                now += step;
                if let Some(cue) = ear.hear(Heard { level, beats }, now) {
                    prop_assert!(seen.insert(cue), "{cue:?} came twice");
                }
            }
        }
    }
}

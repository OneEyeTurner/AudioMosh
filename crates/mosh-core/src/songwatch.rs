//! When the song on stage is over, or its player stalled, from what the stage shows: its song and
//! its progress. Round robin turns follow the song, and the host asks [`SongWatch`] every tick
//! what happened, then tells [`crate::turns`] with `Event::SongOver` or `Event::Stalled`. See
//! `docs/design/proposals/round-robin-turns/README.md`, "When a song is over".
//!
//! The watch keeps what it saw of the stage alone: the stage's key, the song, when it began, and
//! how long the player has been paused. A new stage, or no stage, starts it afresh (a new turn on
//! the same stage restarts the pause and the limit), and a song
//! that begins on a stage starts its clock when the watch first sees it. It counts a song once:
//! after a verdict for a song it says nothing more about that song, until another begins.
//!
//! Pure: time is `now_ms`, the host's monotonic clock, the same one that stamps each progress.

use crate::ids::{SourceId, StreamKey};
use crate::playing::Playing;
use crate::progress::{DRIFT_MS, Stamped, jumped};
use crate::turns::{Over, Phase, STALL_MS, Slot, Turns};

/// How long after a progress reaches its end the song counts as ended: the audio is still on its
/// way to the listeners.
pub const END_GRACE_MS: u64 = 250;
/// How long a share that names no song plays for one song to count.
pub const SILENT_SONG_MS: u64 = 4 * 60_000;
/// How far into a song a progress may stand and still be the start of a play: a player reports
/// its position coarsely, and the first read of a new play may come a moment late.
pub const START_MS: u32 = 3_000;

/// What the watch found on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The song on stage is over. The host counts it once.
    Over(Over),
    /// The stage's player has been paused for [`STALL_MS`]. Said once per pause.
    Stalled,
}

/// What the host knows of the stage right now.
#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    /// The share on stage.
    pub key: StreamKey,
    /// The stage's song, when its player names one.
    pub playing: Option<&'a Playing>,
    /// The stage's progress, with the host's `now_ms` when it arrived.
    pub progress: Option<Stamped>,
}

/// What the watch reads of the turn on stage.
#[derive(Debug, Clone, Copy)]
pub struct Turn<'a> {
    pub phase: &'a Phase,
    pub slot: Slot,
    /// The room's long-song limit.
    pub long_song_ms: u32,
}

impl<'a> From<&'a Turns> for Turn<'a> {
    fn from(t: &'a Turns) -> Self {
        Turn {
            phase: &t.phase,
            slot: t.rule.slot,
            long_song_ms: t.rule.long_song_ms,
        }
    }
}

/// The host's watch on the stage's song. Keeps nothing but the stage it watches.
#[derive(Debug, Default)]
pub struct SongWatch {
    stage: Option<Stage>,
}

#[derive(Debug)]
struct Stage {
    key: StreamKey,
    /// The turn the watch reads it for ([`Phase::since_ms`]). A member with two blocks in a row
    /// keeps the stage, so a new turn starts the pause and the limit afresh.
    turn: Option<u64>,
    song: Song,
    pause: Pause,
}

/// The song the stage plays, as the watch has seen it.
#[derive(Debug)]
struct Song {
    /// Title and artist, once the player has named them.
    named: Option<Named>,
    /// The progress that set the song's course, replaced when the play leaves it ([`jumped`]).
    play: Option<Stamped>,
    /// The host's `now_ms` when the watch saw this song begin.
    since_ms: u64,
    /// Said what became of this song already (it ended, or hit the long-song limit, or a silent
    /// song was counted in a turn that waits for it). It says no more until the song changes, or,
    /// for the limit, until another turn starts.
    counted: bool,
    /// `counted` is the long-song limit's.
    limited: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Named {
    title: String,
    artist: String,
}

impl Named {
    fn of(p: &Playing) -> Named {
        Named {
            title: p.title.clone(),
            artist: p.artist.clone(),
        }
    }
}

/// How long the stage's player has held still, as the watch saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    Running,
    /// Paused since this `now_ms`.
    Since(u64),
    /// Paused, and [`Verdict::Stalled`] said.
    Said,
}

/// What a read of the stage does to the song the watch holds.
enum Move {
    /// The same song plays on.
    Same,
    /// The stage went from showing a song to showing none, or back: another song, with no
    /// verdict for the one before.
    Fresh,
    /// Another song, or the same one started over.
    Next,
}

impl SongWatch {
    pub fn new() -> SongWatch {
        SongWatch::default()
    }

    /// Reads the stage at `now_ms` and says what became of it, if anything, once. Call it every
    /// tick with what the stage shows and the turn that plays on it, or `None` when nothing is on
    /// stage or the room plays no turns. With [`Phase::Idle`] it says nothing and forgets the
    /// stage.
    ///
    /// - A queued track (`SourceId::QUEUE`) never ends or skips here: the room counts it. It still
    ///   hits the long-song limit and stalls.
    /// - A song with progress ends [`END_GRACE_MS`] after its progress reaches the end. A change
    ///   of song before that is a skip.
    /// - A song with only a title ends when its title or artist changes.
    /// - A share with no song counts one every [`SILENT_SONG_MS`] with song slots, and ends at
    ///   once while a time-slot turn waits for the song ([`Phase::Finishing`]).
    /// - A song that has played `long_song_ms` gets [`Over::Limit`], in song slots and in time
    ///   slots whose cut is off. A share with no song has no song to limit.
    /// - A pause of [`STALL_MS`] gives [`Verdict::Stalled`].
    ///
    /// One verdict per call: a song's end first, then its limit, then the stall.
    pub fn watch(&mut self, stage: Option<(Seen<'_>, Turn<'_>)>, now_ms: u64) -> Option<Verdict> {
        let Some((seen, turn)) = stage.filter(|(_, turn)| !matches!(turn.phase, Phase::Idle))
        else {
            self.stage = None;
            return None;
        };
        let phase = turn.phase;
        if self.stage.as_ref().is_none_or(|s| s.key != seen.key) {
            self.stage = Some(Stage::begin(&seen, phase, now_ms));
        }
        let stage = self.stage.as_mut()?;
        if stage.turn != phase.since_ms() {
            stage.turn = phase.since_ms();
            stage.pause = Pause::Running;
            stage.song.unlimit();
        }
        stage.pause.track(paused(&seen), now_ms);
        let live = seen.key.source != SourceId::QUEUE;
        let over = stage
            .song
            .step(&seen, live, phase, &turn.slot, turn.long_song_ms, now_ms);
        over.map(Verdict::Over)
            .or_else(|| stage.pause.stalled(now_ms))
    }
}

impl Stage {
    fn begin(seen: &Seen<'_>, phase: &Phase, now_ms: u64) -> Stage {
        let mut pause = Pause::Running;
        pause.track(paused(seen), now_ms);
        Stage {
            key: seen.key,
            turn: phase.since_ms(),
            song: Song::begin(seen, now_ms),
            pause,
        }
    }
}

/// Whether the stage's player holds still, by its song or by its progress.
fn paused(seen: &Seen<'_>) -> bool {
    seen.playing.is_some_and(|p| p.paused) || seen.progress.is_some_and(|s| s.progress.paused)
}

impl Pause {
    fn track(&mut self, paused: bool, now_ms: u64) {
        *self = match (paused, *self) {
            (false, _) => Pause::Running,
            (true, Pause::Running) => Pause::Since(now_ms),
            (true, held) => held,
        };
    }

    fn stalled(&mut self, now_ms: u64) -> Option<Verdict> {
        match *self {
            Pause::Since(t) if now_ms.saturating_sub(t) >= STALL_MS => {
                *self = Pause::Said;
                Some(Verdict::Stalled)
            }
            _ => None,
        }
    }
}

/// When a progress reaches its end on the host's clock. `None` while paused short of it.
fn ends_at(s: &Stamped) -> Option<u64> {
    let left = u64::from(s.progress.length_ms.saturating_sub(s.progress.at_ms));
    if s.progress.paused && left > 0 {
        return None;
    }
    Some(s.at_ms.saturating_add(left))
}

impl Song {
    fn begin(seen: &Seen<'_>, now_ms: u64) -> Song {
        Song {
            named: seen.playing.map(Named::of),
            play: seen.progress,
            since_ms: now_ms,
            counted: false,
            limited: false,
        }
    }

    /// Another turn starts on the same song: the limit says again if the song is still over it.
    fn unlimit(&mut self) {
        if self.limited {
            self.limited = false;
            self.counted = false;
        }
    }

    /// A share that names no song and shows no progress.
    fn silent(&self) -> bool {
        self.named.is_none() && self.play.is_none()
    }

    /// What the stage shows now, against the song held.
    fn moved(&self, seen: &Seen<'_>) -> Move {
        if self.silent() != (seen.playing.is_none() && seen.progress.is_none()) {
            return Move::Fresh;
        }
        if let (Some(then), Some(now)) = (&self.named, seen.playing)
            && (then.title != now.title || then.artist != now.artist)
        {
            return Move::Next;
        }
        if let (Some(then), Some(now)) = (&self.play, &seen.progress)
            && jumped(&then.progress, then.at_ms, &now.progress, now.at_ms)
            && now.progress.at_ms <= START_MS
        {
            let length = u64::from(then.progress.length_ms);
            let before = u64::from(then.aged(now.at_ms).at_ms);
            // Another length at the start is another track. The same length is the same track
            // starting over only once the play reached its end; before that it is a seek.
            if now.progress.length_ms != then.progress.length_ms
                || before.saturating_add(DRIFT_MS) >= length
            {
                return Move::Next;
            }
        }
        Move::Same
    }

    /// How the song ended when another began at `now_ms`, if it is still to be counted.
    fn ended_as(&self, now_ms: u64) -> Option<Over> {
        if self.counted {
            return None;
        }
        Some(match self.play.as_ref() {
            None => Over::Ended,
            Some(play) => match ends_at(play) {
                Some(end) if now_ms.saturating_add(DRIFT_MS) >= end => Over::Ended,
                _ => Over::Skipped,
            },
        })
    }

    fn step(
        &mut self,
        seen: &Seen<'_>,
        live: bool,
        phase: &Phase,
        slot: &Slot,
        long_song_ms: u32,
        now_ms: u64,
    ) -> Option<Over> {
        match self.moved(seen) {
            Move::Same => self.follow(seen),
            Move::Fresh => *self = Song::begin(seen, now_ms),
            Move::Next => {
                let over = self.ended_as(now_ms);
                *self = Song::begin(seen, now_ms);
                return over.filter(|_| live);
            }
        }
        if self.silent() {
            return if live {
                self.silent_song(phase, slot, now_ms)
            } else {
                self.limit(slot, long_song_ms, now_ms)
            };
        }
        if let Some(end) = self.play.as_ref().and_then(ends_at)
            && !self.counted
            && now_ms >= end.saturating_add(END_GRACE_MS)
        {
            self.counted = true;
            return live.then_some(Over::Ended);
        }
        self.limit(slot, long_song_ms, now_ms)
    }

    /// The same song plays on: take what the stage shows now of it.
    fn follow(&mut self, seen: &Seen<'_>) {
        if self.named.is_none() {
            self.named = seen.playing.map(Named::of);
        }
        self.play = match (self.play, seen.progress) {
            (Some(then), Some(now))
                if !jumped(&then.progress, then.at_ms, &now.progress, now.at_ms) =>
            {
                Some(then)
            }
            (_, now) => now,
        };
    }

    fn limit(&mut self, slot: &Slot, long_song_ms: u32, now_ms: u64) -> Option<Over> {
        let applies = match slot {
            Slot::Song => true,
            Slot::Time { cut, .. } => !cut,
        };
        if !applies
            || self.counted
            || now_ms.saturating_sub(self.since_ms) < u64::from(long_song_ms)
        {
            return None;
        }
        self.counted = true;
        self.limited = true;
        Some(Over::Limit)
    }

    /// A share with no song: one song every [`SILENT_SONG_MS`] with song slots, and none with time
    /// slots until the turn waits for the song, which ends at once.
    fn silent_song(&mut self, phase: &Phase, slot: &Slot, now_ms: u64) -> Option<Over> {
        let elapsed = now_ms.saturating_sub(self.since_ms);
        if self.counted {
            if elapsed >= SILENT_SONG_MS {
                self.counted = false;
                self.since_ms = now_ms;
            }
            return None;
        }
        let finishing = matches!(phase, Phase::Finishing { .. });
        let every = matches!(slot, Slot::Song) && elapsed >= SILENT_SONG_MS;
        if !finishing && !every {
            return None;
        }
        self.since_ms = now_ms;
        self.counted = finishing;
        Some(Over::Ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::MemberIdx;
    use crate::progress::Progress;
    use proptest::prelude::*;

    const LONG: u32 = 10 * 60_000;
    const SONGS: Phase = Phase::Songs { since_ms: 0 };
    const TIMED: Phase = Phase::Timed {
        since_ms: 0,
        skipped: false,
    };
    const FINISHING: Phase = Phase::Finishing {
        since_ms: 0,
        skipped: false,
    };
    const TIME_CUT: Slot = Slot::Time {
        ms: 60_000,
        cut: true,
    };
    const TIME_FINISH: Slot = Slot::Time {
        ms: 60_000,
        cut: false,
    };

    /// `w` reads `seen` under `phase` and `slot`.
    fn run(
        w: &mut SongWatch,
        seen: Option<Seen<'_>>,
        phase: &Phase,
        slot: &Slot,
        long_song_ms: u32,
        now_ms: u64,
    ) -> Option<Verdict> {
        let turn = Turn {
            phase,
            slot: *slot,
            long_song_ms,
        };
        w.watch(seen.map(|s| (s, turn)), now_ms)
    }

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    fn share() -> StreamKey {
        key(1, 0)
    }

    fn queue() -> StreamKey {
        key(1, SourceId::QUEUE.0)
    }

    fn song(title: &str, artist: &str, paused: bool) -> Playing {
        Playing {
            title: title.into(),
            artist: artist.into(),
            art: None,
            paused,
        }
    }

    /// A progress at `at_ms` of `length_ms` that reached the host at `stamp_ms`.
    fn prog(at_ms: u32, length_ms: u32, stamp_ms: u64) -> Option<Stamped> {
        Some(Stamped {
            progress: Progress {
                at_ms,
                length_ms,
                paused: false,
            },
            at_ms: stamp_ms,
        })
    }

    fn paused_prog(at_ms: u32, length_ms: u32, stamp_ms: u64) -> Option<Stamped> {
        prog(at_ms, length_ms, stamp_ms).map(|mut s| {
            s.progress.paused = true;
            s
        })
    }

    fn seen<'a>(
        key: StreamKey,
        playing: Option<&'a Playing>,
        progress: Option<Stamped>,
    ) -> Option<Seen<'a>> {
        Some(Seen {
            key,
            playing,
            progress,
        })
    }

    fn over(o: Over) -> Option<Verdict> {
        Some(Verdict::Over(o))
    }

    fn songs(w: &mut SongWatch, s: Option<Seen<'_>>, now: u64) -> Option<Verdict> {
        run(w, s, &SONGS, &Slot::Song, LONG, now)
    }

    /// `Songs` of the turn that started at `since_ms`.
    fn turn(w: &mut SongWatch, s: Option<Seen<'_>>, since_ms: u64, now: u64) -> Option<Verdict> {
        run(w, s, &Phase::Songs { since_ms }, &Slot::Song, LONG, now)
    }

    #[test]
    fn a_member_with_two_blocks_in_a_row_stalls_in_each() {
        let mut w = SongWatch::new();
        let a = song("A", "x", true);
        let seen = || seen(share(), Some(&a), None);
        // The first block starts at 0, the second, the same member's, when the stall ends it.
        assert_eq!(turn(&mut w, seen(), 0, 0), None);
        assert_eq!(turn(&mut w, seen(), 0, 29_999), None);
        assert_eq!(turn(&mut w, seen(), 0, 30_000), Some(Verdict::Stalled));
        assert_eq!(turn(&mut w, seen(), 30_000, 30_000), None);
        assert_eq!(turn(&mut w, seen(), 30_000, 59_999), None);
        assert_eq!(turn(&mut w, seen(), 30_000, 60_000), Some(Verdict::Stalled));
        assert_eq!(turn(&mut w, seen(), 30_000, 90_000), None, "once per pause");
    }

    #[test]
    fn a_song_over_the_limit_ends_each_block_it_plays_in() {
        let mut w = SongWatch::new();
        let a = song("A", "x", false);
        let seen = || seen(share(), Some(&a), None);
        assert_eq!(turn(&mut w, seen(), 0, 0), None);
        assert_eq!(turn(&mut w, seen(), 0, u64::from(LONG)), over(Over::Limit));
        assert_eq!(turn(&mut w, seen(), 0, u64::from(LONG) + 250), None);
        // The same song goes on in the member's next block, past the limit already.
        let next = u64::from(LONG) + 500;
        assert_eq!(turn(&mut w, seen(), next, next), over(Over::Limit));
        assert_eq!(turn(&mut w, seen(), next, next + 250), None);
    }

    #[test]
    fn a_song_with_progress_ends_a_quarter_second_after_its_end_and_not_before() {
        let mut w = SongWatch::new();
        let a = song("A", "x", false);
        // 10 s in at t = 0, 100 s long: it ends at t = 90 000.
        let p = prog(10_000, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 90_000), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 90_249), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), p), 90_250),
            over(Over::Ended)
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), p), 90_300),
            None,
            "once"
        );
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 200_000), None);
    }

    #[test]
    fn a_progress_that_waits_at_the_end_still_ends_once() {
        let mut w = SongWatch::new();
        let a = song("A", "x", false);
        let p = prog(100_000, 100_000, 5_000);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 5_100), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), p), 5_250),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_pause_holds_the_end_back_and_playing_on_brings_it_forward() {
        let mut w = SongWatch::new();
        let a = song("A", "x", false);
        let held = paused_prog(10_000, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), held), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), held), 29_000), None);
        // Played on at 29 500, from 10 s: it ends at 29 500 + 90 000.
        let on = prog(10_000, 100_000, 29_500);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), on), 29_500), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), on), 119_749), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), on), 119_750),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_seek_moves_the_end_and_a_play_on_course_keeps_it() {
        let mut w = SongWatch::new();
        let a = song("A", "x", false);
        let p = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 0), None);
        // Seeked to 50 s at t = 10 000: it now ends at 60 000. Even back to the start of the
        // song, because the play had not reached its end.
        let seek = prog(50_000, 100_000, 10_000);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), seek), 10_000), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), seek), 60_249), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), seek), 60_250),
            over(Over::Ended)
        );
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 0), None);
        let to_start = prog(0, 100_000, 30_000);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), to_start), 30_000),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), to_start), 130_250),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_new_song_before_the_end_is_a_skip_at_that_moment() {
        let a = song("A", "x", false);
        let b = song("B", "x", false);
        // Its title changes.
        let mut w = SongWatch::new();
        let pa = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        let pb = prog(0, 80_000, 40_000);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), pb), 40_000),
            over(Over::Skipped)
        );
        // B is the song now: it ends at its own end, and A's end counts for nothing.
        assert_eq!(songs(&mut w, seen(share(), Some(&b), pb), 100_000), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&b), pb), 120_249), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), pb), 120_250),
            over(Over::Ended)
        );
        // Only its artist changes.
        let mut w = SongWatch::new();
        let a2 = song("A", "y", false);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a2), pa), 10_000),
            over(Over::Skipped)
        );
        // The player names no new title, but its progress starts a track of another length.
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        let next = prog(500, 90_000, 20_000);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), next), 20_000),
            over(Over::Skipped)
        );
    }

    #[test]
    fn a_new_song_in_the_last_moments_of_the_old_is_its_end_not_a_skip() {
        let a = song("A", "x", false);
        let b = song("B", "x", false);
        let pa = prog(0, 100_000, 0);
        let pb = prog(0, 80_000, 98_600);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), pb), 98_500),
            over(Over::Ended),
            "within the drift of the end"
        );
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), pb), 98_499),
            over(Over::Skipped)
        );
    }

    #[test]
    fn a_song_that_follows_one_already_counted_adds_no_verdict() {
        let a = song("A", "x", false);
        let b = song("B", "x", false);
        let mut w = SongWatch::new();
        let pa = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), pa), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), pa), 100_250),
            over(Over::Ended)
        );
        let pb = prog(0, 50_000, 100_500);
        assert_eq!(songs(&mut w, seen(share(), Some(&b), pb), 100_500), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&b), pb), 150_499), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), pb), 150_750),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_song_that_starts_over_in_a_repeat_counts_again() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let first = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), first), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), first), 100_250),
            over(Over::Ended)
        );
        // It starts over at 101 000 and ends again at 201 000 + 250.
        let again = prog(200, 100_000, 101_000);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), again), 101_000), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), again), 201_049), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), again), 201_050),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_repeat_seen_before_the_end_has_been_counted_ends_the_song_then() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let first = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), first), 0), None);
        let again = prog(0, 100_000, 100_100);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), again), 100_100),
            over(Over::Ended)
        );
        assert_eq!(songs(&mut w, seen(share(), Some(&a), again), 200_099), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), again), 200_350),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_song_with_only_a_title_ends_when_its_title_or_artist_changes() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 90_000), None);
        let paused = song("A", "x", true);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&paused), None), 91_000),
            None,
            "pausing is not a new song"
        );
        let b = song("B", "x", false);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), None), 92_000),
            over(Over::Ended)
        );
        assert_eq!(songs(&mut w, seen(share(), Some(&b), None), 93_000), None);
        let b2 = song("B", "y", false);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b2), None), 94_000),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_title_that_comes_late_or_goes_early_is_not_a_new_song() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = prog(0, 100_000, 0);
        // Progress first, title after.
        assert_eq!(songs(&mut w, seen(share(), None, p), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 1_000), None);
        // The title leaves, then the progress.
        assert_eq!(songs(&mut w, seen(share(), None, p), 2_000), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 3_000), None);
        let b = song("B", "x", false);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&b), None), 4_000),
            over(Over::Ended),
            "without progress a title change ends the song"
        );
    }

    #[test]
    fn a_share_with_no_song_counts_one_every_four_minutes_in_song_slots() {
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), None, None), 1_000), None);
        assert_eq!(songs(&mut w, seen(share(), None, None), 240_999), None);
        assert_eq!(
            songs(&mut w, seen(share(), None, None), 241_000),
            over(Over::Ended)
        );
        assert_eq!(songs(&mut w, seen(share(), None, None), 241_001), None);
        assert_eq!(songs(&mut w, seen(share(), None, None), 480_999), None);
        assert_eq!(
            songs(&mut w, seen(share(), None, None), 481_000),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_share_with_no_song_is_never_limited() {
        let mut w = SongWatch::new();
        // Every 4 minutes ends it first, and counting restarts: no verdict is a limit.
        for t in (0..=40 * 60_000).step_by(1_000) {
            let v = run(
                &mut w,
                seen(share(), None, None),
                &SONGS,
                &Slot::Song,
                5 * 60_000,
                t,
            );
            assert!(v.is_none() || v == over(Over::Ended), "{t}: {v:?}");
        }
        let mut w = SongWatch::new();
        for t in (0..=40 * 60_000).step_by(1_000) {
            assert_eq!(
                run(
                    &mut w,
                    seen(share(), None, None),
                    &TIMED,
                    &TIME_FINISH,
                    5 * 60_000,
                    t
                ),
                None
            );
        }
    }

    #[test]
    fn time_slots_never_count_silence_but_end_a_silent_stage_at_once_when_finishing() {
        for slot in [TIME_CUT, TIME_FINISH] {
            let mut w = SongWatch::new();
            for t in [0, 239_999, 240_000, 700_000, 3_000_000] {
                assert_eq!(
                    run(&mut w, seen(share(), None, None), &TIMED, &slot, LONG, t),
                    None,
                    "{slot:?} {t}"
                );
            }
            assert_eq!(
                run(
                    &mut w,
                    seen(share(), None, None),
                    &FINISHING,
                    &slot,
                    LONG,
                    3_000_100
                ),
                over(Over::Ended)
            );
            assert_eq!(
                run(
                    &mut w,
                    seen(share(), None, None),
                    &FINISHING,
                    &slot,
                    LONG,
                    3_000_350
                ),
                None,
                "once"
            );
            // A new stage that waits for its song when the time is up ends at once too.
            assert_eq!(
                run(
                    &mut w,
                    seen(key(2, 0), None, None),
                    &FINISHING,
                    &slot,
                    LONG,
                    3_000_400
                ),
                over(Over::Ended)
            );
        }
    }

    #[test]
    fn a_finishing_turn_waits_for_a_song_that_plays() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = prog(0, 100_000, 0);
        let go = |w: &mut SongWatch, t| {
            run(
                w,
                seen(share(), Some(&a), p),
                &FINISHING,
                &TIME_FINISH,
                LONG,
                t,
            )
        };
        assert_eq!(go(&mut w, 0), None);
        assert_eq!(go(&mut w, 100_249), None);
        assert_eq!(go(&mut w, 100_250), over(Over::Ended));
    }

    #[test]
    fn a_song_gets_the_limit_at_exactly_the_limit_in_song_slots() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = prog(0, 3_600_000, 0);
        let go = |w: &mut SongWatch, t| {
            run(
                w,
                seen(share(), Some(&a), p),
                &SONGS,
                &Slot::Song,
                300_000,
                t,
            )
        };
        assert_eq!(go(&mut w, 1_000), None);
        assert_eq!(go(&mut w, 300_999), None);
        assert_eq!(go(&mut w, 301_000), over(Over::Limit));
        assert_eq!(go(&mut w, 301_250), None, "once");
        assert_eq!(go(&mut w, 900_000), None);
    }

    #[test]
    fn a_title_only_song_gets_the_limit_too() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let go = |w: &mut SongWatch, t| {
            run(
                w,
                seen(share(), Some(&a), None),
                &SONGS,
                &Slot::Song,
                300_000,
                t,
            )
        };
        assert_eq!(go(&mut w, 0), None);
        assert_eq!(go(&mut w, 299_999), None);
        assert_eq!(go(&mut w, 300_000), over(Over::Limit));
    }

    #[test]
    fn time_slots_limit_a_song_only_while_the_cut_is_off() {
        let a = song("A", "x", false);
        let p = prog(0, 3_600_000, 0);
        for phase in [TIMED, FINISHING] {
            let mut w = SongWatch::new();
            let mut go =
                |slot: &Slot, t| run(&mut w, seen(share(), Some(&a), p), &phase, slot, 300_000, t);
            assert_eq!(go(&TIME_FINISH, 0), None);
            assert_eq!(go(&TIME_FINISH, 299_999), None);
            assert_eq!(go(&TIME_FINISH, 300_000), over(Over::Limit));
            let mut w = SongWatch::new();
            let mut go =
                |slot: &Slot, t| run(&mut w, seen(share(), Some(&a), p), &phase, slot, 300_000, t);
            assert_eq!(go(&TIME_CUT, 0), None);
            assert_eq!(
                go(&TIME_CUT, 300_000),
                None,
                "the cut ends it, not the limit"
            );
            assert_eq!(go(&TIME_CUT, 3_500_000), None);
        }
    }

    #[test]
    fn a_long_song_that_ends_or_changes_before_the_limit_starts_a_fresh_clock() {
        let a = song("A", "x", false);
        let b = song("B", "x", false);
        let mut w = SongWatch::new();
        let go = |w: &mut SongWatch, s, t| run(w, s, &SONGS, &Slot::Song, 300_000, t);
        let pa = prog(0, 3_600_000, 0);
        assert_eq!(go(&mut w, seen(share(), Some(&a), pa), 0), None);
        let pb = prog(0, 3_600_000, 200_000);
        assert_eq!(
            go(&mut w, seen(share(), Some(&b), pb), 200_000),
            over(Over::Skipped)
        );
        assert_eq!(go(&mut w, seen(share(), Some(&b), pb), 499_999), None);
        assert_eq!(
            go(&mut w, seen(share(), Some(&b), pb), 500_000),
            over(Over::Limit)
        );
    }

    #[test]
    fn a_song_that_ended_gets_no_limit_after() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = prog(0, 100_000, 0);
        let go = |w: &mut SongWatch, t| {
            run(
                w,
                seen(share(), Some(&a), p),
                &SONGS,
                &Slot::Song,
                300_000,
                t,
            )
        };
        assert_eq!(go(&mut w, 0), None);
        assert_eq!(go(&mut w, 100_250), over(Over::Ended));
        assert_eq!(go(&mut w, 400_000), None);
    }

    #[test]
    fn the_queue_is_counted_by_the_room_not_by_the_watch() {
        let mut w = SongWatch::new();
        let p = prog(0, 100_000, 0);
        assert_eq!(songs(&mut w, seen(queue(), None, p), 0), None);
        assert_eq!(
            songs(&mut w, seen(queue(), None, p), 100_250),
            None,
            "its end"
        );
        assert_eq!(songs(&mut w, seen(queue(), None, p), 150_000), None);
        // Its next track starts, mid-song: no skip.
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(queue(), None, p), 0), None);
        let next = prog(0, 80_000, 30_000);
        assert_eq!(songs(&mut w, seen(queue(), None, next), 30_000), None);
        // Nothing from a queue with no progress either, in any slot.
        for (phase, slot) in [
            (SONGS, Slot::Song),
            (FINISHING, TIME_FINISH),
            (TIMED, TIME_CUT),
        ] {
            let mut w = SongWatch::new();
            for t in [0, 240_000, 480_000] {
                assert_eq!(
                    run(
                        &mut w,
                        seen(queue(), None, None),
                        &phase,
                        &slot,
                        u32::MAX,
                        t
                    ),
                    None,
                    "{phase:?} {t}"
                );
            }
        }
    }

    #[test]
    fn a_queued_track_gets_the_limit_and_a_fresh_clock_for_each_track() {
        let go = |w: &mut SongWatch, p, t| {
            run(w, seen(queue(), None, p), &SONGS, &Slot::Song, 300_000, t)
        };
        let mut w = SongWatch::new();
        let long = prog(0, 3_600_000, 0);
        assert_eq!(go(&mut w, long, 0), None);
        assert_eq!(go(&mut w, long, 299_999), None);
        assert_eq!(go(&mut w, long, 300_000), over(Over::Limit));
        assert_eq!(go(&mut w, long, 301_000), None, "once");
        // The next track gets its own clock.
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, long, 0), None);
        let next = prog(0, 3_000_000, 200_000);
        assert_eq!(go(&mut w, next, 200_000), None);
        assert_eq!(go(&mut w, next, 499_999), None);
        assert_eq!(go(&mut w, next, 500_000), over(Over::Limit));
        // The limit is for time slots with the cut off only, as for a share.
        let mut w = SongWatch::new();
        assert_eq!(
            run(
                &mut w,
                seen(queue(), None, long),
                &TIMED,
                &TIME_CUT,
                300_000,
                0
            ),
            None
        );
        assert_eq!(
            run(
                &mut w,
                seen(queue(), None, long),
                &TIMED,
                &TIME_CUT,
                300_000,
                400_000
            ),
            None
        );
    }

    #[test]
    fn a_queued_track_that_starts_over_gets_a_fresh_clock() {
        let go = |w: &mut SongWatch, p, t| {
            run(w, seen(queue(), None, p), &SONGS, &Slot::Song, 300_000, t)
        };
        let mut w = SongWatch::new();
        let first = prog(0, 400_000, 0);
        assert_eq!(go(&mut w, first, 0), None);
        assert_eq!(go(&mut w, first, 300_000), over(Over::Limit));
        // It plays to its end at 400 000 and repeats: the limit counts from there.
        let again = prog(0, 400_000, 400_000);
        assert_eq!(go(&mut w, again, 400_000), None);
        assert_eq!(go(&mut w, again, 699_999), None);
        assert_eq!(go(&mut w, again, 700_000), over(Over::Limit));
    }

    #[test]
    fn a_pause_of_thirty_seconds_stalls_once_and_a_resume_starts_the_clock_over() {
        let a = song("A", "x", false);
        let held = song("A", "x", true);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&held), None), 1_000), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 30_999),
            None,
            "29.999 s"
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 31_000),
            Some(Verdict::Stalled)
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 31_250),
            None,
            "once"
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 90_000),
            None
        );
        // It plays on, then pauses again at 100 000: the new pause counts from there.
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 95_000), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 100_000),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 129_900),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 130_000),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_resume_just_before_thirty_seconds_says_nothing() {
        let a = song("A", "x", false);
        let held = song("A", "x", true);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&held), None), 0), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 29_900),
            None
        );
        assert_eq!(songs(&mut w, seen(share(), Some(&a), None), 29_950), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 30_000),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 59_949),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 59_950),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 60_000),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_paused_progress_stalls_as_a_paused_song_does() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = paused_prog(5_000, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 0), None);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 29_999), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), p), 30_000),
            Some(Verdict::Stalled)
        );
        // And the queue's.
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(queue(), None, p), 0), None);
        assert_eq!(songs(&mut w, seen(queue(), None, p), 29_999), None);
        assert_eq!(
            songs(&mut w, seen(queue(), None, p), 30_000),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_stage_first_seen_paused_counts_from_then() {
        let held = song("A", "x", true);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&held), None), 5_000), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 34_999),
            None
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&held), None), 35_000),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_song_over_comes_before_a_stall_and_the_stall_follows() {
        let held_b = song("B", "x", true);
        let mut w = SongWatch::new();
        assert_eq!(songs(&mut w, seen(share(), Some(&held_b), None), 0), None);
        // B is paused for 30 s while its title changes to C at the same moment.
        let c = song("C", "x", true);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&c), None), 30_000),
            over(Over::Ended)
        );
        assert_eq!(
            songs(&mut w, seen(share(), Some(&c), None), 30_250),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_new_stage_starts_every_clock_over() {
        let a = song("A", "x", false);
        let held = song("A", "x", true);
        let go = |w: &mut SongWatch, k, pl: &Playing, t| {
            run(w, seen(k, Some(pl), None), &SONGS, &Slot::Song, 300_000, t)
        };
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, share(), &held, 0), None);
        assert_eq!(go(&mut w, share(), &a, 1_000), None);
        // 299 s into the song on one stage, another takes over: its song starts now, with no
        // verdict for the one before.
        assert_eq!(go(&mut w, share(), &a, 299_000), None);
        assert_eq!(go(&mut w, key(2, 0), &a, 299_500), None);
        assert_eq!(go(&mut w, key(2, 0), &a, 599_499), None);
        assert_eq!(go(&mut w, key(2, 0), &a, 599_500), over(Over::Limit));
        // A pause is the new stage's own too.
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, share(), &held, 0), None);
        assert_eq!(go(&mut w, share(), &held, 29_000), None);
        assert_eq!(go(&mut w, key(2, 0), &held, 29_500), None);
        assert_eq!(go(&mut w, key(2, 0), &held, 58_000), None);
        assert_eq!(go(&mut w, key(2, 0), &held, 59_500), Some(Verdict::Stalled));
        // The same member's other source is another stage.
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, key(1, 0), &held, 0), None);
        assert_eq!(go(&mut w, key(1, 1), &held, 29_000), None);
        assert_eq!(go(&mut w, key(1, 1), &held, 30_000), None);
    }

    #[test]
    fn no_stage_and_an_idle_stage_say_nothing_and_are_forgotten() {
        let a = song("A", "x", true);
        let go = |w: &mut SongWatch, s: Option<Seen<'_>>, phase: &Phase, t| {
            run(w, s, phase, &Slot::Song, 300_000, t)
        };
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, seen(share(), Some(&a), None), &SONGS, 0), None);
        assert_eq!(go(&mut w, None, &SONGS, 20_000), None);
        // The pause clock started over with the stage that came back.
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 40_000),
            None
        );
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 69_999),
            None
        );
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 70_000),
            Some(Verdict::Stalled)
        );
        // Idle says nothing, even for a song past its limit and a pause past 30 s.
        let mut w = SongWatch::new();
        assert_eq!(go(&mut w, seen(share(), Some(&a), None), &SONGS, 0), None);
        let idle = Phase::Idle;
        for t in [30_000, 300_000, 900_000] {
            assert_eq!(go(&mut w, seen(share(), Some(&a), None), &idle, t), None);
        }
        // And the turn that follows starts its song then.
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 900_100),
            None
        );
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 929_999),
            None
        );
        assert_eq!(
            go(&mut w, seen(share(), Some(&a), None), &SONGS, 930_100),
            Some(Verdict::Stalled)
        );
    }

    #[test]
    fn a_song_that_starts_on_a_stage_at_its_end_is_over_there() {
        let a = song("A", "x", false);
        let mut w = SongWatch::new();
        let p = prog(100_000, 100_000, 0);
        assert_eq!(songs(&mut w, seen(share(), Some(&a), p), 100), None);
        assert_eq!(
            songs(&mut w, seen(share(), Some(&a), p), 250),
            over(Over::Ended)
        );
    }

    #[test]
    fn a_clock_that_stands_still_or_runs_back_stays_calm() {
        let a = song("A", "x", true);
        let mut w = SongWatch::new();
        let p = paused_prog(0, 100_000, 50_000);
        for t in [50_000, 50_000, 10, 0, 50_000, u64::MAX, 0, u64::MAX] {
            let _ = songs(&mut w, seen(share(), Some(&a), p), t);
        }
    }

    // The player of a stage as a harness plays it: a song with a length, a position that the host
    // learns by stamps only when the play changes course, as the progress board does.
    #[derive(Debug, Clone)]
    enum Act {
        Tick(u64),
        Seek(u32),
        Pause,
        Resume,
        /// A track with another title, and another length unless `None`.
        Next(Option<u32>),
        /// The song plays to its end, then starts over.
        Repeat,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Mode {
        /// Title and progress.
        Progress,
        /// Title only.
        Title,
        /// Nothing about the song.
        Silent,
    }

    fn arb_act() -> impl Strategy<Value = Act> {
        prop_oneof![
            8 => (0u64..30_000).prop_map(Act::Tick),
            2 => any::<u32>().prop_map(Act::Seek),
            2 => Just(Act::Pause),
            2 => Just(Act::Resume),
            2 => proptest::option::of(20_000u32..120_000).prop_map(Act::Next),
            1 => Just(Act::Repeat),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        /// The host counts a song once: between two `Over`s there is a song change, a repeat, or
        /// four minutes of silence, however the player is paused, seeked and ticked, and a
        /// pause stalls once however long it lasts.
        #[test]
        fn one_over_per_song_and_one_stall_per_pause(
            mode in prop_oneof![Just(Mode::Progress), Just(Mode::Title), Just(Mode::Silent)],
            on_queue in any::<bool>(),
            time_slots in any::<bool>(),
            cut in any::<bool>(),
            long in 20_000u32..200_000,
            acts in proptest::collection::vec(arb_act(), 1..250),
        ) {
            let k = if on_queue { queue() } else { share() };
            let mode = if on_queue && mode == Mode::Title { Mode::Progress } else { mode };
            let slot = if time_slots { Slot::Time { ms: 60_000, cut } } else { Slot::Song };
            let mut w = SongWatch::new();
            // The player.
            let mut now = 1_000_000u64;
            let mut title = 0u32;
            let mut length = 60_000u32;
            // Host clock when the play stood at 0, unless held.
            let mut origin = now;
            let mut held: Option<u32> = None;
            // The harness's own count of songs and pauses.
            let mut epoch = 0u32;
            let mut stalls = 0u32;
            let mut overs_in: std::collections::BTreeMap<u32, u32> = Default::default();
            let mut last_silent_over: Option<u64> = None;
            let position = |now: u64, origin: u64, held: Option<u32>, length: u32| -> u32 {
                match held {
                    Some(h) => h,
                    None => now.saturating_sub(origin).min(u64::from(length)) as u32,
                }
            };
            let restamp = |now: u64, origin: u64, held: Option<u32>, length: u32| Stamped {
                progress: Progress {
                    at_ms: position(now, origin, held, length),
                    length_ms: length,
                    paused: held.is_some(),
                },
                at_ms: now,
            };
            let mut stamp = Some(restamp(now, origin, held, length));
            let step = |w: &mut SongWatch, now: u64, title: u32, stamp: Option<Stamped>, held: bool, phase: Phase| {
                let playing = Playing { title: format!("t{title}"), artist: String::new(), art: None, paused: held };
                let s = match mode {
                    Mode::Progress => seen(k, Some(&playing), stamp),
                    Mode::Title => seen(k, Some(&playing), None),
                    Mode::Silent => seen(k, None, None),
                };
                run(w, s, &phase, &slot, long, now)
            };
            let phases = |now: u64| -> Phase {
                if !time_slots { SONGS }
                else if (now / 45_000) % 3 == 2 { FINISHING } else { TIMED }
            };
            let mut record = |v: Option<Verdict>, now: u64, epoch: u32, stalls: &mut u32| -> Result<(), TestCaseError> {
                match v {
                    Some(Verdict::Over(o)) => {
                        if on_queue {
                            prop_assert!(o == Over::Limit, "the room counts the queue: {o:?}");
                        }
                        if mode == Mode::Silent && !on_queue {
                            prop_assert!(o == Over::Ended, "{o:?}");
                            if let Some(t) = last_silent_over {
                                prop_assert!(now - t >= SILENT_SONG_MS, "silent songs {t} then {now}");
                            }
                            last_silent_over = Some(now);
                        } else {
                            let n = overs_in.entry(epoch).or_default();
                            *n += 1;
                            prop_assert!(*n == 1, "two verdicts for song {epoch}");
                        }
                    }
                    Some(Verdict::Stalled) => {
                        *stalls += 1;
                        prop_assert!(*stalls == 1, "a pause stalled twice");
                    }
                    None => {}
                }
                Ok(())
            };
            let v = step(&mut w, now, title, stamp, held.is_some(), phases(now));
            record(v, now, epoch, &mut stalls)?;
            for act in acts {
                let mut new_song = false;
                let mut changed = true;
                match act {
                    Act::Tick(dt) => { now += dt; changed = false; }
                    Act::Seek(to) => {
                        let at = position(now, origin, held, length);
                        // A seek is of a song still playing, not one at its end.
                        if u64::from(at) + 2 * DRIFT_MS < u64::from(length) {
                            let to = to % (length - 2 * DRIFT_MS as u32);
                            if held.is_some() { held = Some(to) } else { origin = now - u64::from(to) }
                        } else { changed = false; }
                    }
                    Act::Pause => {
                        if held.is_none() { held = Some(position(now, origin, held, length)); } else { changed = false; }
                    }
                    Act::Resume => {
                        if let Some(h) = held.take() { origin = now - u64::from(h); stalls = 0; } else { changed = false; }
                    }
                    Act::Next(len) => {
                        let len = len.filter(|l| *l != length && mode == Mode::Progress);
                        title += 1;
                        if let Some(l) = len { length = l; }
                        origin = now;
                        held = None;
                        stalls = 0;
                        new_song = true;
                    }
                    Act::Repeat => {
                        // Only a title-and-progress play that reached its end can start over.
                        let at = position(now, origin, held, length);
                        if mode == Mode::Progress && held.is_none() && at == length {
                            origin = now;
                            new_song = true;
                        } else { changed = false; }
                    }
                }
                // The harness gives the watch a new progress only when the play changed course.
                if changed { stamp = Some(restamp(now, origin, held, length)); }
                let v = step(&mut w, now, title, stamp, held.is_some(), phases(now));
                // A verdict on the call that shows the new song belongs to the one before.
                record(v, now, epoch, &mut stalls)?;
                if new_song { epoch += 1; }
            }
        }

        /// No input makes the watch panic: any stage, song, progress, slot, phase and clock, a
        /// clock that stands still or runs back, and progress that runs back or has no length.
        #[test]
        fn the_watch_survives_any_input(
            calls in proptest::collection::vec(
                (
                    proptest::option::of((0u8..3, any::<bool>())),
                    proptest::option::of((0u8..3, 0u8..2, any::<bool>())),
                    proptest::option::of((any::<u32>(), any::<u32>(), any::<bool>(), any::<u64>())),
                    0u8..5,
                    any::<u32>(),
                    prop_oneof![Just(0u64), any::<u64>(), 0u64..2_000_000],
                ),
                1..200,
            ),
        ) {
            let mut w = SongWatch::new();
            for (stage, playing, progress, phase, long, now) in calls {
                let playing = playing.map(|(t, a, paused)| song(&format!("t{t}"), &format!("a{a}"), paused));
                let progress = progress.map(|(at_ms, length_ms, paused, stamp)| Stamped {
                    progress: Progress { at_ms, length_ms, paused },
                    at_ms: stamp,
                });
                let k = stage.map(|(s, q)| if q { queue() } else { key(1, s) });
                let (phase, slot) = match phase {
                    0 => (Phase::Idle, Slot::Song),
                    1 => (SONGS, Slot::Song),
                    2 => (TIMED, TIME_CUT),
                    3 => (FINISHING, TIME_FINISH),
                    _ => (TIMED, TIME_FINISH),
                };
                let s = k.map(|key| Seen { key, playing: playing.as_ref(), progress });
                let _ = run(&mut w, s, &phase, &slot, long, now);
            }
        }
    }
}

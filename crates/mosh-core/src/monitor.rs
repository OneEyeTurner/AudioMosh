//! Hear it with the room: the sharer hears AudioMosh's own copy of its share, as late as its
//! friends do, and the shared player is silent at the sharer's speakers meanwhile.
//!
//! [`Monitor`] holds the one rule that makes it safe: the player is silenced only while the copy
//! reaches the output. It starts the copy first and silences second, and gives the player back
//! first and stops the copy second. A copy that misses what the capture delivers, or an output that
//! stops, gives the player back. A Discord screen share with audio keeps the copy off until it has
//! ended. A paused player delivers nothing, so its copy misses nothing and it stays silenced. No I/O:
//! the engine calls [`Monitor::step`] every few ms with what is so now and runs the action it
//! returns. How late the copy plays is [`crate::latency::extra_ms`].

use std::fmt;

/// A copy that has missed this much of what the capture delivered, on top of the buffer it may
/// fill, is dry. An output that took nothing for this long has stopped. Either way the player gets
/// its sound back.
pub const DRY_MS: u64 = 500;
/// The copy must have sounded for this long before the player is silenced, so the first of it has
/// left the speakers.
pub const SETTLE_MS: u64 = 250;
/// A copy that ran dry is tried again after this long, so one that keeps failing does not silence
/// and restore the player over and over.
pub const RETRY_MS: u64 = 2_000;
/// A copy that has not sounded this long after its start is reported. It is not given up: a paused
/// player sends nothing, and it still sounds when it plays.
pub const START_MS: u64 = 3_000;
/// A Discord screen share has ended once none was seen for this long. Discord makes its capture
/// nodes again as streams come and go, and a user who changes what it shares stops and starts it.
/// Each try plays the player and the copy together for a moment, so neither may cause one.
pub const DISCORD_GONE_MS: u64 = 5_000;

/// This member's own live share, as the room sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Share {
    /// None holds a seat.
    #[default]
    OffStage,
    /// One holds a seat, and it is not a share of an app.
    NotAnApp,
    /// A share of an app holds a seat. The number names this run of it: a share that stops and
    /// starts again is another.
    OnStage(u64),
}

/// Why a shared app cannot be silenced, or got its sound back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A Discord screen share with audio is on, and its viewers would hear the app and the copy.
    DiscordShare,
    /// The app named here does not let its sound move to another output.
    Fixed(String),
    Other(String),
}

impl From<&str> for Refusal {
    fn from(why: &str) -> Self {
        Refusal::Other(why.into())
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::DiscordShare => f.write_str("a Discord screen share with audio is on"),
            Refusal::Fixed(app) => write!(f, "{app} cannot be moved to another output"),
            Refusal::Other(why) => f.write_str(why),
        }
    }
}

/// The shared app at the sharer's speakers, as the share's capture last reported it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Player {
    #[default]
    Audible,
    Silenced,
    /// It is audible, and why: it could not be silenced, or the capture gave it back, as when a
    /// Discord screen share with audio starts.
    Refused(Refusal),
}

/// What is so now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inputs {
    pub wanted: bool,
    pub share: Share,
    /// The output plays sound at all.
    pub plays: bool,
    /// Blocks the output took so far, silent ones too. It counts from 0 again on a new output.
    pub rendered: u64,
    /// Blocks of the copy that the output took so far, as last read, and also while no copy should
    /// play: the count of a copy that just stopped may linger. It counts from 0 again on a new
    /// output and for each new copy.
    pub sounded: u64,
    /// How much of the share the capture delivered so far, in ms of audio. Digital silence counts:
    /// the copy plays it like any other sound, so a copy that stops then is broken all the same.
    pub delivered_ms: u64,
    /// How much the copy buffers before it sounds.
    pub fill_ms: u64,
    pub player: Player,
    /// A Discord screen share with audio is on, whatever was last asked of the player.
    pub discord_share: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Play the copy.
    Start,
    /// Silence the player at the sharer's speakers.
    Silence,
    /// Give the player its sound back.
    Restore,
    /// Stop the copy.
    Stop,
}

/// Why the sharer does not hear its share with the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    NotAnApp,
    NoOutput,
    /// The copy makes no sound.
    Dry,
    /// The player cannot be silenced, or the capture gave it back.
    Refused(Refusal),
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Blocked::NotAnApp => f.write_str("only for an app you share"),
            Blocked::NoOutput => f.write_str("AudioMosh plays no sound here"),
            Blocked::Dry => f.write_str("the delayed copy makes no sound"),
            Blocked::Refused(why) => why.fmt(f),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Status {
    /// Not wanted, no share of this member is on stage, or the copy is starting.
    #[default]
    Idle,
    /// The sharer hears its share this long after it is sent.
    On {
        heard_ms: u16,
        /// The nudge asks for earlier than the copy's buffer allows.
        at_floor: bool,
    },
    Blocked(Blocked),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Off,
    /// The copy plays or is about to, and the player is audible.
    Starting {
        since_ms: u64,
    },
    /// The player was told to be silent and has not answered.
    Silencing,
    On,
    /// The player was told to sound again and has not answered.
    Restoring,
}

#[derive(Debug, Default)]
pub struct Monitor {
    phase: Phase,
    /// The run of the share this is about.
    run: Option<u64>,
    blocked: Option<Blocked>,
    retry_at_ms: u64,
    sounded: u64,
    /// Since when this copy has sounded with no dry stretch. `None` until it first sounds.
    sound_from_ms: Option<u64>,
    /// When it last sounded, or started.
    sound_to_ms: u64,
    /// What the capture had delivered then.
    sound_to_delivered: u64,
    delivered: u64,
    rendered: u64,
    /// When the output last took a block.
    rendered_at_ms: u64,
    /// When a Discord screen share with audio was last seen.
    discord_at_ms: Option<u64>,
}

impl Monitor {
    pub fn status(&self, heard_ms: u16, at_floor: bool) -> Status {
        match (self.phase, &self.blocked) {
            (Phase::On, _) => Status::On { heard_ms, at_floor },
            (_, Some(why)) => Status::Blocked(why.clone()),
            (_, None) => Status::Idle,
        }
    }

    /// The next thing to do, if any. Run it, then call this again with what is so after it.
    pub fn step(&mut self, now: &Inputs, now_ms: u64) -> Option<Action> {
        self.count(now, now_ms);
        let plays = now.plays && now_ms - self.rendered_at_ms < DRY_MS;
        let run = match now.share {
            Share::OnStage(run) if now.wanted => Some(run),
            _ => None,
        };
        match self.phase {
            Phase::Off => {
                if run != self.run {
                    self.run = run;
                    self.blocked = None;
                    self.retry_at_ms = 0;
                }
                if run.is_none() {
                    let not_an_app = now.wanted && now.share == Share::NotAnApp;
                    self.blocked = not_an_app.then_some(Blocked::NotAnApp);
                    return None;
                }
                // Nothing tells when another refusal has cleared, and each try plays the player and
                // the copy together for a moment, so it stands until the switch or the share
                // changes.
                let discord = Blocked::Refused(Refusal::DiscordShare);
                if matches!(&self.blocked, Some(b @ Blocked::Refused(_)) if *b != discord) {
                    return None;
                }
                let on = |at| now_ms - at < DISCORD_GONE_MS;
                if self.discord_at_ms.is_some_and(on) {
                    self.blocked = Some(discord);
                    return None;
                }
                if !plays {
                    self.blocked = Some(Blocked::NoOutput);
                    return None;
                }
                if now_ms < self.retry_at_ms {
                    return None;
                }
                if self.blocked != Some(Blocked::Dry) {
                    self.blocked = None;
                }
                (self.sound_from_ms, self.sound_to_ms) = (None, now_ms);
                self.sound_to_delivered = now.delivered_ms;
                self.phase = Phase::Starting { since_ms: now_ms };
                Some(Action::Start)
            }
            Phase::Starting { since_ms } => {
                if run != self.run || !plays || now.discord_share {
                    self.phase = Phase::Off;
                    return Some(Action::Stop);
                }
                let settled = |from| self.sound_to_ms - from >= SETTLE_MS;
                if self.sound_from_ms.is_some_and(settled) && !self.quiet(now_ms) {
                    self.phase = Phase::Silencing;
                    return Some(Action::Silence);
                }
                if now_ms - since_ms >= START_MS {
                    self.blocked = Some(Blocked::Dry);
                }
                None
            }
            Phase::Silencing | Phase::On => {
                let why = if run != self.run {
                    None
                } else if !plays {
                    Some(Blocked::NoOutput)
                } else if now.discord_share {
                    Some(Blocked::Refused(Refusal::DiscordShare))
                } else if let Player::Refused(why) = &now.player {
                    Some(Blocked::Refused(why.clone()))
                } else if self.dry(now.fill_ms) {
                    self.retry_at_ms = now_ms + RETRY_MS;
                    Some(Blocked::Dry)
                } else if self.phase == Phase::On && now.player == Player::Audible {
                    // The share's capture ended, and the room has yet to hear of it.
                    None
                } else {
                    if now.player == Player::Silenced {
                        self.phase = Phase::On;
                        self.blocked = None;
                    }
                    return None;
                };
                self.blocked = why;
                self.phase = Phase::Restoring;
                Some(Action::Restore)
            }
            Phase::Restoring => {
                if now.player == Player::Silenced {
                    return None;
                }
                self.phase = Phase::Off;
                Some(Action::Stop)
            }
        }
    }

    fn count(&mut self, now: &Inputs, now_ms: u64) {
        // A lower count is a new output, which has as long to start.
        if now.rendered != self.rendered {
            self.rendered_at_ms = now_ms;
        }
        self.rendered = now.rendered;
        // The refusal can come from a share that is gone again by now.
        if now.discord_share || now.player == Player::Refused(Refusal::DiscordShare) {
            self.discord_at_ms = Some(now_ms);
        }
        self.delivered = now.delivered_ms;
        if now.sounded > self.sounded {
            if self.sound_from_ms.is_none() || self.quiet(now_ms) {
                self.sound_from_ms = Some(now_ms);
            }
            self.sound_to_ms = now_ms;
            self.sound_to_delivered = now.delivered_ms;
        } else if now.sounded < self.sounded {
            // Another copy, which has yet to sound for a while itself.
            self.sound_from_ms = None;
        }
        self.sounded = now.sounded;
    }

    fn quiet(&self, now_ms: u64) -> bool {
        now_ms - self.sound_to_ms >= DRY_MS
    }

    /// The copy missed [`DRY_MS`] of audio that it should have played. A copy that stopped fills its
    /// whole buffer before it sounds again, after a pause, an underrun and on a new output alike,
    /// and a broken one looks the same until then. So the worst case is a player that stays silent
    /// for `fill_ms` and [`DRY_MS`] of its own sound after the copy's last counted block, whatever
    /// happens in between. It reads what came and not the clock, so a paused player never makes the
    /// copy dry.
    fn dry(&self, fill_ms: u64) -> bool {
        self.delivered >= self.sound_to_delivered + fill_ms + DRY_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TICK: u64 = 20;

    /// The engine and the player around the machine: it runs each action, and the copy buffers
    /// `now.fill_ms` of what the player delivers before it sounds, again after each time it ran
    /// empty.
    struct World {
        monitor: Monitor,
        now: Inputs,
        ms: u64,
        copy: bool,
        /// What the copy holds, in ms.
        buffered: u64,
        sounding: bool,
        /// The player delivers sound. A paused one delivers nothing.
        playing: bool,
        /// The copy reaches the output.
        feeds: bool,
        /// The output takes blocks.
        renders: bool,
        /// The engine sees the copy's count this many ticks apart, as `Mixer::stats` is read.
        stats_every: u64,
        /// What the copy's player counts, from 0 for each new player.
        sounded: u64,
        /// When that player first sounded.
        first_sound: Option<u64>,
        /// Why the player cannot be silenced.
        refuses: Option<&'static str>,
        /// The player's capture answers.
        answers: bool,
        told_silent: bool,
        last_sound: u64,
        /// What the player delivered since then, in ms.
        missed: u64,
        last_render: u64,
        log: Vec<(u64, Action)>,
    }

    const FILL_MS: u64 = 300;

    impl World {
        /// An app share on stage and the switch on.
        fn on_stage() -> World {
            World {
                monitor: Monitor::default(),
                now: Inputs {
                    wanted: true,
                    share: Share::OnStage(1),
                    plays: true,
                    fill_ms: FILL_MS,
                    ..Inputs::default()
                },
                ms: 10_000,
                copy: false,
                buffered: 0,
                sounding: false,
                playing: true,
                feeds: true,
                renders: true,
                stats_every: 1,
                sounded: 0,
                first_sound: None,
                refuses: None,
                answers: true,
                told_silent: false,
                last_sound: 0,
                missed: 0,
                last_render: 0,
                log: vec![],
            }
        }

        /// The copy's player is gone, and the next one starts with an empty buffer.
        fn new_player(&mut self) {
            (self.sounding, self.buffered) = (false, 0);
            (self.sounded, self.first_sound) = (0, None);
        }

        /// A new output counts from 0, and has as long to start.
        fn new_output(&mut self) {
            (self.now.rendered, self.last_render) = (0, self.ms + TICK);
            self.new_player();
        }

        fn tick(&mut self) {
            self.ms += TICK;
            if self.playing {
                self.now.delivered_ms += TICK;
                self.missed += TICK;
                self.buffered += if self.copy { TICK } else { 0 };
            }
            let renders = self.renders && self.now.plays;
            if renders {
                self.now.rendered += 1;
                self.last_render = self.ms;
            }
            if renders && self.feeds {
                self.sounding |= self.copy && self.buffered >= self.now.fill_ms;
                self.sounding &= self.buffered >= TICK;
                if self.sounding {
                    self.buffered -= TICK;
                    self.sounded += 1;
                    self.first_sound.get_or_insert(self.ms);
                    (self.last_sound, self.missed) = (self.ms, 0);
                }
            }
            if (self.ms / TICK).is_multiple_of(self.stats_every) {
                self.now.sounded = self.sounded;
            }
            if self.answers {
                self.now.player = match (self.told_silent, self.refuses) {
                    (true, _) if self.now.discord_share => Player::Refused(Refusal::DiscordShare),
                    (true, Some(why)) => Player::Refused(why.into()),
                    (true, None) => Player::Silenced,
                    (false, _) => Player::Audible,
                };
            }
            let Some(action) = self.monitor.step(&self.now, self.ms) else {
                return;
            };
            self.log.push((self.ms, action));
            match action {
                Action::Start => self.copy = true,
                Action::Stop => {
                    assert!(!self.told_silent, "stopped the copy of a silent player");
                    self.copy = false;
                    self.new_player();
                }
                Action::Silence => {
                    assert_eq!(self.last_sound, self.ms, "silenced with no copy");
                    let first = self.first_sound.expect("sounded");
                    assert!(self.ms - first >= SETTLE_MS, "silenced too early");
                    self.told_silent = true;
                }
                Action::Restore => self.told_silent = false,
            }
        }

        fn run(&mut self, ms: u64) -> Vec<Action> {
            let from = self.log.len();
            for _ in 0..ms / TICK {
                self.tick();
            }
            self.log[from..].iter().map(|(_, a)| *a).collect()
        }

        fn status(&self) -> Status {
            self.monitor.status(320, false)
        }
    }

    /// On stage, switched on and silenced.
    fn on() -> World {
        let mut w = World::on_stage();
        assert_eq!(w.run(1_000), [Action::Start, Action::Silence]);
        assert_eq!(
            w.status(),
            Status::On {
                heard_ms: 320,
                at_floor: false
            }
        );
        w
    }

    #[test]
    fn the_player_goes_silent_once_the_copy_has_sounded_a_while() {
        let w = on();
        let after = w.log[1].0 - w.log[0].0;
        assert!((FILL_MS + SETTLE_MS..FILL_MS + SETTLE_MS + 2 * TICK).contains(&after));
    }

    #[test]
    fn switching_off_or_leaving_the_stage_restores_then_stops() {
        let changes: [fn(&mut Inputs); 4] = [
            |i| i.wanted = false,
            |i| i.share = Share::OffStage,
            |i| i.share = Share::NotAnApp,
            |i| (i.wanted, i.share) = (false, Share::OffStage),
        ];
        for change in changes {
            let mut w = on();
            change(&mut w.now);
            w.tick();
            assert_eq!(w.log[2], (w.ms, Action::Restore), "at once");
            assert_eq!(w.run(5_000), [Action::Stop]);
            let not_an_app = w.now.share == Share::NotAnApp;
            let want = if not_an_app {
                Status::Blocked(Blocked::NotAnApp)
            } else {
                Status::Idle
            };
            assert_eq!(w.status(), want);
            // And back.
            (w.now.wanted, w.now.share) = (true, Share::OnStage(1));
            assert_eq!(w.run(1_000), [Action::Start, Action::Silence]);
            assert!(matches!(w.status(), Status::On { .. }));
        }
    }

    #[test]
    fn switching_off_before_the_copy_sounds_never_touches_the_player() {
        let mut w = World::on_stage();
        assert_eq!(w.run(200), [Action::Start]);
        assert_eq!(w.status(), Status::Idle);
        w.now.wanted = false;
        assert_eq!(w.run(1_000), [Action::Stop]);
    }

    #[test]
    fn a_copy_that_runs_dry_gives_the_player_back_and_is_tried_again() {
        let mut w = on();
        w.feeds = false;
        let (dry_from, n) = (w.last_sound, w.log.len());
        assert_eq!(
            w.run(FILL_MS + DRY_MS + 3 * TICK),
            [Action::Restore, Action::Stop],
            "{:?}",
            w.log
        );
        assert_eq!(w.log[n].0 - dry_from, FILL_MS + DRY_MS);
        assert_eq!(w.status(), Status::Blocked(Blocked::Dry));
        // It stays dry: the copy waits, and the player is left alone.
        assert_eq!(w.run(30_000), [Action::Start]);
        assert!(w.log[n + 2].0 - w.log[n].0 >= RETRY_MS);
        assert_eq!(w.status(), Status::Blocked(Blocked::Dry));
        w.feeds = true;
        assert_eq!(w.run(1_000), [Action::Silence]);
        assert!(matches!(w.status(), Status::On { .. }));
    }

    #[test]
    fn a_short_gap_in_the_copy_leaves_the_player_silent() {
        let mut w = on();
        w.feeds = false;
        assert_eq!(w.run(DRY_MS - 2 * TICK), []);
        w.feeds = true;
        assert_eq!(w.run(5_000), []);
    }

    #[test]
    fn a_paused_player_stays_silent_until_its_copy_sounds_again() {
        // The longest buffer takes longer than `DRY_MS` to fill again.
        for fill_ms in [200, FILL_MS, 1_100] {
            for pause_ms in [120, 480, 520, 1_200, 60_000] {
                let mut w = World::on_stage();
                w.now.fill_ms = fill_ms;
                assert_eq!(w.run(5_000), [Action::Start, Action::Silence]);
                w.playing = false;
                assert_eq!(w.run(pause_ms), [], "{fill_ms} ms, {pause_ms} ms");
                assert!(matches!(w.status(), Status::On { .. }));
                w.playing = true;
                assert_eq!(w.run(5_000), [], "{fill_ms} ms, {pause_ms} ms");
                assert_eq!(w.last_sound, w.ms, "the copy did not come back");
            }
        }
    }

    #[test]
    fn a_copy_that_breaks_during_a_pause_restores_after_the_player_resumes() {
        let mut w = on();
        w.playing = false;
        w.run(5_000);
        w.feeds = false;
        assert_eq!(w.run(5_000), []);
        w.playing = true;
        assert_eq!(w.run(FILL_MS + DRY_MS - TICK), []);
        assert_eq!(w.run(3 * TICK), [Action::Restore, Action::Stop]);
        // A player that stutters is not refilling for ever.
        let mut w = on();
        w.feeds = false;
        for _ in 0..5 {
            w.playing = true;
            w.run(200);
            w.playing = false;
            w.run(1_000);
        }
        assert_eq!(w.log[2].1, Action::Restore);
    }

    #[test]
    fn an_output_that_stops_restores_a_paused_player() {
        for playing in [false, true] {
            let mut w = on();
            w.playing = playing;
            w.run(2_000);
            w.renders = false;
            let (stopped, n) = (w.last_render, w.log.len());
            assert_eq!(w.run(5_000), [Action::Restore, Action::Stop]);
            assert_eq!(w.log[n].0 - stopped, DRY_MS);
            assert_eq!(w.status(), Status::Blocked(Blocked::NoOutput));
            // It runs again, and the copy takes over once the player plays.
            (w.renders, w.playing) = (true, true);
            assert_eq!(w.run(2_000), [Action::Start, Action::Silence]);
        }
    }

    #[test]
    fn a_copy_that_never_sounds_is_reported_and_the_player_stays_audible() {
        let mut w = World::on_stage();
        w.feeds = false;
        assert_eq!(w.run(START_MS - 2 * TICK), [Action::Start]);
        assert_eq!(w.status(), Status::Idle);
        assert_eq!(w.run(START_MS), []);
        assert_eq!(w.status(), Status::Blocked(Blocked::Dry));
    }

    #[test]
    fn an_output_that_plays_nothing_restores_at_once() {
        let mut w = on();
        w.now.plays = false;
        w.tick();
        assert_eq!(w.log.last(), Some(&(w.ms, Action::Restore)));
        assert_eq!(w.run(5_000), [Action::Stop]);
        assert_eq!(w.status(), Status::Blocked(Blocked::NoOutput));
        w.now.plays = true;
        w.new_output();
        assert_eq!(w.run(1_000), [Action::Start, Action::Silence]);
    }

    #[test]
    fn a_copy_that_must_fill_its_whole_buffer_again_keeps_the_player_silent() {
        // An underrun with no gap in the capture, and a new output.
        let empties: [fn(&mut World); 2] =
            [|w| (w.sounding, w.buffered) = (false, 0), World::new_output];
        for fill_ms in [200, FILL_MS, 460, 520, 700, 1_100] {
            for empty in empties {
                let mut w = World::on_stage();
                (w.now.fill_ms, w.stats_every) = (fill_ms, 5);
                assert_eq!(w.run(5_000), [Action::Start, Action::Silence]);
                empty(&mut w);
                assert_eq!(w.run(5_000), [], "{fill_ms} ms");
                assert_eq!(w.last_sound, w.ms, "the copy did not come back");
                // One that breaks while it fills has no longer than that.
                empty(&mut w);
                let last = w.last_sound;
                w.run(fill_ms / 2);
                empty(&mut w);
                w.feeds = false;
                w.run(5_000);
                let back = w.log[2];
                assert_eq!(back.1, Action::Restore);
                // The count is read every 100 ms.
                let late = back.0 - last - fill_ms - DRY_MS;
                assert!(late <= 100, "{fill_ms} ms: {late} ms late");
            }
        }
    }

    #[test]
    fn a_copy_that_stops_and_starts_again_settles_again() {
        let mut m = Monitor::default();
        let mut now = World::on_stage().now;
        let mut ms = 10_000;
        let mut step = |sounded| {
            (now.sounded, now.rendered) = (sounded, now.rendered + 1);
            now.delivered_ms += TICK;
            ms += TICK;
            m.step(&now, ms)
        };
        assert_eq!(step(100), Some(Action::Start));
        assert_eq!(step(105), None, "the old copy's last blocks");
        // The new copy first sounds at n = 2.
        let silenced = (0..50).find(|n| step(n / 2) == Some(Action::Silence));
        assert!(silenced.is_some_and(|n| (n - 2) * TICK >= SETTLE_MS));
    }

    #[test]
    fn a_refusal_stops_the_copy_until_the_switch_or_the_share_changes() {
        let refused = Status::Blocked(Blocked::Refused("it cannot be moved".into()));
        let changes: [fn(&mut Inputs); 3] = [
            |i| i.wanted = false,
            |i| i.share = Share::OffStage,
            |i| i.share = Share::OnStage(2),
        ];
        for change in changes {
            let mut w = World::on_stage();
            w.refuses = Some("it cannot be moved");
            let want = [
                Action::Start,
                Action::Silence,
                Action::Restore,
                Action::Stop,
            ];
            assert_eq!(w.run(30_000), want, "one try");
            assert_eq!(w.status(), refused);
            // An output that stops for a while, or a Discord share, does not make it try again.
            w.renders = false;
            assert_eq!(w.run(2_000), []);
            w.renders = true;
            w.now.discord_share = true;
            assert_eq!(w.run(2_000), []);
            w.now.discord_share = false;
            assert_eq!(w.run(30_000), []);
            assert_eq!(w.status(), refused);
            w.refuses = None;
            change(&mut w.now);
            w.run(100);
            (w.now.wanted, w.now.share) = (true, Share::OnStage(2));
            w.run(1_000);
            assert!(matches!(w.status(), Status::On { .. }));
        }
        // The capture gives the player back while it is silent.
        let mut w = on();
        w.refuses = Some("it cannot be moved");
        assert_eq!(w.run(5_000), [Action::Restore, Action::Stop]);
        assert_eq!(w.status(), refused);
        // Of the typed reasons, only Discord's clears by itself.
        let mut w = on();
        let fixed = Refusal::Fixed("mpv".into());
        (w.now.player, w.answers) = (Player::Refused(fixed.clone()), false);
        w.tick();
        w.answers = true;
        assert_eq!(w.run(30_000), [Action::Stop]);
        assert_eq!(w.status(), Status::Blocked(Blocked::Refused(fixed)));
    }

    fn discord() -> Status {
        Status::Blocked(Blocked::Refused(Refusal::DiscordShare))
    }

    #[test]
    fn nothing_is_tried_while_a_discord_share_is_on() {
        let mut w = World::on_stage();
        w.now.discord_share = true;
        assert_eq!(w.run(60_000), []);
        assert_eq!(w.status(), discord());
        // It comes on before the copy sounds.
        let mut w = World::on_stage();
        assert_eq!(w.run(200), [Action::Start]);
        w.now.discord_share = true;
        assert_eq!(w.run(60_000), [Action::Stop]);
        assert_eq!(w.status(), discord());
    }

    #[test]
    fn the_copy_comes_back_once_a_discord_share_has_ended() {
        let mut w = on();
        w.now.discord_share = true;
        w.tick();
        assert_eq!(w.log[2], (w.ms, Action::Restore), "at once");
        assert_eq!(w.run(30_000), [Action::Stop]);
        assert_eq!(w.status(), discord());
        w.now.discord_share = false;
        let (last_seen, n) = (w.ms, w.log.len());
        assert_eq!(w.run(DISCORD_GONE_MS - TICK), []);
        assert_eq!(w.status(), discord());
        assert_eq!(w.run(60_000), [Action::Start, Action::Silence], "once");
        assert_eq!(w.log[n].0 - last_seen, DISCORD_GONE_MS);
        // As at switch-on.
        assert_eq!(w.log[n + 1].0 - w.log[n].0, w.log[1].0 - w.log[0].0);
        assert!(matches!(w.status(), Status::On { .. }));
    }

    #[test]
    fn a_discord_share_that_flickers_starts_nothing() {
        let mut w = on();
        w.now.discord_share = true;
        assert_eq!(w.run(1_000), [Action::Restore, Action::Stop]);
        for _ in 0..20 {
            w.now.discord_share = false;
            assert_eq!(w.run(DISCORD_GONE_MS - TICK), []);
            // One step sees it.
            w.now.discord_share = true;
            assert_eq!(w.run(TICK), []);
            assert_eq!(w.status(), discord());
        }
        w.now.discord_share = false;
        assert_eq!(w.run(60_000), [Action::Start, Action::Silence]);
    }

    #[test]
    fn a_refusal_for_a_discord_share_already_gone_waits_as_long() {
        let mut w = on();
        (w.now.player, w.answers) = (Player::Refused(Refusal::DiscordShare), false);
        w.tick();
        let refused = w.ms;
        assert_eq!(w.log[2], (refused, Action::Restore));
        w.answers = true;
        assert_eq!(w.run(DISCORD_GONE_MS - TICK), [Action::Stop]);
        assert_eq!(w.status(), discord());
        assert_eq!(w.run(5_000), [Action::Start, Action::Silence]);
        assert_eq!(w.log[4].0 - refused, DISCORD_GONE_MS);
    }

    #[test]
    fn the_copy_plays_on_until_the_player_is_back() {
        let mut w = on();
        (w.now.wanted, w.answers) = (false, false);
        assert_eq!(w.run(5_000), [Action::Restore]);
        w.answers = true;
        assert_eq!(w.run(100), [Action::Stop]);
    }

    #[test]
    fn a_share_that_starts_again_starts_over() {
        let mut w = on();
        w.now.share = Share::OnStage(2);
        let over = [
            Action::Restore,
            Action::Stop,
            Action::Start,
            Action::Silence,
        ];
        assert_eq!(w.run(1_000), over);
        // The capture ended before the room heard of it.
        let mut w = on();
        w.told_silent = false;
        assert_eq!(w.run(1_000), over);
    }

    proptest! {
        /// Whatever happens, the player is silent only while the output runs, the share is on stage
        /// and the switch on, no Discord share is, and the copy misses at most one buffer and
        /// `DRY_MS` of it. No copy starts until a Discord share has been gone for a while.
        #[test]
        fn the_player_is_silent_only_while_the_copy_plays_what_comes(
            events in prop::collection::vec((0u8..11, 1u64..60), 1..80),
        ) {
            let mut w = World::on_stage();
            let mut discord_at = 0;
            for (event, ticks) in events {
                match event {
                    0 => w.now.wanted = !w.now.wanted,
                    1 => w.now.share = Share::OffStage,
                    2 => w.now.share = Share::OnStage(ticks % 3),
                    3 => w.feeds = !w.feeds,
                    4 => w.now.plays = !w.now.plays,
                    5 => w.refuses = w.refuses.is_none().then_some("no"),
                    6 => w.new_output(),
                    7 => w.playing = !w.playing,
                    8 => w.renders = !w.renders,
                    9 => w.now.discord_share = !w.now.discord_share,
                    _ => {}
                }
                // Long enough for a Discord share to be gone at times.
                for _ in 0..if event == 10 { ticks * 6 } else { ticks } {
                    let n = w.log.len();
                    w.tick();
                    if w.now.discord_share {
                        discord_at = w.ms;
                    }
                    if w.log[n..].iter().any(|(_, a)| *a == Action::Start) {
                        prop_assert!(w.ms - discord_at >= DISCORD_GONE_MS, "{:?}", w.log);
                    }
                    if w.told_silent {
                        prop_assert!(!w.now.discord_share, "{:?}", w.log);
                        prop_assert!(w.missed < FILL_MS + DRY_MS, "{:?}", w.log);
                        prop_assert!(w.ms - w.last_render < DRY_MS, "{:?}", w.log);
                        prop_assert!(w.now.wanted && w.now.plays);
                        prop_assert!(matches!(w.now.share, Share::OnStage(_)));
                    }
                }
            }
        }

        /// Nothing is broken, so however the player pauses it is silenced once.
        #[test]
        fn pauses_alone_never_restore(
            fill_ms in 10u64..55,
            pauses in prop::collection::vec((6u64..90, 1u64..90), 1..30),
        ) {
            let mut w = World::on_stage();
            (w.now.fill_ms, w.stats_every) = (fill_ms * TICK, 5);
            w.run(3_000);
            for (pause, play) in pauses {
                for (playing, ticks) in [(false, pause), (true, play)] {
                    w.playing = playing;
                    w.run(ticks * TICK);
                }
            }
            prop_assert_eq!(w.log.len(), 2, "{:?}", w.log);
        }
    }
}

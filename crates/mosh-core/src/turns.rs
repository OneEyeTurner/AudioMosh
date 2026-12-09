//! Round robin turns that follow the song: the host builds a sequence of member blocks, each block
//! plays a number of slots (songs, or stretches of time), and each slot gets a mark as it plays.
//! See `docs/design/proposals/round-robin-turns/README.md`.
//!
//! [`Turns`] is a small state machine. The room feeds it [`Event`]s through [`Turns::step`], with
//! the members in the room and who is ready ([`Roster`]), and reads who is on stage and when the
//! turn must end. The room decides that a song is over (it sends [`Event::SongOver`]); this module
//! decides what that means for the turn, the marks and who goes next.
//!
//! The module is pure: time is `now_ms`, and the random value for Shuffle is the host's `seed`.
//! Every type that can travel in a frame is checked with [`Turns::check`] and [`TurnRule::check`]
//! before a peer's value is trusted.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::MemberIdx;
use crate::wire::{MAX_TURN_MS, MIN_TURN_MS};

/// Slots in a sequence and in a round.
pub const MAX_SEQUENCE_SLOTS: usize = 64;
/// Slots in one block, and the most a preset's `each` can be.
pub const MAX_BLOCK_SLOTS: u8 = 9;
/// Rounds kept before the one on stage, for the sequencer.
pub const MAX_PAST_ROUNDS: usize = 3;
/// How long the stage's player stays paused before the turn passes. The room watches the player
/// and sends [`Event::Stalled`]; the rule's constant lives here.
pub const STALL_MS: u64 = 30_000;
/// The shortest "A long song ends after" setting.
pub const MIN_LONG_SONG_MS: u32 = 5 * 60_000;
/// The longest "A long song ends after" setting.
pub const MAX_LONG_SONG_MS: u32 = 30 * 60_000;
/// The default "A long song ends after" setting.
pub const DEFAULT_LONG_SONG_MS: u32 = 10 * 60_000;
/// The highest round number a peer's turns may hold. A host never gets there; a hostile one
/// would otherwise overflow the next round's number.
pub const MAX_ROUND: u32 = 1 << 31;
/// The longest a turn can have run when the host sends it: 9 slots of 60 minutes and the long-song
/// limit after the last, rounded up.
pub const MAX_RAN_MS: u32 = 10 * 60 * 60_000;

/// The room as turns need it: every member in the room in join order, and whether each is ready
/// (a queued song or a live share, and not away).
pub type Roster = [(MemberIdx, bool)];

/// One member's tile in the sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub member: MemberIdx,
    /// 1 to [`MAX_BLOCK_SLOTS`].
    pub slots: u8,
}

/// A way to fill the row from the members in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    /// Each member once, in join order: A B C.
    InTurn,
    /// Join order, then the same reversed: A B C C B A.
    Snake,
}

/// The row of blocks the host builds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    /// At most [`MAX_SEQUENCE_SLOTS`] slots in all.
    pub blocks: Vec<Block>,
    /// `Some` while unedited: the row is rebuilt from the room at each round's start.
    pub follows: Option<Preset>,
    /// The preset's count, 1 to [`MAX_BLOCK_SLOTS`]. The host's count: a build may use less to fit.
    pub each: u8,
    /// Play the blocks in a new order each round.
    pub shuffle: bool,
}

/// What one slot is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Slot {
    /// One song.
    Song,
    /// A stretch of `ms` ([`MIN_TURN_MS`] to [`MAX_TURN_MS`]). When the time is up the song that
    /// plays finishes first, unless `cut`.
    Time { ms: u64, cut: bool },
}

/// How the room plays its turns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRule {
    pub sequence: Sequence,
    pub slot: Slot,
    /// A song that has played this long ends the block. [`MIN_LONG_SONG_MS`] to
    /// [`MAX_LONG_SONG_MS`].
    pub long_song_ms: u32,
}

/// What happened to one slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    /// The song ended.
    Ended,
    /// The song was skipped.
    Skipped,
    /// The member was skipped: nothing to play, or away.
    Absent,
    /// The player stayed paused [`STALL_MS`].
    Paused,
    /// Cut when the time was up.
    Cut,
    /// Cut at the long-song limit.
    Limit,
    /// Passed.
    Passed,
    /// The share stopped.
    Stopped,
    /// The connection dropped.
    Dropped,
    /// The member left.
    Left,
}

/// A block as it plays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Played {
    /// `None` once its member left: the room hands the index to the next friend who joins.
    pub member: Option<MemberIdx>,
    pub slots: u8,
    /// One mark per slot that ended, in order. At most `slots`.
    pub marks: Vec<Mark>,
}

/// What the stage is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Nobody in the sequence is ready. The first of them to share or queue starts a turn.
    Idle,
    /// A song-slot turn plays. `since_ms` is when it started, on the host's clock.
    Songs { since_ms: u64 },
    /// A time-slot turn plays, and its time is not up. `since_ms` is when its first slot started.
    /// `skipped` says a skip happened in the slot that plays.
    Timed { since_ms: u64, skipped: bool },
    /// The time is up, the cut is off, and the turn waits for the song that plays to finish.
    Finishing { since_ms: u64, skipped: bool },
}

impl Phase {
    /// When the turn on stage started, or for time slots, when its first slot did. A turn that
    /// follows another starts later, so this tells turns apart.
    pub fn since_ms(&self) -> Option<u64> {
        match *self {
            Phase::Idle => None,
            Phase::Songs { since_ms }
            | Phase::Timed { since_ms, .. }
            | Phase::Finishing { since_ms, .. } => Some(since_ms),
        }
    }
}

/// Round robin as it plays: the rule, the round on stage and the rounds before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turns {
    /// The rule this round plays.
    pub rule: TurnRule,
    /// A saved change. It replaces `rule` when the next round starts.
    pub next: Option<TurnRule>,
    /// The host's random value for Shuffle.
    pub seed: u64,
    /// 1 for the first round.
    pub round: u32,
    /// This round's blocks in play order, with their marks so far.
    pub now: Vec<Played>,
    /// The block in `now` on stage, or the one to look at first when the stage is idle.
    pub at: u8,
    /// Up to [`MAX_PAST_ROUNDS`] rounds before this one, oldest first.
    pub past: Vec<Vec<Played>>,
    /// What the stage is doing, and its clock.
    pub phase: Phase,
}

/// Turns as the host sends them to one member. `since_ms` and the deadline are on the host's
/// clock, which the receiver cannot read, so the host adds how long the turn on stage has run. The
/// receiver stamps the message on arrival with its own clock ([`TurnsAt::land`]), as it does a
/// song's progress, and counts on from there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnsAt {
    pub turns: Turns,
    /// How long the turn on stage had run when the host sent this: 0 while the stage is idle, at
    /// most [`MAX_RAN_MS`].
    pub ran_ms: u32,
}

impl TurnsAt {
    /// `turns` as the host holds them at `now_ms` on its clock.
    pub fn new(turns: &Turns, now_ms: u64) -> TurnsAt {
        let ran = turns
            .since_ms()
            .map_or(0, |since| now_ms.saturating_sub(since));
        TurnsAt {
            turns: turns.clone(),
            ran_ms: ran.min(u64::from(MAX_RAN_MS)) as u32,
        }
    }

    /// The turns on the receiver's clock: the turn on stage started `ran_ms` before `now_ms`, so
    /// [`Turns::deadline_ms`] and [`Turns::since_ms`] answer in the receiver's time. A clock that
    /// reads less than `ran_ms` stamps the turn as started at 0 and loses the difference, so the
    /// receiver's clock starts above [`MAX_RAN_MS`].
    pub fn land(self, now_ms: u64) -> Turns {
        let mut turns = self.turns;
        let since = now_ms.saturating_sub(u64::from(self.ran_ms));
        match &mut turns.phase {
            Phase::Idle => {}
            Phase::Songs { since_ms }
            | Phase::Timed { since_ms, .. }
            | Phase::Finishing { since_ms, .. } => *since_ms = since,
        }
        turns
    }

    /// Everything the limits say about the message. `members` are the members the receiver's room
    /// holds, or every index the room can hand out when the frame is parsed.
    pub fn check(&self, members: &[MemberIdx]) -> Result<(), TurnsError> {
        self.turns.check(members)?;
        if self.ran_ms > MAX_RAN_MS || (self.ran_ms > 0 && matches!(self.turns.phase, Phase::Idle))
        {
            return Err(limit("ran"));
        }
        Ok(())
    }
}

/// How a song on stage ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Over {
    /// It played to its end.
    Ended,
    /// Someone skipped it.
    Skipped,
    /// It played for the long-song limit. Ends the block.
    Limit,
}

/// Everything that moves a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The song on stage is over.
    SongOver(Over),
    /// Time passes. Send one at least every 250 ms while a turn plays.
    Tick,
    /// The stage's player stayed paused [`STALL_MS`].
    Stalled,
    /// The member on turn, or the host, passed the turn.
    Pass,
    /// The share on stage stopped.
    Stopped,
    /// The member on turn has nothing left to play.
    Empty,
    /// A member's connection dropped. The roster shows them away.
    Dropped(MemberIdx),
    /// A member left. The roster no longer holds them.
    Left(MemberIdx),
    /// A member joined. The roster holds them.
    Joined(MemberIdx),
    /// Someone became ready or stopped being ready.
    Ready,
    /// The host saved a rule. It plays from the next round, and `seed` replaces the seed at once.
    Save { rule: TurnRule, seed: u64 },
}

/// What a step did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Step {
    /// A turn ended or started, or the stage went idle.
    pub moved: bool,
    /// Every member in a sequence left, so it went back to In turn with the members in the room.
    pub reset: bool,
}

/// A value that breaks a limit.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TurnsError {
    #[error("turns over limit: {0}")]
    Limit(&'static str),
}

fn limit(what: &'static str) -> TurnsError {
    TurnsError::Limit(what)
}

/// The largest count at most [`MAX_BLOCK_SLOTS`] with which `preset` gives each of `n` members a
/// block within [`MAX_SEQUENCE_SLOTS`] slots. At least 1.
pub fn fit_each(preset: Preset, n: usize) -> u8 {
    let rows = match preset {
        Preset::InTurn => 1,
        Preset::Snake => 2,
    };
    let per = (rows * n).max(1);
    (MAX_SEQUENCE_SLOTS / per).clamp(1, MAX_BLOCK_SLOTS as usize) as u8
}

/// The row a preset gives `members` (in join order, at most 16). It never leaves a member out: it
/// lowers `each` to the most that fits, for this build only.
pub fn fill(preset: Preset, members: &[MemberIdx], each: u8) -> Vec<Block> {
    let slots = each
        .clamp(1, MAX_BLOCK_SLOTS)
        .min(fit_each(preset, members.len()));
    let row = members.iter().map(|&member| Block { member, slots });
    match preset {
        Preset::InTurn => row.collect(),
        Preset::Snake => row
            .chain(members.iter().rev().map(|&member| Block { member, slots }))
            .collect(),
    }
}

/// The blocks round `round` plays, in order: the preset's rebuild while the sequence follows the
/// room, else the host's row without blocks of members who left. With `shuffle` they come in an
/// order drawn from `seed` and `round`, so a new host continues the same rounds, and the block
/// that ended the last round (`last`) does not start this one when another member's block could.
pub fn round_blocks(
    sequence: &Sequence,
    members: &[MemberIdx],
    round: u32,
    seed: u64,
    last: Option<MemberIdx>,
) -> Vec<Block> {
    let mut blocks = match sequence.follows {
        Some(preset) => fill(preset, members, sequence.each),
        None => sequence
            .blocks
            .iter()
            .filter(|b| members.contains(&b.member))
            .copied()
            .collect(),
    };
    if sequence.shuffle {
        let mut state = seed ^ u64::from(round).wrapping_mul(0xD1B5_4A32_D192_ED03);
        splitmix(&mut state);
        for i in (1..blocks.len()).rev() {
            let j = (splitmix(&mut state) % (i as u64 + 1)) as usize;
            blocks.swap(i, j);
        }
        if let Some(last) = last
            && blocks.first().is_some_and(|b| b.member == last)
            && let Some(other) = blocks.iter().position(|b| b.member != last)
        {
            blocks.swap(0, other);
        }
    }
    blocks
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn block_slots(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| usize::from(b.slots)).sum()
}

fn played_slots(round: &[Played]) -> usize {
    round.iter().map(|p| usize::from(p.slots)).sum()
}

fn member_list(roster: &Roster) -> Vec<MemberIdx> {
    roster.iter().map(|&(m, _)| m).collect()
}

fn is_ready(roster: &Roster, member: MemberIdx) -> bool {
    roster.iter().any(|&(m, ready)| m == member && ready)
}

fn to_played(blocks: Vec<Block>) -> Vec<Played> {
    blocks
        .into_iter()
        .map(|b| Played {
            member: Some(b.member),
            slots: b.slots,
            marks: Vec::new(),
        })
        .collect()
}

impl Played {
    /// Gives every slot still to play `mark`.
    fn fill(&mut self, mark: Mark) {
        while self.marks.len() < usize::from(self.slots) {
            self.marks.push(mark);
        }
    }
}

impl Sequence {
    /// A sequence that follows the room as `preset` fills it.
    pub fn preset(preset: Preset, members: &[MemberIdx], each: u8, shuffle: bool) -> Sequence {
        Sequence {
            blocks: fill(preset, members, each),
            follows: Some(preset),
            each,
            shuffle,
        }
    }

    /// Slots in the row.
    pub fn slots(&self) -> usize {
        block_slots(&self.blocks)
    }

    pub fn check(&self, members: &[MemberIdx]) -> Result<(), TurnsError> {
        if !(1..=MAX_BLOCK_SLOTS).contains(&self.each) {
            return Err(limit("each"));
        }
        if self.follows.is_none() && self.blocks.is_empty() {
            return Err(limit("empty sequence"));
        }
        for b in &self.blocks {
            if !(1..=MAX_BLOCK_SLOTS).contains(&b.slots) {
                return Err(limit("block slots"));
            }
            if !members.contains(&b.member) {
                return Err(limit("block member"));
            }
        }
        if self.slots() > MAX_SEQUENCE_SLOTS {
            return Err(limit("sequence slots"));
        }
        Ok(())
    }
}

impl TurnRule {
    /// In turn, ×1, following the room, with `slot`. `Slot::Time { ms: turn_ms, cut: true }` is
    /// the round robin of 0.4.0: one timed turn per member.
    pub fn in_turn(slot: Slot, members: &[MemberIdx]) -> TurnRule {
        TurnRule {
            sequence: Sequence::preset(Preset::InTurn, members, 1, false),
            slot,
            long_song_ms: DEFAULT_LONG_SONG_MS,
        }
    }

    pub fn check(&self, members: &[MemberIdx]) -> Result<(), TurnsError> {
        self.sequence.check(members)?;
        if let Slot::Time { ms, .. } = self.slot
            && !(MIN_TURN_MS..=MAX_TURN_MS).contains(&ms)
        {
            return Err(limit("slot time"));
        }
        if !(MIN_LONG_SONG_MS..=MAX_LONG_SONG_MS).contains(&self.long_song_ms) {
            return Err(limit("long song"));
        }
        Ok(())
    }

    /// Fits the sequence to the room: a following preset is rebuilt, a Custom row loses the blocks
    /// of members who are gone. A Custom row left empty goes back to In turn. True then.
    fn refresh(&mut self, members: &[MemberIdx]) -> bool {
        match self.sequence.follows {
            Some(preset) => {
                self.sequence.blocks = fill(preset, members, self.sequence.each);
                false
            }
            None => {
                self.sequence.blocks.retain(|b| members.contains(&b.member));
                self.reset_if_empty(members)
            }
        }
    }

    fn reset_if_empty(&mut self, members: &[MemberIdx]) -> bool {
        let empty = self.sequence.follows.is_none() && self.sequence.blocks.is_empty();
        if empty {
            self.sequence = Sequence::preset(Preset::InTurn, members, 1, false);
        }
        empty
    }

    /// A member left. True when the sequence went back to In turn.
    fn drop_member(&mut self, member: MemberIdx, members: &[MemberIdx]) -> bool {
        self.sequence.blocks.retain(|b| b.member != member);
        self.reset_if_empty(members)
    }

    /// A member joined: a Custom row gets a block ×1 at its end when it fits.
    fn add_member(&mut self, member: MemberIdx) {
        let seq = &mut self.sequence;
        if seq.follows.is_none()
            && !seq.blocks.iter().any(|b| b.member == member)
            && seq.slots() < MAX_SEQUENCE_SLOTS
        {
            seq.blocks.push(Block { member, slots: 1 });
        }
    }
}

impl Turns {
    /// Round 1 of `rule` for the members in `roster`. The turn starts with the first block whose
    /// member is ready, or the stage is idle.
    pub fn new(mut rule: TurnRule, seed: u64, roster: &Roster, now_ms: u64) -> Turns {
        let members = member_list(roster);
        rule.refresh(&members);
        let now = to_played(round_blocks(&rule.sequence, &members, 1, seed, None));
        let mut turns = Turns {
            rule,
            next: None,
            seed,
            round: 1,
            now,
            at: 0,
            past: Vec::new(),
            phase: Phase::Idle,
        };
        turns.start_from(0, roster, now_ms, &mut Step::default());
        turns
    }

    /// The member on stage.
    pub fn on_stage(&self) -> Option<MemberIdx> {
        match self.phase {
            Phase::Idle => None,
            _ => self.now.get(usize::from(self.at))?.member,
        }
    }

    /// The member whose block plays after the one on stage, and who is ready: in this round, else
    /// in the first block of the next round that can play. Also the first to play when the stage
    /// is idle and someone is ready.
    pub fn next_up(&self, roster: &Roster) -> Option<MemberIdx> {
        let from = match self.phase {
            Phase::Idle => usize::from(self.at),
            _ => usize::from(self.at) + 1,
        };
        let ready = |m: Option<MemberIdx>| m.filter(|&m| is_ready(roster, m));
        self.now
            .iter()
            .skip(from)
            .find(|p| p.marks.is_empty() && ready(p.member).is_some())
            .and_then(|p| p.member)
            .or_else(|| {
                let (_, blocks, _) = self.plan(&member_list(roster));
                blocks.iter().find_map(|b| ready(Some(b.member)))
            })
    }

    /// Slots of the turn on stage that have no mark yet. 0 when the stage is idle.
    pub fn slots_left(&self) -> u8 {
        match self.phase {
            Phase::Idle => 0,
            _ => self
                .now
                .get(usize::from(self.at))
                .map_or(0, |p| p.slots.saturating_sub(p.marks.len().min(255) as u8)),
        }
    }

    /// Slots of the turn on stage that have a mark: songs that ended or were skipped with song
    /// slots, slots whose time has passed with time slots.
    pub fn marked(&self) -> u8 {
        match self.phase {
            Phase::Idle => 0,
            _ => self
                .now
                .get(usize::from(self.at))
                .map_or(0, |p| p.marks.len().min(255) as u8),
        }
    }

    /// When the turn on stage started on the host's clock, or for time slots, when its first slot
    /// did.
    pub fn since_ms(&self) -> Option<u64> {
        self.phase.since_ms()
    }

    /// When the turn on stage must end, on the host's clock. With song slots it is the block's
    /// slots times the long-song limit, at most 60 minutes. With time slots it is the block's slots
    /// times the slot's time, and once the time is up and the cut is off, the long-song limit
    /// after that.
    pub fn deadline_ms(&self) -> Option<u64> {
        let slots = u64::from(self.now.get(usize::from(self.at))?.slots);
        let long = u64::from(self.rule.long_song_ms);
        match (self.phase, self.rule.slot) {
            (Phase::Songs { since_ms }, Slot::Song) => {
                Some(since_ms.saturating_add((slots * long).min(MAX_TURN_MS)))
            }
            (Phase::Timed { since_ms, .. }, Slot::Time { ms, .. }) => {
                Some(since_ms.saturating_add(slots.saturating_mul(ms)))
            }
            (Phase::Finishing { since_ms, .. }, Slot::Time { ms, .. }) => Some(
                since_ms
                    .saturating_add(slots.saturating_mul(ms))
                    .saturating_add(long),
            ),
            _ => None,
        }
    }

    /// The turn's time limit, as the room's `turn_ms` for 0.4.0 peers: the deadline less the start,
    /// at most [`MAX_TURN_MS`].
    pub fn turn_ms(&self) -> Option<u64> {
        let len = self.deadline_ms()?.saturating_sub(self.since_ms()?);
        Some(len.min(MAX_TURN_MS))
    }

    /// A new host restarts the turn's clock, because the old deadline was on the old host's clock.
    /// Slots whose time has passed stay passed, so the new clock must read at least as much as
    /// they took (at most [`MAX_RAN_MS`]): a clock below that saturates at 0 and gives the time
    /// back. The engine's clock starts above it.
    pub fn restart_clock(&mut self, now_ms: u64) {
        let slots = self.now.get(usize::from(self.at)).map_or(0, |p| p.slots);
        let done = self
            .now
            .get(usize::from(self.at))
            .map_or(0, |p| p.marks.len() as u64);
        let ms = match self.rule.slot {
            Slot::Time { ms, .. } => ms,
            Slot::Song => 0,
        };
        match &mut self.phase {
            Phase::Idle => {}
            Phase::Songs { since_ms } => *since_ms = now_ms,
            Phase::Timed { since_ms, .. } => *since_ms = now_ms.saturating_sub(done * ms),
            Phase::Finishing { since_ms, .. } => {
                *since_ms = now_ms.saturating_sub(u64::from(slots) * ms);
            }
        }
    }

    /// Everything the limits say about a state, for one a peer sent. `members` are the members in
    /// the room.
    pub fn check(&self, members: &[MemberIdx]) -> Result<(), TurnsError> {
        self.rule.check(members)?;
        if let Some(next) = &self.next {
            next.check(members)?;
        }
        if !(1..=MAX_ROUND).contains(&self.round) {
            return Err(limit("round"));
        }
        check_round(&self.now, members)?;
        if usize::from(self.at) > self.now.len() {
            return Err(limit("at"));
        }
        if self.past.len() > MAX_PAST_ROUNDS {
            return Err(limit("past rounds"));
        }
        for round in &self.past {
            check_round(round, members)?;
        }
        if !matches!(self.phase, Phase::Idle) {
            let on_stage = self.now.get(usize::from(self.at));
            if on_stage.is_none_or(|p| p.member.is_none() || p.marks.len() >= usize::from(p.slots))
            {
                return Err(limit("turn on stage"));
            }
            let songs = matches!(self.phase, Phase::Songs { .. });
            if songs != matches!(self.rule.slot, Slot::Song) {
                return Err(limit("turn and slot kind"));
            }
        }
        Ok(())
    }

    /// Moves the turn by one event. `roster` is the room after the event, `now_ms` the host's
    /// clock. Time that passed since the last step is settled first, so a late event never
    /// lands on a turn that was already over: events about the song on stage (`SongOver`,
    /// `Stalled`, `Pass`, `Stopped`, `Empty`) that arrive in a step that ends the turn on time
    /// are dropped.
    pub fn step(&mut self, event: Event, roster: &Roster, now_ms: u64) -> Step {
        let mut out = Step::default();
        let members = member_list(roster);
        let timed_out = self.settle(roster, now_ms, &mut out);
        match event {
            Event::Tick | Event::Ready => {}
            Event::SongOver(_) | Event::Stalled | Event::Pass | Event::Stopped | Event::Empty
                if timed_out => {}
            Event::SongOver(how) => self.song_over(how, roster, now_ms, &mut out),
            Event::Stalled => self.end_turn(Mark::Paused, roster, now_ms, &mut out),
            Event::Pass => self.end_turn(Mark::Passed, roster, now_ms, &mut out),
            Event::Stopped => self.end_turn(Mark::Stopped, roster, now_ms, &mut out),
            Event::Empty => self.end_turn(Mark::Absent, roster, now_ms, &mut out),
            Event::Dropped(member) => {
                if self.on_stage() == Some(member) {
                    self.end_turn(Mark::Dropped, roster, now_ms, &mut out);
                }
            }
            Event::Left(member) => self.left(member, &members, roster, now_ms, &mut out),
            Event::Joined(member) => self.joined(member),
            Event::Save { rule, seed } => self.save(rule, seed, &members, &mut out),
        }
        if matches!(self.phase, Phase::Idle) {
            let from = usize::from(self.at);
            // A round only rolls when a turn ends. Nobody in this one can play (its members left,
            // or it has no block for a member who joined), so the next round is the one that has
            // a turn for whoever is ready.
            if !self.start_from(from, roster, now_ms, &mut out)
                && self.round_ahead_has_a_turn(roster)
            {
                self.next_round(from, roster, now_ms, &mut out);
                out.moved = true;
            }
        }
        out
    }

    /// Whether the round after this one has a block whose member is ready.
    fn round_ahead_has_a_turn(&self, roster: &Roster) -> bool {
        let (_, blocks, _) = self.plan(&member_list(roster));
        blocks.iter().any(|b| is_ready(roster, b.member))
    }

    fn playing(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    /// Lets the clock mark time slots as they pass and ends the turn at its deadline. True when
    /// the turn ended.
    fn settle(&mut self, roster: &Roster, now_ms: u64, out: &mut Step) -> bool {
        let Some(block) = self.now.get(usize::from(self.at)) else {
            return false;
        };
        let (slots, marked) = (block.slots, block.marks.len());
        if let (Phase::Timed { since_ms, skipped }, Slot::Time { ms, cut }) =
            (self.phase, self.rule.slot)
        {
            let passed = now_ms.saturating_sub(since_ms) / ms.max(1);
            let upto = passed.min(u64::from(slots.saturating_sub(1))) as usize;
            let mut skipped = skipped;
            for _ in marked..upto {
                let mark = if skipped { Mark::Skipped } else { Mark::Ended };
                skipped = false;
                if let Some(p) = self.now.get_mut(usize::from(self.at)) {
                    p.marks.push(mark);
                }
            }
            if passed >= u64::from(slots) {
                if cut {
                    self.end_turn(Mark::Cut, roster, now_ms, out);
                    return true;
                }
                self.phase = Phase::Finishing { since_ms, skipped };
            } else {
                self.phase = Phase::Timed { since_ms, skipped };
            }
        }
        if self.playing() && self.deadline_ms().is_none_or(|d| now_ms >= d) {
            self.end_turn(Mark::Limit, roster, now_ms, out);
            return true;
        }
        false
    }

    fn song_over(&mut self, how: Over, roster: &Roster, now_ms: u64, out: &mut Step) {
        match (self.phase, how) {
            (Phase::Idle, _) => {}
            (_, Over::Limit) => self.end_turn(Mark::Limit, roster, now_ms, out),
            (Phase::Songs { .. }, Over::Ended | Over::Skipped) => {
                let mark = if how == Over::Ended {
                    Mark::Ended
                } else {
                    Mark::Skipped
                };
                if let Some(p) = self.now.get_mut(usize::from(self.at)) {
                    p.marks.push(mark);
                }
                self.end_turn_if_full(roster, now_ms, out);
            }
            (Phase::Timed { since_ms, .. }, Over::Skipped) => {
                self.phase = Phase::Timed {
                    since_ms,
                    skipped: true,
                };
            }
            (Phase::Timed { .. }, Over::Ended) => {}
            (Phase::Finishing { skipped, .. }, over) => {
                let skip = skipped || over == Over::Skipped;
                self.end_turn(
                    if skip { Mark::Skipped } else { Mark::Ended },
                    roster,
                    now_ms,
                    out,
                );
            }
        }
    }

    fn end_turn_if_full(&mut self, roster: &Roster, now_ms: u64, out: &mut Step) {
        let full = self
            .now
            .get(usize::from(self.at))
            .is_none_or(|p| p.marks.len() >= usize::from(p.slots));
        if full {
            self.end_turn(Mark::Limit, roster, now_ms, out);
        }
    }

    /// Ends the turn on stage: the slots without a mark get `mark`, and the next turn starts.
    fn end_turn(&mut self, mark: Mark, roster: &Roster, now_ms: u64, out: &mut Step) {
        if !self.playing() {
            return;
        }
        if let Some(p) = self.now.get_mut(usize::from(self.at)) {
            p.fill(mark);
        }
        self.phase = Phase::Idle;
        out.moved = true;
        let from = usize::from(self.at) + 1;
        if self.start_from(from, roster, now_ms, out) {
            return;
        }
        self.next_round(from, roster, now_ms, out);
    }

    /// The blocks from `from` on get ⦸, the round rolls, and its first turn starts if anyone there
    /// is ready.
    fn next_round(&mut self, from: usize, roster: &Roster, now_ms: u64, out: &mut Step) {
        for p in self.now.iter_mut().skip(from) {
            p.fill(Mark::Absent);
        }
        self.roll(&member_list(roster), out);
        self.start_from(0, roster, now_ms, out);
    }

    /// Starts the first turn from block `from` on whose member is ready. The blocks it passes
    /// get ⦸. False, with no change, when nobody there is ready.
    fn start_from(&mut self, from: usize, roster: &Roster, now_ms: u64, out: &mut Step) -> bool {
        let found = (from..self.now.len()).find(|&i| {
            let p = &self.now[i];
            p.marks.is_empty() && p.member.is_some_and(|m| is_ready(roster, m))
        });
        let Some(found) = found else {
            return false;
        };
        for p in &mut self.now[from..found] {
            p.fill(Mark::Absent);
        }
        self.at = found as u8;
        self.phase = match self.rule.slot {
            Slot::Song => Phase::Songs { since_ms: now_ms },
            Slot::Time { .. } => Phase::Timed {
                since_ms: now_ms,
                skipped: false,
            },
        };
        out.moved = true;
        true
    }

    /// The rule and blocks of the round after this one, and whether the rule went back to In turn.
    fn plan(&self, members: &[MemberIdx]) -> (TurnRule, Vec<Block>, bool) {
        let mut rule = self.next.clone().unwrap_or_else(|| self.rule.clone());
        let reset = rule.refresh(members);
        let last = self.now.last().and_then(|p| p.member);
        let blocks = round_blocks(
            &rule.sequence,
            members,
            self.next_round_number(),
            self.seed,
            last,
        );
        (rule, blocks, reset)
    }

    /// The number of the round after this one: the same at [`MAX_ROUND`].
    fn next_round_number(&self) -> u32 {
        self.round.saturating_add(1).min(MAX_ROUND)
    }

    /// This round is over: it moves to `past` and the next one is built.
    fn roll(&mut self, members: &[MemberIdx], out: &mut Step) {
        let (rule, blocks, reset) = self.plan(members);
        out.reset |= reset;
        self.round = self.next_round_number();
        self.rule = rule;
        self.next = None;
        self.past.push(std::mem::take(&mut self.now));
        if self.past.len() > MAX_PAST_ROUNDS {
            self.past.remove(0);
        }
        self.now = to_played(blocks);
        self.at = 0;
    }

    fn left(
        &mut self,
        member: MemberIdx,
        members: &[MemberIdx],
        roster: &Roster,
        now_ms: u64,
        out: &mut Step,
    ) {
        let was_on_stage = self.on_stage() == Some(member);
        out.reset |= self.rule.drop_member(member, members);
        if let Some(next) = &mut self.next {
            out.reset |= next.drop_member(member, members);
        }
        for p in self.now.iter_mut().filter(|p| p.member == Some(member)) {
            p.member = None;
            p.fill(Mark::Left);
        }
        for p in self
            .past
            .iter_mut()
            .flatten()
            .filter(|p| p.member == Some(member))
        {
            p.member = None;
        }
        if was_on_stage {
            self.end_turn(Mark::Left, roster, now_ms, out);
        }
    }

    fn joined(&mut self, member: MemberIdx) {
        self.rule.add_member(member);
        if let Some(next) = &mut self.next {
            next.add_member(member);
        }
        if self.now.iter().any(|p| p.member == Some(member)) {
            return;
        }
        let want = match self.rule.sequence.follows {
            Some(_) => self.rule.sequence.each.clamp(1, MAX_BLOCK_SLOTS),
            None => 1,
        };
        let left = MAX_SEQUENCE_SLOTS.saturating_sub(played_slots(&self.now));
        let slots = want.min(left.min(usize::from(MAX_BLOCK_SLOTS)) as u8);
        if slots > 0 {
            self.now.push(Played {
                member: Some(member),
                slots,
                marks: Vec::new(),
            });
        }
    }

    fn save(&mut self, mut rule: TurnRule, seed: u64, members: &[MemberIdx], out: &mut Step) {
        let reset = rule.refresh(members);
        if rule.check(members).is_err() {
            return;
        }
        out.reset |= reset;
        self.seed = seed;
        let untouched = !self.playing() && self.now.iter().all(|p| p.marks.is_empty());
        if untouched {
            let last = self
                .past
                .last()
                .and_then(|r| r.last())
                .and_then(|p| p.member);
            let blocks = round_blocks(&rule.sequence, members, self.round, seed, last);
            self.rule = rule;
            self.next = None;
            self.now = to_played(blocks);
            self.at = 0;
        } else {
            self.next = Some(rule);
        }
    }
}

fn check_round(round: &[Played], members: &[MemberIdx]) -> Result<(), TurnsError> {
    for p in round {
        if !(1..=MAX_BLOCK_SLOTS).contains(&p.slots) {
            return Err(limit("block slots"));
        }
        if p.member.is_some_and(|m| !members.contains(&m)) {
            return Err(limit("played member"));
        }
        if p.marks.len() > usize::from(p.slots) {
            return Err(limit("marks"));
        }
    }
    if played_slots(round) > MAX_SEQUENCE_SLOTS {
        return Err(limit("round slots"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    fn ids(n: u8) -> Vec<MemberIdx> {
        (0..n).map(m).collect()
    }

    fn room(n: u8) -> Vec<(MemberIdx, bool)> {
        (0..n).map(|i| (m(i), true)).collect()
    }

    /// A Custom row of `(member, slots)` blocks.
    fn row_rule(blocks: &[(u8, u8)], slot: Slot) -> TurnRule {
        TurnRule {
            sequence: Sequence {
                blocks: blocks
                    .iter()
                    .map(|&(i, slots)| Block {
                        member: m(i),
                        slots,
                    })
                    .collect(),
                follows: None,
                each: 1,
                shuffle: false,
            },
            slot,
            long_song_ms: DEFAULT_LONG_SONG_MS,
        }
    }

    fn preset_rule(preset: Preset, n: u8, each: u8, shuffle: bool, slot: Slot) -> TurnRule {
        TurnRule {
            sequence: Sequence::preset(preset, &ids(n), each, shuffle),
            slot,
            long_song_ms: DEFAULT_LONG_SONG_MS,
        }
    }

    fn timed(ms: u64, cut: bool) -> Slot {
        Slot::Time { ms, cut }
    }

    fn symbol(mark: Mark) -> char {
        match mark {
            Mark::Ended => '✓',
            Mark::Skipped => '⏭',
            Mark::Absent => '⦸',
            Mark::Paused => '⏸',
            Mark::Cut => '✂',
            Mark::Limit => '⌛',
            Mark::Passed => '⇥',
            Mark::Stopped => '⏹',
            Mark::Dropped => '⚡',
            Mark::Left => '⏏',
        }
    }

    /// "A✓⇥⇥ B·": a member's letter and a symbol per slot, a dot for a slot with no mark yet. A
    /// member who left shows as `_`.
    fn show(round: &[Played]) -> String {
        round
            .iter()
            .map(|p| {
                let mut s = p.member.map_or('_', |m| (b'A' + m.0) as char).to_string();
                for i in 0..usize::from(p.slots) {
                    s.push(p.marks.get(i).map_or('·', |&m| symbol(m)));
                }
                s
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// "AA BB": a block's letter once per slot.
    fn letters(blocks: &[Block]) -> String {
        blocks
            .iter()
            .map(|b| {
                ((b'A' + b.member.0) as char)
                    .to_string()
                    .repeat(usize::from(b.slots))
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// A room around a `Turns`: the roster, the clock, and a check of every limit after each step.
    struct Rig {
        t: Turns,
        roster: Vec<(MemberIdx, bool)>,
        now: u64,
    }

    impl Rig {
        fn new(rule: TurnRule, n: u8) -> Rig {
            Rig::with(rule, room(n))
        }

        fn with(rule: TurnRule, roster: Vec<(MemberIdx, bool)>) -> Rig {
            let t = Turns::new(rule, 7, &roster, 0);
            let rig = Rig { t, roster, now: 0 };
            rig.audit();
            rig
        }

        fn audit(&self) {
            let members: Vec<MemberIdx> = self.roster.iter().map(|&(m, _)| m).collect();
            self.t.check(&members).expect("state passes check");
            if let Some(d) = self.t.deadline_ms() {
                assert!(self.now < d, "turn past its deadline {d} at {}", self.now);
            }
            assert_eq!(self.t.on_stage().is_some(), self.t.deadline_ms().is_some());
        }

        fn ev(&mut self, e: Event) -> Step {
            let s = self.t.step(e, &self.roster, self.now);
            self.audit();
            s
        }

        fn at(&mut self, now: u64) -> Step {
            self.now = now;
            self.ev(Event::Tick)
        }

        fn song(&mut self, o: Over) -> Step {
            self.ev(Event::SongOver(o))
        }

        fn ended(&mut self) -> Step {
            self.song(Over::Ended)
        }

        fn set_ready(&mut self, i: u8, ready: bool) -> Step {
            self.roster.iter_mut().find(|r| r.0 == m(i)).unwrap().1 = ready;
            self.ev(Event::Ready)
        }

        fn drop_conn(&mut self, i: u8) -> Step {
            self.roster.iter_mut().find(|r| r.0 == m(i)).unwrap().1 = false;
            self.ev(Event::Dropped(m(i)))
        }

        fn leave(&mut self, i: u8) -> Step {
            self.roster.retain(|r| r.0 != m(i));
            self.ev(Event::Left(m(i)))
        }

        fn join(&mut self, i: u8) -> Step {
            self.roster.push((m(i), true));
            self.ev(Event::Joined(m(i)))
        }

        fn lanes(&self) -> String {
            show(&self.t.now)
        }

        fn who(&self) -> Option<u8> {
            self.t.on_stage().map(|m| m.0)
        }

        /// Passes turns until the round changes.
        fn finish_round(&mut self) {
            let round = self.t.round;
            for _ in 0..200 {
                if self.t.round != round {
                    return;
                }
                self.ev(Event::Pass);
            }
            panic!("round never ended");
        }
    }

    #[test]
    fn a_round_number_stops_at_the_limit() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        r.t.round = MAX_ROUND + 1;
        let members = ids(2);
        assert!(r.t.check(&members).is_err());
        r.t.round = 0;
        assert!(r.t.check(&members).is_err());
        r.t.round = MAX_ROUND;
        r.audit();
        r.ended();
        r.ended();
        assert_eq!(
            r.t.round, MAX_ROUND,
            "it does not overflow, and still checks"
        );
        assert!(r.t.next_up(&r.roster).is_some());
        r.audit();
        r.t.round = u32::MAX;
        assert!(r.t.check(&members).is_err());
    }

    // An idle stage never waits for a member who is ready.

    #[test]
    fn an_idle_round_whose_blocks_all_left_rolls_for_the_member_who_is_ready() {
        let roster = vec![(m(0), false), (m(1), false), (m(2), false)];
        let mut r = Rig::with(row_rule(&[(0, 1), (1, 1)], Slot::Song), roster);
        assert_eq!(r.who(), None);
        r.leave(0);
        r.leave(1);
        assert_eq!(r.lanes(), "_⏏ _⏏", "every block is marked");
        let s = r.set_ready(2, true);
        assert!(s.moved);
        assert_eq!(r.who(), Some(2), "the host's turn starts");
        assert_eq!(r.t.round, 2);
    }

    #[test]
    fn an_idle_round_without_a_block_for_a_ready_member_rolls_to_one_with() {
        // Eight members fill the 64 slots, so the ninth who joins gets no block this round.
        let roster: Vec<(MemberIdx, bool)> = (0..8).map(|i| (m(i), false)).collect();
        let mut r = Rig::with(preset_rule(Preset::InTurn, 8, 8, false, Slot::Song), roster);
        assert_eq!(r.who(), None);
        r.join(8);
        assert!(r.t.past[0].iter().all(|p| p.member != Some(m(8))));
        assert_eq!(r.who(), Some(8), "the next round has a block for it");
        assert_eq!(r.t.round, 2);
    }

    #[test]
    fn an_idle_stage_with_nobody_ready_does_not_roll() {
        let roster = vec![(m(0), false), (m(1), false)];
        let mut r = Rig::with(row_rule(&[(0, 1), (1, 1)], Slot::Song), roster);
        for t in 1..5 {
            r.at(t * 250);
        }
        assert_eq!((r.who(), r.t.round), (None, 1));
    }

    // How a turn ends, and its marks.

    #[test]
    fn pass_fills_the_rest_of_the_block() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], Slot::Song), 2);
        assert_eq!(r.who(), Some(0));
        r.ended();
        assert_eq!(r.lanes(), "A✓·· B·");
        assert_eq!(r.t.marked(), 1);
        assert_eq!(r.t.slots_left(), 2);
        let s = r.ev(Event::Pass);
        assert!(s.moved);
        assert_eq!(r.lanes(), "A✓⇥⇥ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn each_song_fills_one_slot_and_the_last_hands_over() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], Slot::Song), 2);
        assert!(!r.ended().moved);
        assert!(!r.song(Over::Skipped).moved);
        assert_eq!(r.lanes(), "A✓⏭· B·");
        assert!(r.ended().moved);
        assert_eq!(r.lanes(), "A✓⏭✓ B·");
        assert_eq!(r.who(), Some(1));
        r.ended();
        assert_eq!((r.t.round, r.t.past.len()), (2, 1));
        assert_eq!(show(&r.t.past[0]), "A✓⏭✓ B✓");
        assert_eq!(r.lanes(), "A··· B·");
        assert_eq!(r.who(), Some(0));
    }

    #[test]
    fn the_long_song_limit_ends_the_block() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], Slot::Song), 2);
        r.ended();
        r.song(Over::Limit);
        assert_eq!(r.lanes(), "A✓⌛⌛ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn stalled_stopped_empty_and_dropped_each_end_the_block_with_their_mark() {
        let new = || Rig::new(row_rule(&[(0, 2), (1, 1)], Slot::Song), 2);
        let mut r = new();
        r.ev(Event::Stalled);
        assert_eq!(r.lanes(), "A⏸⏸ B·");
        let mut r = new();
        r.ended();
        r.ev(Event::Stopped);
        assert_eq!(r.lanes(), "A✓⏹ B·");
        let mut r = new();
        r.ev(Event::Empty);
        assert_eq!(r.lanes(), "A⦸⦸ B·");
        let mut r = new();
        r.drop_conn(0);
        assert_eq!(r.lanes(), "A⚡⚡ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn a_drop_of_a_member_not_on_stage_ends_nothing() {
        let mut r = Rig::new(row_rule(&[(0, 2), (1, 1)], Slot::Song), 2);
        let s = r.drop_conn(1);
        assert!(!s.moved);
        assert_eq!(r.who(), Some(0));
    }

    #[test]
    fn song_slots_end_the_rest_at_the_deadline() {
        let mut rule = row_rule(&[(0, 2), (1, 1)], Slot::Song);
        rule.long_song_ms = MIN_LONG_SONG_MS;
        let mut r = Rig::new(rule, 2);
        r.ended();
        assert_eq!(r.t.deadline_ms(), Some(600_000));
        assert_eq!(r.t.turn_ms(), Some(600_000));
        assert!(!r.at(599_999).moved);
        assert!(r.at(600_000).moved);
        assert_eq!(r.lanes(), "A✓⌛ B·");
        assert_eq!(r.t.since_ms(), Some(600_000));
        assert_eq!(r.t.deadline_ms(), Some(900_000));
    }

    #[test]
    fn a_song_turn_is_never_longer_than_an_hour() {
        let mut rule = row_rule(&[(0, 9), (1, 1)], Slot::Song);
        rule.long_song_ms = MAX_LONG_SONG_MS;
        let r = Rig::new(rule, 2);
        assert_eq!(r.t.deadline_ms(), Some(MAX_TURN_MS));
        assert_eq!(r.t.turn_ms(), Some(MAX_TURN_MS));
    }

    // Time slots.

    #[test]
    fn time_slots_get_a_mark_as_their_time_passes_and_the_cut_ends_the_last() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, true)), 2);
        assert_eq!(r.t.deadline_ms(), Some(30_000));
        r.at(10_000);
        assert_eq!(r.lanes(), "A✓·· B·");
        r.at(20_000);
        assert_eq!(r.lanes(), "A✓✓· B·");
        assert!(!r.at(29_999).moved);
        assert!(r.at(30_000).moved);
        assert_eq!(r.lanes(), "A✓✓✂ B·");
        assert_eq!(r.who(), Some(1));
        assert_eq!(r.t.deadline_ms(), Some(40_000));
    }

    #[test]
    fn a_late_tick_still_marks_every_slot_that_passed() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, true)), 2);
        r.at(35_000);
        assert_eq!(show(&r.t.now[..1]), "A✓✓✂");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn without_the_cut_the_turn_waits_for_the_song() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, false)), 2);
        assert!(!r.at(30_000).moved);
        assert_eq!(r.lanes(), "A✓✓· B·");
        assert_eq!(r.who(), Some(0));
        assert_eq!(r.t.slots_left(), 1);
        assert_eq!(r.t.deadline_ms(), Some(30_000 + 600_000));
        assert!(r.ended().moved);
        assert_eq!(r.lanes(), "A✓✓✓ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn songs_that_end_inside_a_time_slot_change_nothing() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, false)), 2);
        assert!(!r.at(4_000).moved);
        assert!(!r.ended().moved);
        assert!(!r.ended().moved);
        assert_eq!(r.lanes(), "A··· B·");
    }

    #[test]
    fn a_skip_inside_a_time_slot_marks_that_slot_and_uses_none() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, true)), 2);
        r.at(5_000);
        assert!(!r.song(Over::Skipped).moved);
        assert_eq!(r.lanes(), "A··· B·");
        r.at(10_000);
        assert_eq!(r.lanes(), "A⏭·· B·");
        r.at(20_000);
        assert_eq!(r.lanes(), "A⏭✓· B·");
        r.at(25_000);
        r.song(Over::Skipped);
        r.at(30_000);
        assert_eq!(r.lanes(), "A⏭✓✂ B·");
    }

    #[test]
    fn a_skip_in_the_last_slot_marks_it_when_the_song_finishes() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, false)), 2);
        r.at(25_000);
        r.song(Over::Skipped);
        r.at(30_000);
        assert_eq!(r.lanes(), "A✓✓· B·");
        r.ended();
        assert_eq!(r.lanes(), "A✓✓⏭ B·");
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], timed(10_000, false)), 2);
        r.at(10_000);
        r.song(Over::Skipped);
        assert_eq!(r.lanes(), "A⏭ B·");
    }

    #[test]
    fn a_waiting_turn_gives_up_at_the_long_song_limit() {
        let mut rule = row_rule(&[(0, 1), (1, 1)], timed(10_000, false));
        rule.long_song_ms = MIN_LONG_SONG_MS;
        let mut r = Rig::new(rule, 2);
        r.at(10_000);
        assert_eq!(r.who(), Some(0));
        assert!(!r.at(309_999).moved);
        assert!(r.at(310_000).moved);
        assert_eq!(r.lanes(), "A⌛ B·");
    }

    #[test]
    fn the_long_song_limit_ends_a_time_block_early() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, false)), 2);
        r.at(10_000);
        r.song(Over::Limit);
        assert_eq!(r.lanes(), "A✓⌛⌛ B·");
    }

    #[test]
    fn a_pass_in_a_time_slot_keeps_the_slots_that_passed() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, true)), 2);
        r.at(10_000);
        r.ev(Event::Pass);
        assert_eq!(r.lanes(), "A✓⇥⇥ B·");
    }

    #[test]
    fn an_event_that_arrives_after_the_deadline_does_not_hit_the_next_turn() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], timed(10_000, true)), 2);
        r.now = 10_000;
        let s = r.ev(Event::Pass);
        assert!(s.moved);
        assert_eq!(r.lanes(), "A✂ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn the_old_round_robin_is_in_turn_with_cut_time_slots() {
        let rule = TurnRule::in_turn(timed(30_000, true), &ids(3));
        let mut r = Rig::new(rule, 3);
        assert_eq!(r.t.turn_ms(), Some(30_000));
        for (i, who) in [(1, 1), (2, 2), (3, 0)] {
            r.at(i * 30_000);
            assert_eq!(r.who(), Some(who));
        }
        assert_eq!(show(&r.t.past[0]), "A✂ B✂ C✂");
        assert_eq!(r.t.round, 2);
    }

    // Joining.

    #[test]
    fn a_friend_who_joins_a_following_preset_plays_at_the_end_of_this_round() {
        let mut r = Rig::new(preset_rule(Preset::InTurn, 2, 2, false, Slot::Song), 2);
        let before = r.t.rule.clone();
        r.join(2);
        assert_eq!(r.lanes(), "A·· B·· C··");
        assert_eq!(r.t.rule, before);
        r.finish_round();
        assert_eq!(letters(&r.t.rule.sequence.blocks), "AA BB CC");
        assert_eq!(r.lanes(), "A·· B·· C··");
    }

    #[test]
    fn a_friend_who_joins_a_snake_gets_both_halves_from_the_next_round() {
        let mut r = Rig::new(preset_rule(Preset::Snake, 2, 1, false, Slot::Song), 2);
        assert_eq!(r.lanes(), "A· B· B· A·");
        r.join(2);
        assert_eq!(r.lanes(), "A· B· B· A· C·");
        r.finish_round();
        assert_eq!(r.lanes(), "A· B· C· C· B· A·");
    }

    #[test]
    fn a_join_is_cut_to_the_slots_left_and_a_full_round_waits() {
        let mut r = Rig::new(preset_rule(Preset::InTurn, 7, 9, false, Slot::Song), 7);
        assert_eq!(played_slots(&r.t.now), 63);
        r.join(7);
        assert_eq!(played_slots(&r.t.now), 64);
        assert_eq!(r.t.now.last().unwrap().slots, 1);
        r.join(8);
        assert!(r.t.now.iter().all(|p| p.member != Some(m(8))));
        r.finish_round();
        assert_eq!(r.t.now.len(), 9);
        assert!(r.t.now.iter().all(|p| p.slots == 7));
        assert_eq!(r.t.rule.sequence.each, 9);
    }

    #[test]
    fn a_friend_who_joins_a_custom_sequence_gets_a_block_at_its_end() {
        let mut r = Rig::new(row_rule(&[(0, 2), (1, 1)], Slot::Song), 2);
        r.ev(Event::Save {
            rule: row_rule(&[(1, 1), (0, 1)], Slot::Song),
            seed: 1,
        });
        r.join(2);
        assert_eq!(r.lanes(), "A·· B· C·");
        assert_eq!(letters(&r.t.rule.sequence.blocks), "AA B C");
        let next = r.t.next.as_ref().unwrap();
        assert_eq!(letters(&next.sequence.blocks), "B A C");
        r.finish_round();
        assert_eq!(r.lanes(), "B· A· C·");
    }

    #[test]
    fn a_friend_waits_outside_a_full_custom_sequence() {
        let row = [
            (0, 9),
            (1, 9),
            (0, 9),
            (1, 9),
            (0, 9),
            (1, 9),
            (0, 9),
            (1, 1),
        ];
        let mut r = Rig::new(row_rule(&row, Slot::Song), 2);
        assert_eq!(r.t.rule.sequence.slots(), 64);
        r.join(2);
        assert!(r.t.now.iter().all(|p| p.member != Some(m(2))));
        assert!(r.t.rule.sequence.blocks.iter().all(|b| b.member != m(2)));
        r.finish_round();
        assert!(r.t.now.iter().all(|p| p.member != Some(m(2))));
    }

    // Leaving.

    #[test]
    fn a_member_who_leaves_on_stage_gets_the_rest_marked_and_the_next_starts_at_once() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1), (2, 2)], Slot::Song), 3);
        r.ended();
        let s = r.leave(0);
        assert!(s.moved && !s.reset);
        assert_eq!(r.lanes(), "_✓⏏⏏ B· C··");
        assert_eq!(r.who(), Some(1));
        assert_eq!(letters(&r.t.rule.sequence.blocks), "B CC");
    }

    #[test]
    fn a_member_who_leaves_before_their_block_loses_their_slots() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1), (2, 2)], Slot::Song), 3);
        let s = r.leave(2);
        assert!(!s.moved);
        assert_eq!(r.lanes(), "A··· B· _⏏⏏");
        r.ev(Event::Pass);
        r.ev(Event::Pass);
        assert_eq!(show(&r.t.past[0]), "A⇥⇥⇥ B⇥ _⏏⏏");
        assert_eq!(r.lanes(), "A··· B·");
    }

    #[test]
    fn a_member_who_leaves_after_their_block_keeps_their_marks_and_loses_their_name() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1), (2, 2)], Slot::Song), 3);
        r.ev(Event::Pass);
        let s = r.leave(0);
        assert!(!s.moved);
        assert_eq!(r.lanes(), "_⇥⇥⇥ B· C··");
        r.finish_round();
        assert_eq!(show(&r.t.past[0]), "_⇥⇥⇥ B⇥ C⇥⇥");
        r.leave(1);
        assert_eq!(show(&r.t.past[0]), "_⇥⇥⇥ _⇥ C⇥⇥");
        assert_eq!(r.t.past[0][1].member, None);
    }

    #[test]
    fn when_every_member_in_a_sequence_leaves_it_goes_back_to_in_turn() {
        let mut r = Rig::new(row_rule(&[(0, 2)], Slot::Song), 2);
        let s = r.leave(0);
        assert!(s.reset && s.moved);
        assert_eq!(r.t.rule.sequence.follows, Some(Preset::InTurn));
        assert_eq!(letters(&r.t.rule.sequence.blocks), "B");
        assert_eq!(r.t.round, 2);
        assert_eq!(r.lanes(), "B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn a_following_preset_never_resets() {
        let mut r = Rig::new(preset_rule(Preset::Snake, 2, 1, false, Slot::Song), 2);
        let s = r.leave(1);
        assert!(!s.reset);
        assert_eq!(r.t.rule.sequence.follows, Some(Preset::Snake));
    }

    #[test]
    fn a_member_who_leaves_is_dropped_from_the_saved_change_too() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1), (2, 1)], Slot::Song), 3);
        r.ev(Event::Save {
            rule: row_rule(&[(1, 2), (0, 1)], Slot::Song),
            seed: 3,
        });
        r.leave(1);
        assert_eq!(letters(&r.t.next.as_ref().unwrap().sequence.blocks), "A");
        r.leave(0);
        let next = r.t.next.as_ref().unwrap();
        assert_eq!(next.sequence.follows, Some(Preset::InTurn));
        assert_eq!(letters(&next.sequence.blocks), "C");
    }

    #[test]
    fn the_last_member_leaving_an_empty_room_does_not_panic() {
        let mut r = Rig::new(row_rule(&[(0, 2)], Slot::Song), 1);
        r.leave(0);
        assert_eq!(r.who(), None);
        r.at(1_000);
        r.join(0);
        assert_eq!(r.who(), Some(0));
    }

    // Away and ready.

    #[test]
    fn an_away_member_is_skipped_and_keeps_their_blocks() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 2), (2, 1)], Slot::Song), 3);
        r.drop_conn(1);
        r.ended();
        assert_eq!(r.lanes(), "A✓ B⦸⦸ C·");
        assert_eq!(r.who(), Some(2));
        r.set_ready(1, true);
        r.ended();
        assert_eq!(r.t.round, 2);
        assert_eq!(r.lanes(), "A· B·· C·");
        r.ended();
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn a_member_who_is_back_before_their_block_plays() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        r.set_ready(1, false);
        r.set_ready(1, true);
        r.ended();
        assert_eq!(r.who(), Some(1));
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        r.set_ready(1, false);
        r.ended();
        assert_eq!(show(&r.t.past[0]), "A✓ B⦸");
        assert_eq!(r.lanes(), "A· B·");
        assert_eq!(r.t.round, 2);
    }

    #[test]
    fn later_blocks_of_a_dropped_member_are_skipped_unless_they_are_ready_by_then() {
        let new = || Rig::new(row_rule(&[(1, 1), (0, 1), (1, 1)], Slot::Song), 2);
        let mut r = new();
        r.drop_conn(1);
        assert_eq!(r.lanes(), "B⚡ A· B·");
        r.ended();
        assert_eq!(show(&r.t.past[0]), "B⚡ A✓ B⦸");
        let mut r = new();
        r.drop_conn(1);
        r.set_ready(1, true);
        r.ended();
        assert_eq!(r.lanes(), "B⚡ A✓ B·");
        assert_eq!(r.who(), Some(1));
    }

    #[test]
    fn with_nobody_ready_the_stage_stays_empty_until_one_of_them_is() {
        let roster = vec![(m(0), false), (m(1), false), (m(2), false)];
        let mut r = Rig::with(row_rule(&[(0, 1), (1, 1), (2, 1)], Slot::Song), roster);
        assert_eq!((r.who(), r.t.phase), (None, Phase::Idle));
        assert!(!r.at(1_000).moved);
        assert!(!r.ended().moved);
        assert_eq!(r.lanes(), "A· B· C·");
        let s = r.set_ready(1, true);
        assert!(s.moved);
        assert_eq!(r.lanes(), "A⦸ B· C·");
        assert_eq!(r.who(), Some(1));
        assert_eq!(r.t.since_ms(), Some(1_000));
    }

    #[test]
    fn a_stage_with_nobody_ready_after_a_turn_does_not_spin() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        r.set_ready(1, false);
        r.set_ready(0, false);
        r.ev(Event::Empty);
        assert_eq!(r.who(), None);
        assert_eq!(r.t.round, 2);
        assert_eq!(show(&r.t.past[0]), "A⦸ B⦸");
        for t in 1..50 {
            r.at(t * 250);
        }
        assert_eq!(r.t.round, 2);
        assert_eq!(r.lanes(), "A· B·");
        r.set_ready(1, true);
        assert_eq!(r.lanes(), "A⦸ B·");
    }

    #[test]
    fn a_member_outside_the_sequence_who_becomes_ready_starts_nothing() {
        let roster = vec![(m(0), false), (m(1), true)];
        let mut r = Rig::with(row_rule(&[(0, 1)], Slot::Song), roster);
        assert_eq!(r.who(), None);
        r.set_ready(1, true);
        assert_eq!(r.who(), None);
    }

    // Who is next.

    #[test]
    fn next_up_is_the_next_ready_block_this_round_else_the_next_round() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1), (2, 1)], Slot::Song), 3);
        assert_eq!(r.t.next_up(&r.roster), Some(m(1)));
        r.set_ready(1, false);
        assert_eq!(r.t.next_up(&r.roster), Some(m(2)));
        r.ended();
        assert_eq!(r.who(), Some(2));
        r.set_ready(1, true);
        assert_eq!(r.t.next_up(&r.roster), Some(m(0)));
    }

    // Saving a change.

    #[test]
    fn a_saved_change_plays_from_the_next_round() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        let new = row_rule(&[(1, 2), (0, 1)], Slot::Song);
        r.ev(Event::Save {
            rule: new.clone(),
            seed: 99,
        });
        assert_eq!(r.t.seed, 99);
        assert_eq!(r.t.next, Some(new.clone()));
        assert_eq!(r.lanes(), "A· B·");
        r.ended();
        assert_eq!(r.lanes(), "A✓ B·");
        r.ended();
        assert_eq!(r.t.rule, new);
        assert_eq!(r.t.next, None);
        assert_eq!(r.lanes(), "B·· A·");
        assert_eq!(r.who(), Some(1));
        assert_eq!(show(&r.t.past[0]), "A✓ B✓");
    }

    #[test]
    fn a_saved_change_applies_at_once_to_a_round_nobody_has_played() {
        let roster = vec![(m(0), false), (m(1), false)];
        let mut r = Rig::with(row_rule(&[(0, 1), (1, 1)], Slot::Song), roster);
        let new = row_rule(&[(1, 2), (0, 1)], Slot::Song);
        r.ev(Event::Save {
            rule: new.clone(),
            seed: 5,
        });
        assert_eq!((r.t.rule.clone(), r.t.next.clone()), (new, None));
        assert_eq!(r.lanes(), "B·· A·");
        assert_eq!(r.t.round, 1);
    }

    #[test]
    fn a_saved_rule_that_breaks_a_limit_is_ignored() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        let mut bad = row_rule(&[(0, 1)], Slot::Song);
        bad.long_song_ms = 1;
        r.ev(Event::Save {
            rule: bad,
            seed: 99,
        });
        assert_eq!((r.t.next.clone(), r.t.seed), (None, 7));
    }

    #[test]
    fn a_saved_rule_is_trimmed_to_the_room() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        let s = r.ev(Event::Save {
            rule: row_rule(&[(0, 1), (5, 2)], Slot::Song),
            seed: 1,
        });
        assert!(!s.reset);
        assert_eq!(letters(&r.t.next.as_ref().unwrap().sequence.blocks), "A");
        let s = r.ev(Event::Save {
            rule: row_rule(&[(5, 2)], Slot::Song),
            seed: 1,
        });
        assert!(s.reset);
        assert_eq!(letters(&r.t.next.as_ref().unwrap().sequence.blocks), "A B");
    }

    // Rounds.

    #[test]
    fn a_round_keeps_the_three_rounds_before_it() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1)], Slot::Song), 2);
        for _ in 0..10 {
            r.ended();
        }
        assert_eq!(r.t.round, 6);
        assert_eq!(r.t.past.len(), MAX_PAST_ROUNDS);
        r.ev(Event::Pass);
        assert_eq!(show(&r.t.past[2]), "A✓ B✓");
        assert_eq!(r.lanes(), "A⇥ B·");
    }

    #[test]
    fn a_blank_round_with_one_ready_member_still_moves() {
        let mut r = Rig::new(row_rule(&[(0, 1), (1, 1), (2, 1)], Slot::Song), 3);
        r.set_ready(1, false);
        r.set_ready(2, false);
        r.ended();
        assert_eq!(show(&r.t.past[0]), "A✓ B⦸ C⦸");
        assert_eq!((r.t.round, r.who()), (2, Some(0)));
    }

    // Presets.

    #[test]
    fn presets_fill_the_row() {
        assert_eq!(letters(&fill(Preset::InTurn, &ids(3), 1)), "A B C");
        assert_eq!(letters(&fill(Preset::InTurn, &ids(3), 2)), "AA BB CC");
        assert_eq!(letters(&fill(Preset::Snake, &ids(3), 1)), "A B C C B A");
        assert_eq!(
            letters(&fill(Preset::Snake, &ids(3), 2)),
            "AA BB CC CC BB AA"
        );
    }

    #[test]
    fn snake_for_six_members_at_nine_plays_five_and_comes_back_when_the_room_shrinks() {
        let blocks = fill(Preset::Snake, &ids(6), 9);
        assert_eq!(blocks.len(), 12);
        assert!(blocks.iter().all(|b| b.slots == 5));
        assert_eq!(block_slots(&blocks), 60);
        assert_eq!(fit_each(Preset::Snake, 6), 5);

        let mut r = Rig::new(preset_rule(Preset::Snake, 6, 9, false, Slot::Song), 6);
        assert!(r.t.now.iter().all(|p| p.slots == 5));
        r.leave(5);
        r.leave(4);
        r.leave(3);
        assert_eq!(r.t.rule.sequence.each, 9);
        r.finish_round();
        assert_eq!(r.t.now.len(), 6);
        assert!(r.t.now.iter().all(|p| p.slots == 9));
        assert_eq!(r.t.rule.sequence.each, 9);
    }

    #[test]
    fn fit_each_never_drops_below_one() {
        assert_eq!(fit_each(Preset::Snake, 16), 2);
        assert_eq!(fit_each(Preset::InTurn, 16), 4);
        assert_eq!(fit_each(Preset::InTurn, 0), 9);
        assert_eq!(fit_each(Preset::Snake, 100), 1);
    }

    // The clock.

    #[test]
    fn restart_clock_moves_a_song_turn_to_the_new_hosts_clock() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], Slot::Song), 2);
        assert_eq!(r.t.deadline_ms(), Some(1_800_000));
        r.t.restart_clock(50_000);
        assert_eq!(r.t.since_ms(), Some(50_000));
        assert_eq!(r.t.deadline_ms(), Some(1_850_000));
    }

    #[test]
    fn restart_clock_keeps_the_time_slots_that_passed() {
        let mut r = Rig::new(row_rule(&[(0, 3), (1, 1)], timed(10_000, false)), 2);
        r.at(10_000);
        r.t.restart_clock(100_000);
        r.at(100_000);
        assert_eq!(r.lanes(), "A✓·· B·");
        assert_eq!(r.t.deadline_ms(), Some(120_000));
        r.at(110_000);
        assert_eq!(r.lanes(), "A✓✓· B·");
        r.at(120_000);
        assert!(matches!(r.t.phase, Phase::Finishing { .. }));
        r.t.restart_clock(200_000);
        assert_eq!(r.t.deadline_ms(), Some(200_000 + 600_000));
        r.now = 200_000;
        r.audit();
    }

    // Limits.

    fn limit_rig() -> (Turns, Vec<MemberIdx>) {
        let roster = room(3);
        let t = Turns::new(
            preset_rule(Preset::InTurn, 3, 2, false, Slot::Song),
            1,
            &roster,
            0,
        );
        (t, ids(3))
    }

    #[test]
    fn check_accepts_what_the_reducer_makes() {
        let (t, members) = limit_rig();
        assert_eq!(t.check(&members), Ok(()));
    }

    #[test]
    fn check_refuses_every_value_past_a_limit() {
        let (good, members) = limit_rig();
        let bad = |edit: &dyn Fn(&mut Turns)| {
            let mut t = good.clone();
            edit(&mut t);
            assert!(t.check(&members).is_err());
        };
        bad(&|t| t.rule.sequence.each = 0);
        bad(&|t| t.rule.sequence.each = 10);
        bad(&|t| t.rule.sequence.blocks[0].slots = 0);
        bad(&|t| t.rule.sequence.blocks[0].slots = 10);
        bad(&|t| t.rule.sequence.blocks[0].member = m(9));
        bad(&|t| {
            t.rule.sequence.blocks = vec![
                Block {
                    member: m(0),
                    slots: 9
                };
                8
            ];
        });
        bad(&|t| {
            t.rule.slot = Slot::Time {
                ms: MIN_TURN_MS - 1,
                cut: false,
            }
        });
        bad(&|t| {
            t.rule.slot = Slot::Time {
                ms: MAX_TURN_MS + 1,
                cut: false,
            }
        });
        bad(&|t| t.rule.long_song_ms = MIN_LONG_SONG_MS - 1);
        bad(&|t| t.rule.long_song_ms = MAX_LONG_SONG_MS + 1);
        bad(&|t| t.next = Some(row_rule(&[(7, 1)], Slot::Song)));
        bad(&|t| {
            t.rule.sequence.follows = None;
            t.rule.sequence.blocks.clear();
        });
        bad(&|t| t.round = 0);
        bad(&|t| t.at = 4);
        bad(&|t| t.now[0].member = Some(m(9)));
        bad(&|t| t.now[0].slots = 0);
        bad(&|t| t.now[0].marks = vec![Mark::Ended; 3]);
        bad(&|t| {
            let round = t.now.clone();
            t.past = vec![round; 4];
        });
        bad(&|t| {
            let mut round = t.now.clone();
            round[0].member = Some(m(9));
            t.past = vec![round];
        });
        bad(&|t| {
            t.now = vec![
                Played {
                    member: Some(m(0)),
                    slots: 9,
                    marks: vec![]
                };
                8
            ];
        });
        bad(&|t| {
            t.phase = Phase::Timed {
                since_ms: 0,
                skipped: false,
            }
        });
        bad(&|t| t.now[0].marks = vec![Mark::Ended; 2]);
        bad(&|t| t.now[0].member = None);
        let mut t = good.clone();
        t.past = vec![t.now.clone(); 3];
        t.now[0].member = None;
        t.phase = Phase::Idle;
        assert_eq!(t.check(&members), Ok(()));
    }

    #[test]
    fn a_rule_alone_is_checked_for_an_intent() {
        let members = ids(2);
        assert_eq!(
            row_rule(&[(0, 9), (1, 1)], Slot::Song).check(&members),
            Ok(())
        );
        assert!(row_rule(&[], Slot::Song).check(&members).is_err());
        assert!(row_rule(&[(2, 1)], Slot::Song).check(&members).is_err());
        assert!(
            row_rule(&[(0, 1)], timed(5_000, true))
                .check(&members)
                .is_err()
        );
    }

    #[test]
    fn the_state_fits_a_control_frame_with_room_to_spare() {
        let members = ids(16);
        let full = |marks: usize| Played {
            member: Some(m(0)),
            slots: 1,
            marks: vec![Mark::Ended; marks],
        };
        let t = Turns {
            rule: TurnRule {
                sequence: Sequence {
                    blocks: vec![
                        Block {
                            member: m(0),
                            slots: 1
                        };
                        64
                    ],
                    follows: None,
                    each: 1,
                    shuffle: true,
                },
                slot: Slot::Song,
                long_song_ms: DEFAULT_LONG_SONG_MS,
            },
            next: None,
            seed: u64::MAX,
            round: 4,
            now: vec![full(1); 64],
            at: 3,
            past: vec![vec![full(1); 64]; 3],
            phase: Phase::Songs { since_ms: u64::MAX },
        };
        assert_eq!(t.check(&members), Err(limit("turn on stage")));
        let bytes = postcard::to_stdvec(&t).unwrap();
        assert!(bytes.len() < 1536, "{} bytes", bytes.len());
        let back: Turns = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(back, t);
    }

    // Properties.

    fn arb_row(n: u8, blocks: usize, max_slots: u8) -> impl Strategy<Value = Vec<(u8, u8)>> {
        proptest::collection::vec((0..n, 1..=max_slots), 1..=blocks)
    }

    /// Plays all-ready `Ended` songs until `rounds` rounds are over, and returns them.
    fn play_rounds(r: &mut Rig, rounds: usize) -> Vec<Vec<Played>> {
        let mut done = Vec::new();
        let mut seen = r.t.round;
        for _ in 0..2_000 {
            if done.len() >= rounds || r.who().is_none() {
                break;
            }
            r.ended();
            if r.t.round != seen {
                seen = r.t.round;
                done.push(r.t.past.last().unwrap().clone());
            }
        }
        done
    }

    fn sorted(round: &[Played]) -> Vec<(Option<MemberIdx>, u8)> {
        let mut v: Vec<_> = round.iter().map(|p| (p.member, p.slots)).collect();
        v.sort();
        v
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn a_member_who_stays_ready_plays_every_block_in_one_round(
            n in 1u8..=8,
            row in arb_row(8, 12, 4),
            ready in proptest::collection::vec(any::<bool>(), 8),
        ) {
            let row: Vec<(u8, u8)> = row.into_iter().map(|(i, s)| (i % n, s)).collect();
            let roster: Vec<_> = (0..n).map(|i| (m(i), ready[usize::from(i)])).collect();
            let mut r = Rig::with(row_rule(&row, Slot::Song), roster);
            let rounds = play_rounds(&mut r, 2);
            if (0..n).any(|i| ready[usize::from(i)] && row.iter().any(|b| b.0 == i)) {
                prop_assert_eq!(rounds.len(), 2);
            } else {
                prop_assert_eq!(r.who(), None);
            }
            for round in rounds {
                prop_assert_eq!(round.len(), row.len());
                for (p, &(i, slots)) in round.iter().zip(&row) {
                    prop_assert_eq!(p.member, Some(m(i)));
                    prop_assert_eq!(p.slots, slots);
                    let mark = if ready[usize::from(i)] { Mark::Ended } else { Mark::Absent };
                    prop_assert_eq!(&p.marks, &vec![mark; usize::from(slots)]);
                }
            }
        }

        #[test]
        fn a_snake_in_a_fixed_room_gives_every_member_the_same_slots_each_round(
            n in 1u8..=16,
            each in 1u8..=9,
        ) {
            let mut r = Rig::new(preset_rule(Preset::Snake, n, each, false, Slot::Song), n);
            let rounds = play_rounds(&mut r, 3);
            prop_assert_eq!(rounds.len(), 3);
            let want = 2 * usize::from(each.min(fit_each(Preset::Snake, usize::from(n))));
            for round in rounds {
                for i in 0..n {
                    let got: usize = round
                        .iter()
                        .filter(|p| p.member == Some(m(i)))
                        .map(|p| usize::from(p.slots))
                        .sum();
                    prop_assert_eq!(got, want);
                }
                prop_assert!(round.iter().all(|p| p.marks.len() == usize::from(p.slots)));
            }
        }

        #[test]
        fn a_preset_fits_64_slots_and_gives_every_member_a_block(
            n in 1usize..=16,
            each in 1u8..=9,
            snake in any::<bool>(),
        ) {
            let preset = if snake { Preset::Snake } else { Preset::InTurn };
            let members = ids(n as u8);
            let blocks = fill(preset, &members, each);
            prop_assert!(block_slots(&blocks) <= MAX_SEQUENCE_SLOTS);
            let mut counts = Vec::new();
            for &member in &members {
                let mine: Vec<_> = blocks.iter().filter(|b| b.member == member).collect();
                prop_assert!(!mine.is_empty());
                counts.push(mine.iter().map(|b| usize::from(b.slots)).sum::<usize>());
            }
            prop_assert!(counts.windows(2).all(|w| w[0] == w[1]));
            let seq = Sequence::preset(preset, &members, each, false);
            prop_assert_eq!(seq.check(&members), Ok(()));
        }

        #[test]
        fn every_shuffled_round_plays_the_rows_blocks_and_never_repeats_across_rounds(
            n in 1u8..=6,
            row in arb_row(6, 10, 3),
            seed in any::<u64>(),
            follow in any::<bool>(),
        ) {
            let row: Vec<(u8, u8)> = row.into_iter().map(|(i, s)| (i % n, s)).collect();
            let rule = if follow {
                preset_rule(Preset::Snake, n, 2, true, Slot::Song)
            } else {
                let mut rule = row_rule(&row, Slot::Song);
                rule.sequence.shuffle = true;
                rule
            };
            let want = sorted(&to_played(round_blocks(
                &Sequence { shuffle: false, ..rule.sequence.clone() },
                &ids(n),
                1,
                seed,
                None,
            )));
            let roster = room(n);
            let mut r = Rig { t: Turns::new(rule.clone(), seed, &roster, 0), roster: roster.clone(), now: 0 };
            let mut twin = Rig { t: Turns::new(rule, seed, &roster, 0), roster, now: 0 };
            let rounds = play_rounds(&mut r, 6);
            prop_assert_eq!(&rounds, &play_rounds(&mut twin, 6));
            for w in rounds.windows(2) {
                if want.iter().any(|b| b.0 != want[0].0) {
                    prop_assert_ne!(w[0].last().unwrap().member, w[1].first().unwrap().member);
                }
            }
            for round in &rounds {
                prop_assert_eq!(sorted(round), want.clone());
            }
        }
    }

    // Random rooms and events.

    #[derive(Debug, Clone)]
    enum Op {
        Tick(u64),
        Over(u8),
        Stalled,
        Pass,
        Stopped,
        Empty,
        Drop(u8),
        Leave(u8),
        Join,
        Toggle(u8),
        Save {
            preset: u8,
            each: u8,
            shuffle: bool,
            row: Vec<(u8, u8)>,
            slot: u8,
            ms: u64,
            long: u32,
            seed: u64,
        },
    }

    fn arb_op(max_dt: u64) -> impl Strategy<Value = Op> {
        prop_oneof![
            8 => (0..=max_dt).prop_map(Op::Tick),
            6 => (0u8..3).prop_map(Op::Over),
            1 => Just(Op::Stalled),
            1 => Just(Op::Pass),
            1 => Just(Op::Stopped),
            1 => Just(Op::Empty),
            2 => any::<u8>().prop_map(Op::Drop),
            2 => any::<u8>().prop_map(Op::Leave),
            3 => Just(Op::Join),
            3 => any::<u8>().prop_map(Op::Toggle),
            2 => (
                0u8..3,
                1u8..=9,
                any::<bool>(),
                proptest::collection::vec((any::<u8>(), 1u8..=9), 1..=20),
                0u8..3,
                MIN_TURN_MS..=120_000u64,
                MIN_LONG_SONG_MS..=MAX_LONG_SONG_MS,
                any::<u64>(),
            )
                .prop_map(|(preset, each, shuffle, row, slot, ms, long, seed)| Op::Save {
                    preset, each, shuffle, row, slot, ms, long, seed
                }),
        ]
    }

    fn apply(r: &mut Rig, op: Op) {
        let len = r.roster.len();
        let pick = |x: u8| r.roster[usize::from(x) % len].0.0;
        match op {
            Op::Tick(dt) => {
                r.at(r.now + dt);
            }
            Op::Over(k) => {
                r.song([Over::Ended, Over::Skipped, Over::Limit][usize::from(k)]);
            }
            Op::Stalled => {
                r.ev(Event::Stalled);
            }
            Op::Pass => {
                r.ev(Event::Pass);
            }
            Op::Stopped => {
                r.ev(Event::Stopped);
            }
            Op::Empty => {
                r.ev(Event::Empty);
            }
            Op::Drop(x) if len > 0 => {
                let i = pick(x);
                r.drop_conn(i);
            }
            Op::Leave(x) if len > 0 => {
                let i = pick(x);
                r.leave(i);
            }
            Op::Join if len < MAX_MEMBERS_FOR_TESTS => {
                let i = (0..16)
                    .find(|i| r.roster.iter().all(|r| r.0 != m(*i)))
                    .unwrap();
                r.join(i);
            }
            Op::Toggle(x) if len > 0 => {
                let i = pick(x);
                let on = r.roster.iter().find(|r| r.0 == m(i)).unwrap().1;
                r.set_ready(i, !on);
            }
            Op::Save {
                preset,
                each,
                shuffle,
                row,
                slot,
                ms,
                long,
                seed,
            } if len > 0 => {
                let members: Vec<MemberIdx> = r.roster.iter().map(|r| r.0).collect();
                let slot = match slot {
                    0 => Slot::Song,
                    1 => Slot::Time { ms, cut: true },
                    _ => Slot::Time { ms, cut: false },
                };
                let sequence = match preset {
                    0 => Sequence::preset(Preset::InTurn, &members, each, shuffle),
                    1 => Sequence::preset(Preset::Snake, &members, each, shuffle),
                    _ => {
                        let mut blocks = Vec::new();
                        for (x, slots) in row {
                            let b = Block {
                                member: members[usize::from(x) % len],
                                slots,
                            };
                            if block_slots(&blocks) + usize::from(slots) <= MAX_SEQUENCE_SLOTS {
                                blocks.push(b);
                            }
                        }
                        Sequence {
                            blocks,
                            follows: None,
                            each,
                            shuffle,
                        }
                    }
                };
                r.ev(Event::Save {
                    rule: TurnRule {
                        sequence,
                        slot,
                        long_song_ms: long,
                    },
                    seed,
                });
            }
            _ => {
                r.ev(Event::Ready);
            }
        }
    }

    const MAX_MEMBERS_FOR_TESTS: usize = 16;

    fn sim(
        n: u8,
        ready: &[bool],
        rule_op: Op,
        seed: u64,
        ops: Vec<Op>,
    ) -> Result<(), TestCaseError> {
        let roster: Vec<_> = (0..n).map(|i| (m(i), ready[usize::from(i)])).collect();
        let first = TurnRule::in_turn(Slot::Song, &ids(n));
        let mut r = Rig {
            t: Turns::new(first, seed, &roster, 0),
            roster,
            now: 0,
        };
        apply(&mut r, rule_op);
        for op in ops {
            apply(&mut r, op);
            let on = r.t.now.get(usize::from(r.t.at));
            if r.who().is_some() {
                let p = on.unwrap();
                prop_assert!(p.marks.len() < usize::from(p.slots));
                prop_assert!(r.t.marked() + r.t.slots_left() == p.slots);
            }
            for round in &r.t.past {
                prop_assert!(round.iter().all(|p| p.marks.len() == usize::from(p.slots)));
            }
        }
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn turns_end_within_one_tick_of_their_deadline_and_state_stays_in_limits(
            n in 0u8..=16,
            ready in proptest::collection::vec(any::<bool>(), 16),
            first in arb_op(0),
            seed in any::<u64>(),
            ops in proptest::collection::vec(arb_op(250), 1..120),
        ) {
            sim(n, &ready, first, seed, ops)?;
        }

        #[test]
        fn random_events_with_long_gaps_never_panic_and_keep_the_state_in_limits(
            n in 0u8..=16,
            ready in proptest::collection::vec(any::<bool>(), 16),
            first in arb_op(0),
            seed in any::<u64>(),
            ops in proptest::collection::vec(arb_op(120_000), 1..120),
        ) {
            sim(n, &ready, first, seed, ops)?;
        }
    }
}

//! Speech bubbles over the aliens: what a member's alien says, the canned lines, and the rules
//! that keep a room from getting talkative.
//!
//! An alien says one of four things ([`Say`]): a few words its member typed ([`Words`]), a canned
//! quip about the music ([`Quip`]), a canned answer to another alien ([`Reply`]), or a reaction
//! ([`Reaction`]). Only typed words travel as text, and decoding cleans and limits them. Quips,
//! replies and reactions travel as small ids, and every app shows the line from its own table
//! ([`QUIPS`], [`REPLIES`]), so a peer cannot put words in an alien's mouth through them.
//!
//! Quips and replies are automatic: an alien says them on its own. Two parts keep them rare, and
//! both are rules here, not tuning:
//! - The host's [`Floor`] decides what the room shows. It allows one automatic exchange (a quip,
//!   or a reply to typed words) every [`AUTO_GAP_MS`], one automatic bubble per member every
//!   [`AUTO_MEMBER_EVERY_MS`], one answer per bubble and never an answer to an answer, and never
//!   two automatic bubbles on screen at once. Typed words wait [`TYPED_EVERY_MS`] per member.
//! - Each member's [`Quipper`] decides when its own alien speaks, by its [`Temperament`]: it
//!   draws from a random value it is given, and stays quiet near another alien's quip.
//!
//! The module is pure: time is `now_ms`, every random draw comes in as an argument.

use std::collections::{HashMap, VecDeque};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_segmentation::UnicodeSegmentation;

use crate::ids::{MemberIdx, PeerId};
use crate::temper::Temperament;
use crate::wire::{MAX_COUNT, Version, breaks_text, is_ignorable};

pub mod ear;
#[cfg(test)]
mod legacy;
mod lines;
pub mod scene;
pub use lines::{QUIPS, REPLIES};

/// The most a member may type for one bubble, in grapheme clusters (what a reader counts as one
/// character, so an emoji with skin tone or a family is one).
pub const MAX_WORDS_GRAPHEMES: usize = 40;
/// The most typed words may take on the wire, in bytes, before cleaning: 40 of the longest common
/// emoji sequences fit.
pub const MAX_WORDS_BYTES: usize = 1024;
/// The most code points one grapheme cluster of typed words may hold. A kiss with two skin tones
/// takes 10 and a tag flag 7; past this it is a pile of stacked marks that would paint over the
/// member list.
pub const MAX_GRAPHEME_CHARS: usize = 12;
/// How long a bubble shows.
pub const BUBBLE_MS: u64 = 7_000;
/// How often one member may type a bubble.
pub const TYPED_EVERY_MS: u64 = 5_000;
/// The least time between two automatic exchanges in a room. An exchange is a quip and at most
/// one reply to it, or a reply to typed words.
pub const AUTO_GAP_MS: u64 = 30_000;
/// The least time between two automatic bubbles of one member.
pub const AUTO_MEMBER_EVERY_MS: u64 = 120_000;
/// A reply comes once the bubble it answers has gone, and within this long after.
pub const REPLY_WINDOW_MS: u64 = 6_000;
/// Reactions a member may send at once, and how often one more comes back.
pub const REACT_BURST: u32 = 3;
pub const REACT_EVERY_MS: u64 = 2_000;

/// Words a member typed, cleaned and checked: 1 to [`MAX_WORDS_GRAPHEMES`] grapheme clusters of
/// at most [`MAX_GRAPHEME_CHARS`] code points each, on one line. Show them as plain, isolated text (`<bdi>`), never as markup, and never log them.
#[derive(Clone, PartialEq, Eq)]
pub struct Words(String);

impl Words {
    /// Cleans `raw` as decoding does: line breaks and tabs become spaces, other control
    /// characters, line and paragraph separators and bidi embeddings, overrides and isolates go,
    /// runs of spaces become one, and the ends are trimmed. None when nothing visible is left (only
    /// spaces and characters that draw nothing), when `raw` or the result is too long, or when one
    /// character stacks too many marks.
    pub fn new(raw: &str) -> Option<Words> {
        if raw.len() > MAX_WORDS_BYTES {
            return None;
        }
        let kept: String = raw
            .chars()
            .filter_map(|c| match c {
                '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
                c if c.is_control() || breaks_text(c) => None,
                c => Some(c),
            })
            .collect();
        let words = kept.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut n = 0;
        for g in words.graphemes(true) {
            n += 1;
            if n > MAX_WORDS_GRAPHEMES || g.chars().nth(MAX_GRAPHEME_CHARS).is_some() {
                return None;
            }
        }
        // A braille blank draws nothing too: it is the usual "invisible character" to paste.
        let visible = words
            .chars()
            .any(|c| !is_ignorable(c) && !c.is_whitespace() && c != '\u{2800}');
        (visible && n >= 1).then_some(Words(words))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// How many grapheme clusters, which is what the UI and the CLI may show of typed words.
    pub fn len(&self) -> usize {
        self.0.graphemes(true).count()
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

/// Never the text: a log line must not carry what a member typed.
impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Words({} graphemes)", self.len())
    }
}

impl Serialize for Words {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Words {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Words::new(&raw).ok_or_else(|| D::Error::custom("words empty or too long"))
    }
}

/// What in the music, on the stage or in the room gives an alien something to say. Append only:
/// a cue's place is its id on the wire. [`scene::Scene`] tells which one a change is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Cue {
    /// The song on stage changed.
    SongChange,
    /// The stage just emptied.
    StageEmpty,
    /// A quiet passage, against the song's running level.
    Quiet,
    /// A loud passage, against the song's running level.
    Loud,
    /// Many onsets a second.
    Fast,
    /// Few onsets a second.
    Slow,
    /// The first song this alien hears in the room.
    FirstSong,
    /// A song plays again: a queued track's repeat, or a share's song from earlier.
    Repeat,
    /// The song before ended early: a queued track well before its length, or a share's song
    /// within seconds.
    Skip,
    /// The queued track that starts is the last one queued.
    LastSong,
    /// Open mode: a queue ran out, and the stage waits for anyone to claim it.
    StageFree,
    /// Open mode: another member took the stage.
    Takeover,
    /// Round robin passed the stage to another member.
    NewTurn,
    /// Elected mode: the votes put another stream on stage.
    Voted,
    /// Most of the room loves the song on stage.
    Crowd,
    /// This alien's member loves the song on stage.
    Loved,
    /// The share on stage paused its song.
    Paused,
    /// The track on stage plays faster.
    SpeedUp,
    /// The track on stage plays slower.
    SlowDown,
    /// The track on stage got more bass.
    Bass,
    /// The track on stage got more reverb.
    Reverb,
    /// The track on stage changed its pitch.
    Pitch,
    /// The track on stage was set to play again.
    Looped,
    /// A member joined, [`scene::GREET_AFTER_MS`] ago.
    Join,
    /// A member left.
    Leave,
    /// The room has a new host.
    HostChange,
    /// The room's mode changed.
    ModeChange,
    /// A song starts late at night, by this member's clock: once a night.
    LateNight,
    /// One song has played for [`scene::LONG_SONG_MS`].
    LongSong,
    /// Music plays, and nobody said anything for [`scene::LULL_MS`].
    Lull,
    /// The stage stayed empty for [`scene::LONG_EMPTY_MS`].
    LongEmpty,
}

impl Cue {
    pub const COUNT: usize = 31;
    pub const ALL: [Cue; Cue::COUNT] = [
        Cue::SongChange,
        Cue::StageEmpty,
        Cue::Quiet,
        Cue::Loud,
        Cue::Fast,
        Cue::Slow,
        Cue::FirstSong,
        Cue::Repeat,
        Cue::Skip,
        Cue::LastSong,
        Cue::StageFree,
        Cue::Takeover,
        Cue::NewTurn,
        Cue::Voted,
        Cue::Crowd,
        Cue::Loved,
        Cue::Paused,
        Cue::SpeedUp,
        Cue::SlowDown,
        Cue::Bass,
        Cue::Reverb,
        Cue::Pitch,
        Cue::Looped,
        Cue::Join,
        Cue::Leave,
        Cue::HostChange,
        Cue::ModeChange,
        Cue::LateNight,
        Cue::LongSong,
        Cue::Lull,
        Cue::LongEmpty,
    ];

    /// This cue's canned lines, each with its feeling.
    pub fn lines(self) -> &'static [(Feeling, &'static str)] {
        QUIPS[self as usize]
    }

    /// How an alien of `temper` splits its quips about this cue by feeling: each feeling with
    /// lines here, in `Feeling::ALL` order, and its share of their weight. The shares add up to one.
    pub fn shares(self, temper: &Temperament) -> Vec<(Feeling, f64)> {
        let weight = |f: Feeling| -> u64 {
            let lines = self.lines().iter().filter(|l| l.0 == f).count() as u64;
            lines * u64::from(temper.weight(f))
        };
        let total: u64 = Feeling::ALL.iter().map(|&f| weight(f)).sum();
        Feeling::ALL
            .iter()
            .filter(|&&f| weight(f) > 0)
            .map(|&f| (f, weight(f) as f64 / total as f64))
            .collect()
    }

    /// One of this cue's quips, drawn with `draw` as an alien of `temper` draws when the room has
    /// shown none of them lately.
    pub fn sample(self, temper: &Temperament, draw: u32) -> Quip {
        let feelings: Vec<Feeling> = self.lines().iter().map(|l| l.0).collect();
        let line = weighted(&feelings, temper, draw);
        Quip {
            cue: self,
            line: u8::try_from(line).unwrap_or(0),
        }
    }

    /// The cue's name, as serde spells it.
    pub fn name(self) -> &'static str {
        [
            "songChange",
            "stageEmpty",
            "quiet",
            "loud",
            "fast",
            "slow",
            "firstSong",
            "repeat",
            "skip",
            "lastSong",
            "stageFree",
            "takeover",
            "newTurn",
            "voted",
            "crowd",
            "loved",
            "paused",
            "speedUp",
            "slowDown",
            "bass",
            "reverb",
            "pitch",
            "looped",
            "join",
            "leave",
            "hostChange",
            "modeChange",
            "lateNight",
            "longSong",
            "lull",
            "longEmpty",
        ][self as usize]
    }

    /// A new song starts: the cues an alien is likeliest to speak on.
    pub fn starts_song(self) -> bool {
        matches!(
            self,
            Cue::SongChange
                | Cue::FirstSong
                | Cue::Repeat
                | Cue::Skip
                | Cue::LastSong
                | Cue::Takeover
                | Cue::NewTurn
                | Cue::Voted
                | Cue::LateNight
        )
    }
}

/// How a bubble says what it says: a canned line carries the one it was written in, typed words
/// the one their sender picked, and a reaction none (`Plain`). Its byte is its wire form, and a
/// byte this build does not know reads as `Plain`, so a newer build's feeling never fails a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
#[repr(u8)]
pub enum Feeling {
    #[default]
    Plain = 0,
    Excited = 1,
    Chill = 2,
    Smug = 3,
    Confused = 4,
    Wholesome = 5,
    Weird = 6,
}

impl Feeling {
    pub const ALL: [Feeling; 7] = [
        Feeling::Plain,
        Feeling::Excited,
        Feeling::Chill,
        Feeling::Smug,
        Feeling::Confused,
        Feeling::Wholesome,
        Feeling::Weird,
    ];

    /// The name the UI and the CLI use.
    pub fn name(self) -> &'static str {
        match self {
            Feeling::Plain => "plain",
            Feeling::Excited => "excited",
            Feeling::Chill => "chill",
            Feeling::Smug => "smug",
            Feeling::Confused => "confused",
            Feeling::Wholesome => "wholesome",
            Feeling::Weird => "weird",
        }
    }

    pub fn named(name: &str) -> Option<Feeling> {
        Feeling::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Total: a byte no feeling has is `Plain`.
    pub fn from_byte(b: u8) -> Feeling {
        Feeling::ALL
            .into_iter()
            .find(|f| *f as u8 == b)
            .unwrap_or(Feeling::Plain)
    }
}

impl From<u8> for Feeling {
    fn from(b: u8) -> Feeling {
        Feeling::from_byte(b)
    }
}

impl From<Feeling> for u8 {
    fn from(f: Feeling) -> u8 {
        f as u8
    }
}

/// The feeling a bubble shows: typed words take the one their sender picked (`typed`), a quip or
/// an answer its line's own, and a reaction none.
pub fn feeling_of(say: &Say, typed: Feeling) -> Feeling {
    match say {
        Say::Typed(_) => typed,
        Say::Quip(q) => q.feeling(),
        Say::Reply(r) => r.feeling(),
        Say::React(_) => Feeling::Plain,
    }
}

/// What a canned answer suits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Any bubble it may answer: typed words or any quip.
    Any,
    /// Typed words.
    Typed,
    /// A quip about a new song: any cue that [`Cue::starts_song`].
    Song,
    /// A quip about this cue.
    Cue(Cue),
}

impl Fit {
    /// Whether this answer suits what it would answer: typed words (`None`) or a quip about a cue.
    pub fn suits(self, answers: Option<Cue>) -> bool {
        match (self, answers) {
            (Fit::Any, _) => true,
            (Fit::Typed, None) => true,
            (Fit::Song, Some(c)) => c.starts_song(),
            (Fit::Cue(f), Some(c)) => f == c,
            (Fit::Typed, Some(_)) | (Fit::Song | Fit::Cue(_), None) => false,
        }
    }
}

/// A canned quip: a cue and the index of one of its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "(Cue, u8)", into = "(Cue, u8)")]
pub struct Quip {
    cue: Cue,
    line: u8,
}

impl Quip {
    pub fn new(cue: Cue, line: u8) -> Option<Quip> {
        (usize::from(line) < cue.lines().len()).then_some(Quip { cue, line })
    }

    pub fn cue(self) -> Cue {
        self.cue
    }

    pub fn text(self) -> &'static str {
        self.cue.lines()[usize::from(self.line)].1
    }

    pub fn feeling(self) -> Feeling {
        self.cue.lines()[usize::from(self.line)].0
    }
}

impl TryFrom<(Cue, u8)> for Quip {
    type Error = &'static str;
    fn try_from((cue, line): (Cue, u8)) -> Result<Quip, &'static str> {
        Quip::new(cue, line).ok_or("no such quip")
    }
}

impl From<Quip> for (Cue, u8) {
    fn from(q: Quip) -> (Cue, u8) {
        (q.cue, q.line)
    }
}

/// A canned answer to the bubble with id `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "(u64, u16)", into = "(u64, u16)")]
pub struct Reply {
    to: u64,
    line: u16,
}

impl Reply {
    /// None for a line past the table, or an id no floor reaches (past [`MAX_COUNT`], which a
    /// JavaScript number still holds exactly).
    pub fn new(to: u64, line: u16) -> Option<Reply> {
        (to <= MAX_COUNT && usize::from(line) < REPLIES.len()).then_some(Reply { to, line })
    }

    /// The id of the bubble this answers.
    pub fn to(self) -> u64 {
        self.to
    }

    pub fn text(self) -> &'static str {
        REPLIES[usize::from(self.line)].2
    }

    pub fn feeling(self) -> Feeling {
        REPLIES[usize::from(self.line)].1
    }
}

impl TryFrom<(u64, u16)> for Reply {
    type Error = &'static str;
    fn try_from((to, line): (u64, u16)) -> Result<Reply, &'static str> {
        Reply::new(to, line).ok_or("no such reply")
    }
}

impl From<Reply> for (u64, u16) {
    fn from(r: Reply) -> (u64, u16) {
        (r.to, r.line)
    }
}

/// An alien-themed reaction that pops over the sender's alien.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Reaction {
    Alien,
    Ufo,
    Planet,
    Comet,
    Galaxy,
    Invader,
    Telescope,
    Potion,
    /// A saucer that lifts the alien up in its beam: animated.
    TractorBeam,
    /// A saucer that zips past: animated.
    Flyby,
    /// The alien's head bangs to the beat. Since `audiomosh/28`.
    Headbang,
    /// The alien reels, stars circling its head. Since `audiomosh/28`.
    Dizzy,
    /// The alien jumps up and cheers. Since `audiomosh/28`.
    Hype,
}

impl Reaction {
    pub const ALL: [Reaction; 13] = [
        Reaction::Alien,
        Reaction::Ufo,
        Reaction::Planet,
        Reaction::Comet,
        Reaction::Galaxy,
        Reaction::Invader,
        Reaction::Telescope,
        Reaction::Potion,
        Reaction::TractorBeam,
        Reaction::Flyby,
        Reaction::Headbang,
        Reaction::Dizzy,
        Reaction::Hype,
    ];

    /// The first version that knows this reaction. A reaction keeps its index for good, and a
    /// peer on an older version never gets one it does not know (see [`Say::since`]).
    pub fn since(self) -> Version {
        match self {
            Reaction::Alien
            | Reaction::Ufo
            | Reaction::Planet
            | Reaction::Comet
            | Reaction::Galaxy
            | Reaction::Invader
            | Reaction::Telescope
            | Reaction::Potion
            | Reaction::TractorBeam
            | Reaction::Flyby => Version::V20,
            Reaction::Headbang | Reaction::Dizzy | Reaction::Hype => Version::V28,
        }
    }

    /// The reaction's name, as serde spells it.
    pub fn name(self) -> &'static str {
        [
            "alien",
            "ufo",
            "planet",
            "comet",
            "galaxy",
            "invader",
            "telescope",
            "potion",
            "tractorBeam",
            "flyby",
            "headbang",
            "dizzy",
            "hype",
        ][self as usize]
    }

    /// The reaction named `name`, as serde spells it.
    pub fn named(name: &str) -> Option<Reaction> {
        Reaction::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// What an alien says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Say {
    Typed(Words),
    Quip(Quip),
    Reply(Reply),
    React(Reaction),
}

impl Say {
    /// A quip or a reply: something an alien said on its own.
    pub fn is_automatic(&self) -> bool {
        matches!(self, Say::Quip(_) | Say::Reply(_))
    }

    /// The first version that knows this bubble. A line keeps its index for good, and the quips
    /// and answers past 0.4.0's came with `audiomosh/22`, so a peer on an older version never
    /// gets one (see [`crate::wire::Message::since`]).
    pub fn since(&self) -> Version {
        let known = match self {
            Say::Typed(_) => true,
            Say::React(r) => return r.since(),
            Say::Quip(q) => lines::V20_QUIPS
                .get(q.cue as usize)
                .is_some_and(|&n| usize::from(q.line) < n),
            Say::Reply(r) => usize::from(r.line) < lines::V20_REPLIES,
        };
        if known { Version::V20 } else { Version::V22 }
    }
}

/// A bubble the room shows: its id, which the host numbers, the member whose alien says it, which
/// the host stamps from the connection, and what it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub id: u64,
    pub from: MemberIdx,
    pub say: Say,
}

/// Why the host's floor kept a bubble from the room. The host drops it without a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Hush {
    #[error("the member spoke too recently")]
    TooSoon,
    #[error("another alien spoke on its own too recently")]
    RoomBusy,
    #[error("the bubble it answers is not the last one, or cannot be answered")]
    NotAnswerable,
    #[error("the bubble it answers was answered already")]
    Answered,
    #[error("an alien does not answer itself")]
    OwnBubble,
    #[error("the bubble it answers is still showing")]
    Early,
    #[error("the bubble it answers is long gone")]
    Late,
}

/// The bubble the next reply may answer.
#[derive(Debug, Clone, Copy)]
struct Open {
    id: u64,
    from: MemberIdx,
    at_ms: u64,
    /// A quip, so its reply belongs to its exchange. Typed words start none.
    quip: bool,
    answered: bool,
}

/// One member's limits, held for the peer that holds the index, like the intent buckets.
#[derive(Debug, Clone, Copy)]
struct Lane {
    peer: PeerId,
    typed_ms: Option<u64>,
    auto_ms: Option<u64>,
    react_credit: u32,
    react_since_ms: u64,
}

impl Lane {
    fn new(peer: PeerId, now_ms: u64) -> Lane {
        Lane {
            peer,
            typed_ms: None,
            auto_ms: None,
            react_credit: REACT_BURST,
            react_since_ms: now_ms,
        }
    }

    fn react(&mut self, now_ms: u64) -> bool {
        let earned = now_ms.saturating_sub(self.react_since_ms) / REACT_EVERY_MS;
        if earned > 0 {
            let credit = u64::from(self.react_credit) + earned;
            self.react_credit = credit.min(u64::from(REACT_BURST)) as u32;
            self.react_since_ms = if self.react_credit == REACT_BURST {
                now_ms
            } else {
                self.react_since_ms + earned * REACT_EVERY_MS
            };
        }
        if self.react_credit == 0 {
            return false;
        }
        if self.react_credit == REACT_BURST {
            self.react_since_ms = now_ms;
        }
        self.react_credit -= 1;
        true
    }
}

fn after(last: Option<u64>, every: u64, now_ms: u64) -> bool {
    last.is_none_or(|t| now_ms >= t.saturating_add(every))
}

/// The index of one of `feelings`, drawn with `draw`, each as likely as its weight says. An item
/// of weight `w` takes a place in each of the first `w` rounds, and every round lists the items
/// that still have weight left, in order. So when every item weighs the same, `draw` picks
/// `draw % feelings.len()`, as an unweighted draw does.
fn weighted(feelings: &[Feeling], temper: &Temperament, draw: u32) -> usize {
    let weights: Vec<u32> = feelings.iter().map(|&f| temper.weight(f)).collect();
    let total: u64 = weights.iter().map(|&w| u64::from(w)).sum();
    let mut at = u64::from(draw).checked_rem(total).unwrap_or(0);
    for round in 0..weights.iter().copied().max().unwrap_or(0) {
        let mut left = (0..weights.len()).filter(|&i| weights[i] > round);
        let count = left.clone().count() as u64;
        if at < count {
            return left.nth(at as usize).unwrap_or(0);
        }
        at -= count;
    }
    0
}

/// The host's rules for what the room shows. It numbers the bubbles it lets through. A new host
/// starts a new floor: bubbles do not outlive the host that showed them.
#[derive(Debug, Default)]
pub struct Floor {
    next_id: u64,
    /// When the last automatic exchange started.
    auto_ms: Option<u64>,
    open: Option<Open>,
    lanes: HashMap<MemberIdx, Lane>,
}

impl Floor {
    pub fn new() -> Floor {
        Floor::default()
    }

    /// Lets `say` from member `from`, on the connection of `peer`, into the room at `now_ms`, or
    /// says why not. `from` and `peer` come from the connection, never from the message.
    pub fn offer(
        &mut self,
        from: MemberIdx,
        peer: PeerId,
        say: Say,
        now_ms: u64,
    ) -> Result<Said, Hush> {
        let lane = self
            .lanes
            .entry(from)
            .and_modify(|l| {
                if l.peer != peer {
                    *l = Lane::new(peer, now_ms);
                }
            })
            .or_insert_with(|| Lane::new(peer, now_ms));
        match &say {
            Say::Typed(_) => {
                if !after(lane.typed_ms, TYPED_EVERY_MS, now_ms) {
                    return Err(Hush::TooSoon);
                }
                lane.typed_ms = Some(now_ms);
            }
            Say::React(_) => {
                if !lane.react(now_ms) {
                    return Err(Hush::TooSoon);
                }
            }
            Say::Quip(_) => {
                if !after(lane.auto_ms, AUTO_MEMBER_EVERY_MS, now_ms) {
                    return Err(Hush::TooSoon);
                }
                if !after(self.auto_ms, AUTO_GAP_MS, now_ms) {
                    return Err(Hush::RoomBusy);
                }
                lane.auto_ms = Some(now_ms);
                self.auto_ms = Some(now_ms);
            }
            Say::Reply(r) => {
                let open = match self.open {
                    Some(o) if o.id == r.to() => o,
                    _ => return Err(Hush::NotAnswerable),
                };
                if open.from == from {
                    return Err(Hush::OwnBubble);
                }
                if open.answered {
                    return Err(Hush::Answered);
                }
                let gone = open.at_ms + BUBBLE_MS;
                if now_ms < gone {
                    return Err(Hush::Early);
                }
                if now_ms > gone + REPLY_WINDOW_MS {
                    return Err(Hush::Late);
                }
                if !after(lane.auto_ms, AUTO_MEMBER_EVERY_MS, now_ms) {
                    return Err(Hush::TooSoon);
                }
                // A reply to a quip belongs to the quip's exchange. A reply to typed words starts
                // one of its own.
                if !open.quip {
                    if !after(self.auto_ms, AUTO_GAP_MS, now_ms) {
                        return Err(Hush::RoomBusy);
                    }
                    self.auto_ms = Some(now_ms);
                }
                lane.auto_ms = Some(now_ms);
                if let Some(o) = &mut self.open {
                    o.answered = true;
                }
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        match &say {
            Say::Typed(_) | Say::Quip(_) => {
                self.open = Some(Open {
                    id,
                    from,
                    at_ms: now_ms,
                    quip: matches!(say, Say::Quip(_)),
                    answered: false,
                });
            }
            Say::Reply(_) | Say::React(_) => {}
        }
        Ok(Said { id, from, say })
    }
}

/// How much a member's alien says on its own, a local setting that a [`Temperament`]'s `chatty`
/// trait refines (see [`Temperament::from_chatter`]). Off also hides the other aliens' quips and
/// replies on this member's screen; typed words and reactions always show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Chatter {
    Off,
    #[default]
    Rare,
    Lively,
}

/// When a member's own alien speaks. The app gives it every cue and every bubble the room shows,
/// each with a fresh random `roll`, and sends what it returns. The host's [`Floor`] has the last
/// word; this keeps an alien from asking when the floor would say no, and rarer than it allows.
#[derive(Debug, Default)]
pub struct Quipper {
    /// When this alien last asked to quip about a cue, whether or not the floor let it through.
    asked_ms: Option<u64>,
    /// When the room last showed this alien's own quip or answer, or when the answer it waits to
    /// send goes.
    mine_ms: Option<u64>,
    /// When the room last showed an automatic bubble.
    room_ms: Option<u64>,
    /// The canned lines the room showed lately, the newest last, at most [`RECENT_LINES`].
    recent: VecDeque<Line>,
    /// The canned line the room last showed from this alien.
    last: Option<Line>,
}

/// How many of the room's latest canned lines an alien steers clear of.
pub const RECENT_LINES: usize = 64;

/// A canned line, as the room's recent lines remember it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Quip(Cue, u8),
    Reply(u16),
}

impl Line {
    fn feeling(self) -> Feeling {
        match self {
            Line::Quip(cue, i) => cue.lines()[usize::from(i)].0,
            Line::Reply(i) => REPLIES[usize::from(i)].1,
        }
    }
}

impl Quipper {
    pub fn new() -> Quipper {
        Quipper::default()
    }

    /// Notes a bubble the room showed at `now_ms`, to member `me`. When every alien quips about
    /// the same new song, the floor shows the first; the others' quips never show, so they stay
    /// free to answer it.
    pub fn heard(&mut self, me: MemberIdx, said: &Said, now_ms: u64) {
        if said.say.is_automatic() {
            self.room_ms = Some(now_ms);
            if said.from == me {
                self.mine_ms = self.mine_ms.max(Some(now_ms));
            }
        }
        let line = match &said.say {
            Say::Quip(q) => Line::Quip(q.cue, q.line),
            Say::Reply(r) => Line::Reply(r.line),
            Say::Typed(_) | Say::React(_) => return,
        };
        if self.recent.len() == RECENT_LINES {
            self.recent.pop_front();
        }
        self.recent.push_back(line);
        if said.from == me {
            self.last = Some(line);
        }
    }

    /// One of `pool`, drawn with `draw`, that the room has not shown lately, the temperament's
    /// feelings likelier. When the room showed them all, the one it showed longest ago, unless
    /// that is this alien's own last line: an alien never says one line twice in a row.
    fn pick(&self, pool: &[Line], temper: &Temperament, draw: u32) -> Option<Line> {
        let fresh: Vec<Line> = pool
            .iter()
            .filter(|l| !self.recent.contains(l))
            .copied()
            .collect();
        if !fresh.is_empty() {
            let feelings: Vec<Feeling> = fresh.iter().map(|l| l.feeling()).collect();
            return Some(fresh[weighted(&feelings, temper, draw)]);
        }
        pool.iter()
            .filter(|l| Some(**l) != self.last)
            .min_by_key(|l| self.recent.iter().rposition(|r| r == *l))
            .copied()
    }

    fn may_speak(&self, temper: &Temperament, now_ms: u64) -> bool {
        let own = temper.own_every_ms();
        !temper.silent()
            && after(self.asked_ms, own, now_ms)
            && after(self.mine_ms, own, now_ms)
            && after(self.room_ms, AUTO_GAP_MS, now_ms)
    }

    /// Whether this alien says something about `cue` at `now_ms`, and what.
    pub fn cue(&mut self, temper: &Temperament, cue: Cue, now_ms: u64, roll: u32) -> Option<Quip> {
        if !self.may_speak(temper, now_ms) || roll % 1000 >= temper.cue_odds(cue) {
            return None;
        }
        let pool: Vec<Line> = (0..cue.lines().len())
            .map(|i| Line::Quip(cue, i as u8))
            .collect();
        let Some(Line::Quip(_, line)) = self.pick(&pool, temper, roll / 1000) else {
            return None;
        };
        let quip = Quip::new(cue, line)?;
        self.asked_ms = Some(now_ms);
        Some(quip)
    }

    /// Whether this alien, member `me`, answers `said`, which the room showed at `now_ms`, and if
    /// so when to send the answer and what it is. It answers typed words and quips of other
    /// aliens, never a reply, so no chain of answers can start.
    pub fn answer(
        &mut self,
        temper: &Temperament,
        me: MemberIdx,
        said: &Said,
        now_ms: u64,
        roll: u32,
    ) -> Option<(u64, Reply)> {
        let fits = match &said.say {
            Say::Typed(_) => None,
            Say::Quip(q) => Some(q.cue()),
            Say::Reply(_) | Say::React(_) => return None,
        };
        if said.from == me || roll % 1000 >= temper.reply_odds() {
            return None;
        }
        // The answer goes once the bubble has gone, after a short pause of its own.
        let send_ms = now_ms + BUBBLE_MS + 300 + u64::from((roll / 1000) % 1500);
        // A reply to typed words starts an exchange, so it must keep the room's gap. A reply to a
        // quip is part of the quip's exchange.
        let starts = fits.is_none();
        let free = !temper.silent()
            && after(self.mine_ms, temper.own_every_ms(), send_ms)
            && (!starts || after(self.room_ms, AUTO_GAP_MS, send_ms));
        if !free {
            return None;
        }
        // Two times in three an answer made for what it answers, else one that suits anything.
        let draw = roll / 1_500_000;
        let pool = |any: bool| -> Vec<Line> {
            (0..REPLIES.len())
                .filter(|&i| {
                    let fit = REPLIES[i].0;
                    (fit == Fit::Any) == any && fit.suits(fits)
                })
                .map(|i| Line::Reply(i as u16))
                .collect()
        };
        let made = pool(false);
        let pool = if draw % 3 == 2 || made.is_empty() {
            pool(true)
        } else {
            made
        };
        let Some(Line::Reply(line)) = self.pick(&pool, temper, draw / 3) else {
            return None;
        };
        let reply = Reply::new(said.id, line)?;
        self.mine_ms = Some(send_ms);
        Some((send_ms, reply))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::temper::Step;
    use proptest::prelude::*;

    /// The temperament a saved [`Chatter`] level means.
    fn tm(c: Chatter) -> Temperament {
        Temperament::from_chatter(c)
    }

    const P: PeerId = PeerId([1; 32]);
    const Q: PeerId = PeerId([2; 32]);

    fn words(s: &str) -> Say {
        Say::Typed(Words::new(s).unwrap())
    }

    fn quip() -> Say {
        Say::Quip(Quip::new(Cue::SongChange, 0).unwrap())
    }

    fn reply(to: u64) -> Say {
        Say::Reply(Reply::new(to, 0).unwrap())
    }

    #[test]
    fn words_are_cleaned_to_one_short_line() {
        let w = |s: &str| Words::new(s).map(|w| w.as_str().to_owned());
        assert_eq!(w("  hi\nthere\t you  ").as_deref(), Some("hi there you"));
        // Bidi overrides and isolates, controls and separators can hide or reorder what is around
        // them, so they go.
        assert_eq!(w("a\u{202E}b\u{2066}c\u{0007}d").as_deref(), Some("abcd"));
        assert_eq!(w("one\u{2028}two").as_deref(), Some("one two"));
        // Direction marks and joiners stay: Hebrew, Arabic and emoji need them.
        assert_eq!(w("שלום\u{200F}!").as_deref(), Some("שלום\u{200F}!"));
        assert_eq!(w("👨‍👩‍👧‍👦").as_deref(), Some("👨‍👩‍👧‍👦"));
        // Nothing a reader could see is no bubble at all.
        for empty in [
            "",
            "   ",
            "\n\t",
            "\u{202E}\u{2066}",
            "\u{200B}\u{FE0F}",
            " \u{2060} ",
            // A space between two characters that draw nothing is still nothing.
            "\u{200B} \u{200B}",
            "\u{FE0F} \u{2060}",
            "\u{3164} \u{3164}",
            "\u{2800}",
            "\u{2800} \u{2800}",
        ] {
            assert_eq!(w(empty), None, "{empty:?}");
        }
    }

    #[test]
    fn words_count_what_a_reader_counts() {
        let forty = "a".repeat(MAX_WORDS_GRAPHEMES);
        assert!(Words::new(&forty).is_some());
        assert!(Words::new(&(forty.clone() + "b")).is_none());
        // A family emoji is one grapheme of 25 bytes: forty of them fit.
        let families = "👨‍👩‍👧‍👦".repeat(MAX_WORDS_GRAPHEMES);
        assert_eq!(Words::new(&families).unwrap().len(), MAX_WORDS_GRAPHEMES);
        // Combining marks do not count on their own.
        assert_eq!(Words::new("e\u{301}").unwrap().len(), 1);
        // Too many bytes is refused before any cleaning.
        assert!(Words::new(&" ".repeat(MAX_WORDS_BYTES + 1)).is_none());
        // The longest common emoji fit in one grapheme; a letter under a pile of marks does not.
        let kiss = "👩🏽\u{200D}❤\u{FE0F}\u{200D}💋\u{200D}👨🏿";
        assert_eq!(Words::new(kiss).unwrap().len(), 1);
        assert_eq!(
            Words::new("🏴\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}")
                .unwrap()
                .len(),
            1
        );
        let stacked = |marks: usize| format!("a{}", "\u{301}".repeat(marks));
        assert!(Words::new(&stacked(MAX_GRAPHEME_CHARS - 1)).is_some());
        assert!(Words::new(&stacked(MAX_GRAPHEME_CHARS)).is_none());
        assert!(Words::new(&format!("a{}", "\u{301}\u{316}".repeat(255))).is_none());
    }

    /// The ten reactions of 0.4.0 keep their indexes, so their bytes never change, and the three
    /// after them are the only ones a build before `audiomosh/28` does not know.
    #[test]
    fn reactions_keep_their_bytes_and_the_new_ones_need_28() {
        let old = [
            "alien",
            "ufo",
            "planet",
            "comet",
            "galaxy",
            "invader",
            "telescope",
            "potion",
            "tractorBeam",
            "flyby",
        ];
        for (i, name) in old.into_iter().enumerate() {
            let r = Reaction::named(name).unwrap();
            assert_eq!(postcard::to_stdvec(&r).unwrap(), [i as u8], "{name}");
            assert_eq!(Say::React(r).since(), Version::V20, "{name}");
        }
        for (i, name) in ["headbang", "dizzy", "hype"].into_iter().enumerate() {
            let r = Reaction::named(name).unwrap();
            assert_eq!(postcard::to_stdvec(&r).unwrap(), [10 + i as u8], "{name}");
            assert_eq!(serde_json::to_value(r).unwrap(), name);
            assert_eq!(Say::React(r).since(), Version::V28, "{name}");
        }
        assert_eq!(Reaction::ALL.len(), 13);
    }

    #[test]
    fn names_are_what_serde_writes() {
        for c in Cue::ALL {
            assert_eq!(serde_json::to_value(c).unwrap(), c.name());
        }
        for r in Reaction::ALL {
            assert_eq!(serde_json::to_value(r).unwrap(), r.name());
            assert_eq!(Reaction::named(r.name()), Some(r));
        }
        assert_eq!(Reaction::named("Ufo"), None);
    }

    #[test]
    fn a_feeling_is_one_byte_and_an_unknown_one_is_plain() {
        for (i, f) in Feeling::ALL.into_iter().enumerate() {
            assert_eq!(f as usize, i, "{f:?}");
            assert_eq!(postcard::to_stdvec(&f).unwrap(), [i as u8]);
            assert_eq!(postcard::from_bytes::<Feeling>(&[i as u8]).unwrap(), f);
            assert_eq!(Feeling::named(f.name()), Some(f));
        }
        for b in [7, 8, 128, 255] {
            assert_eq!(
                postcard::from_bytes::<Feeling>(&[b]).unwrap(),
                Feeling::Plain
            );
        }
        let names: Vec<&str> = Feeling::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(
            names,
            [
                "plain",
                "excited",
                "chill",
                "smug",
                "confused",
                "wholesome",
                "weird"
            ]
        );
        assert_eq!(Feeling::named("Excited"), None);
        assert_eq!(Feeling::default(), Feeling::Plain);
    }

    #[test]
    fn no_canned_line_is_plain() {
        for cue in Cue::ALL {
            assert!(cue.lines().iter().all(|l| l.0 != Feeling::Plain), "{cue:?}");
        }
        assert!(REPLIES.iter().all(|r| r.1 != Feeling::Plain));
    }

    #[test]
    fn a_bubble_shows_its_senders_feeling_or_its_lines_own() {
        let quip = Quip::new(Cue::SongChange, 0).unwrap();
        let reply = Reply::new(3, 0).unwrap();
        for typed in Feeling::ALL {
            assert_eq!(feeling_of(&words("hi"), typed), typed);
            // What the sender claimed for a line or a reaction counts for nothing.
            assert_eq!(feeling_of(&Say::Quip(quip), typed), quip.feeling());
            assert_eq!(feeling_of(&Say::Reply(reply), typed), reply.feeling());
            assert_eq!(
                feeling_of(&Say::React(Reaction::Alien), typed),
                Feeling::Plain
            );
        }
    }

    #[test]
    fn words_never_show_in_a_log() {
        let w = Words::new("my secret plans").unwrap();
        let shown = format!("{:?} {:?}", w, Say::Typed(w.clone()));
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("15 graphemes"), "{shown}");
    }

    #[test]
    fn decoding_cleans_words_and_refuses_bad_ids() {
        let raw = postcard::to_stdvec(&("a\u{202E}\nb".to_owned())).unwrap();
        let w: Words = postcard::from_bytes(&raw).unwrap();
        assert_eq!(w.as_str(), "a b");
        for blank in ["\u{2066}  ", "\u{200B} \u{200B}"] {
            let raw = postcard::to_stdvec(&blank.to_owned()).unwrap();
            assert!(postcard::from_bytes::<Words>(&raw).is_err(), "{blank:?}");
        }
        let long = postcard::to_stdvec(&"x".repeat(41)).unwrap();
        assert!(postcard::from_bytes::<Words>(&long).is_err());
        // A quip line past its cue's table, a reply line past the table, a cue or a reaction past
        // its enum.
        let past = |c: Cue| c.lines().len() as u8;
        for (cue, line) in [
            (0u8, past(Cue::SongChange)),
            (1, past(Cue::StageEmpty)),
            (Cue::COUNT as u8 - 1, past(Cue::LongEmpty)),
            (Cue::COUNT as u8, 0),
        ] {
            let raw = postcard::to_stdvec(&(cue, line)).unwrap();
            assert!(postcard::from_bytes::<Quip>(&raw).is_err(), "{cue} {line}");
        }
        let raw = postcard::to_stdvec(&(9u64, REPLIES.len() as u16)).unwrap();
        assert!(postcard::from_bytes::<Reply>(&raw).is_err());
        // An answer to an id no floor reaches.
        let raw = postcard::to_stdvec(&(MAX_COUNT + 1, 0u16)).unwrap();
        assert!(postcard::from_bytes::<Reply>(&raw).is_err());
        assert!(Reply::new(MAX_COUNT, 0).is_some());
        assert!(postcard::from_bytes::<Reaction>(&[13]).is_err());
        // Every good one comes back as it went.
        for cue in Cue::ALL {
            for line in 0..cue.lines().len() as u8 {
                let q = Quip::new(cue, line).unwrap();
                let back: Quip = postcard::from_bytes(&postcard::to_stdvec(&q).unwrap()).unwrap();
                assert_eq!(back, q);
            }
        }
        for line in 0..REPLIES.len() as u16 {
            let r = Reply::new(MAX_COUNT, line).unwrap();
            let back: Reply = postcard::from_bytes(&postcard::to_stdvec(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
        for r in Reaction::ALL {
            let back: Reaction = postcard::from_bytes(&postcard::to_stdvec(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
    }

    #[test]
    fn typed_words_wait_their_turn_per_member() {
        let mut f = Floor::new();
        let a = MemberIdx(1);
        assert!(f.offer(a, P, words("hi"), 1_000).is_ok());
        assert_eq!(f.offer(a, P, words("again"), 5_999), Err(Hush::TooSoon));
        assert!(f.offer(MemberIdx(2), Q, words("me too"), 2_000).is_ok());
        assert!(f.offer(a, P, words("again"), 6_000).is_ok());
    }

    #[test]
    fn automatic_bubbles_keep_their_gaps() {
        let mut f = Floor::new();
        let (a, b, c) = (MemberIdx(1), MemberIdx(2), MemberIdx(3));
        assert!(f.offer(a, P, quip(), 0).is_ok());
        // Another alien's quip waits for the room's gap.
        assert_eq!(f.offer(b, Q, quip(), AUTO_GAP_MS - 1), Err(Hush::RoomBusy));
        assert!(f.offer(b, Q, quip(), AUTO_GAP_MS).is_ok());
        // The first alien waits for its own, longer, gap.
        assert_eq!(f.offer(a, P, quip(), 2 * AUTO_GAP_MS), Err(Hush::TooSoon));
        assert!(f.offer(c, PeerId([3; 32]), quip(), 2 * AUTO_GAP_MS).is_ok());
        assert!(f.offer(a, P, quip(), AUTO_MEMBER_EVERY_MS).is_ok());
    }

    #[test]
    fn an_answer_comes_once_after_the_bubble_goes_and_is_never_answered() {
        let mut f = Floor::new();
        let (a, b, c) = (MemberIdx(1), MemberIdx(2), MemberIdx(3));
        let first = f.offer(a, P, quip(), 0).unwrap();
        assert_eq!(
            f.offer(a, P, reply(first.id), BUBBLE_MS),
            Err(Hush::OwnBubble)
        );
        assert_eq!(
            f.offer(b, Q, reply(first.id), BUBBLE_MS - 1),
            Err(Hush::Early)
        );
        let answer = f.offer(b, Q, reply(first.id), BUBBLE_MS).unwrap();
        let c_peer = PeerId([3; 32]);
        assert_eq!(
            f.offer(c, c_peer, reply(first.id), BUBBLE_MS + 1),
            Err(Hush::Answered)
        );
        // An answer is not the last answerable bubble, so it cannot be answered.
        assert_eq!(
            f.offer(c, c_peer, reply(answer.id), 2 * BUBBLE_MS),
            Err(Hush::NotAnswerable)
        );
        // Too late, and not the latest bubble any more.
        let typed = f.offer(c, c_peer, words("yo"), 40_000).unwrap();
        assert_eq!(
            f.offer(
                b,
                Q,
                reply(typed.id),
                40_000 + BUBBLE_MS + REPLY_WINDOW_MS + 1
            ),
            Err(Hush::Late)
        );
        let newer = f.offer(c, c_peer, words("hey"), 50_000).unwrap();
        assert_eq!(
            f.offer(a, P, reply(typed.id), 50_000 + BUBBLE_MS),
            Err(Hush::NotAnswerable)
        );
        // A member who spoke on its own lately keeps quiet: `a` quipped at 0.
        assert_eq!(
            f.offer(a, P, reply(newer.id), 50_000 + BUBBLE_MS),
            Err(Hush::TooSoon)
        );
        let (d, d_peer) = (MemberIdx(4), PeerId([4; 32]));
        assert!(
            f.offer(d, d_peer, reply(newer.id), 50_000 + BUBBLE_MS)
                .is_ok()
        );
        // A reply to typed words starts an exchange, so the room's gap applies to it.
        let (e, e_peer) = (MemberIdx(5), PeerId([5; 32]));
        let soon = f.offer(c, c_peer, words("again"), 60_000).unwrap();
        assert_eq!(
            f.offer(e, e_peer, reply(soon.id), 60_000 + BUBBLE_MS),
            Err(Hush::RoomBusy)
        );
    }

    #[test]
    fn reactions_come_in_a_small_burst() {
        let mut f = Floor::new();
        let a = MemberIdx(1);
        let r = || Say::React(Reaction::TractorBeam);
        for _ in 0..REACT_BURST {
            assert!(f.offer(a, P, r(), 0).is_ok());
        }
        assert_eq!(f.offer(a, P, r(), 0), Err(Hush::TooSoon));
        assert_eq!(f.offer(a, P, r(), REACT_EVERY_MS - 1), Err(Hush::TooSoon));
        assert!(f.offer(a, P, r(), REACT_EVERY_MS).is_ok());
        // Reactions do not open a bubble to answer.
        let w = f.offer(a, P, words("x"), REACT_EVERY_MS).unwrap();
        f.offer(a, P, r(), 3 * REACT_EVERY_MS).unwrap();
        assert!(
            f.offer(MemberIdx(2), Q, reply(w.id), REACT_EVERY_MS + BUBBLE_MS)
                .is_ok()
        );
    }

    #[test]
    fn a_new_peer_at_an_index_starts_with_fresh_limits() {
        let mut f = Floor::new();
        let a = MemberIdx(1);
        assert!(f.offer(a, P, words("hi"), 0).is_ok());
        assert_eq!(f.offer(a, P, words("hi"), 1), Err(Hush::TooSoon));
        assert!(f.offer(a, Q, words("hi"), 1).is_ok());
    }

    #[test]
    fn off_never_speaks_and_answers_never_chain() {
        let mut q = Quipper::new();
        let me = MemberIdx(1);
        for roll in [0, 1, 999, 123_456_789] {
            assert_eq!(
                q.cue(&tm(Chatter::Off), Cue::SongChange, 1_000_000, roll),
                None
            );
        }
        let theirs = Said {
            id: 4,
            from: MemberIdx(2),
            say: quip(),
        };
        assert_eq!(q.answer(&tm(Chatter::Off), me, &theirs, 0, 0), None);
        // Lively with a roll of 0 always answers a quip, never a reply or a reaction or itself.
        assert!(q.answer(&tm(Chatter::Lively), me, &theirs, 0, 0).is_some());
        let mut q = Quipper::new();
        for say in [reply(4), Say::React(Reaction::Ufo)] {
            let s = Said {
                id: 5,
                from: MemberIdx(2),
                say,
            };
            assert_eq!(q.answer(&tm(Chatter::Lively), me, &s, 0, 0), None);
        }
        let mine = Said {
            id: 6,
            from: me,
            say: quip(),
        };
        assert_eq!(q.answer(&tm(Chatter::Lively), me, &mine, 0, 0), None);
    }

    #[test]
    fn an_answer_fits_what_it_answers() {
        let quips = Cue::ALL.map(|c| Say::Quip(Quip::new(c, 0).unwrap()));
        for say in std::iter::once(words("hi")).chain(quips) {
            let answers = match &say {
                Say::Quip(q) => Some(q.cue()),
                _ => None,
            };
            let said = Said {
                id: 1,
                from: MemberIdx(2),
                say,
            };
            let (mut made, mut any) = (0, 0);
            for roll in (0..2_000_000_000u32).step_by(7_919_993) {
                let mut q = Quipper::new();
                if let Some((at, r)) = q.answer(&tm(Chatter::Lively), MemberIdx(1), &said, 0, roll)
                {
                    assert!(
                        (BUBBLE_MS..=BUBBLE_MS + REPLY_WINDOW_MS).contains(&at),
                        "{at}"
                    );
                    let fit = REPLIES[usize::from(r.line)].0;
                    assert!(fit.suits(answers), "{fit:?} for {answers:?}");
                    if fit == Fit::Any {
                        any += 1;
                    } else {
                        made += 1;
                    }
                }
            }
            // Most answers are made for what they answer, and some suit anything.
            assert!(made > any && any > 0, "{answers:?}: {made} made, {any} any");
        }
    }

    #[test]
    fn when_the_room_said_every_line_an_alien_takes_the_oldest_but_never_its_own_last() {
        let (me, them) = (MemberIdx(0), MemberIdx(1));
        let cue = Cue::Reverb;
        let n = cue.lines().len() as u8;
        let mut q = Quipper::new();
        let mut hear = |from, line, id| {
            let say = Say::Quip(Quip::new(cue, line).unwrap());
            q.heard(me, &Said { id, from, say }, 0);
        };
        // This alien said line 0 first, then the room said every other line.
        hear(me, 0, 0);
        for line in 1..n {
            hear(them, line, u64::from(line));
        }
        let quip = q.cue(&tm(Chatter::Lively), cue, 400_000, 0).unwrap();
        assert_eq!(Line::Quip(cue, 1), Line::Quip(quip.cue(), quip.line));
    }

    #[test]
    fn a_quipper_keeps_quiet_near_another_quip_and_its_own() {
        let mut q = Quipper::new();
        let other = Said {
            id: 1,
            from: MemberIdx(2),
            say: quip(),
        };
        q.heard(MemberIdx(1), &other, 0);
        assert_eq!(
            q.cue(&tm(Chatter::Lively), Cue::Loud, AUTO_GAP_MS - 1, 0),
            None
        );
        assert!(
            q.cue(&tm(Chatter::Lively), Cue::Loud, AUTO_GAP_MS, 0)
                .is_some()
        );
        assert_eq!(
            q.cue(
                &tm(Chatter::Lively),
                Cue::Loud,
                AUTO_GAP_MS + AUTO_MEMBER_EVERY_MS - 1,
                0
            ),
            None
        );
        assert!(
            q.cue(
                &tm(Chatter::Lively),
                Cue::Loud,
                AUTO_GAP_MS + AUTO_MEMBER_EVERY_MS,
                0
            )
            .is_some()
        );
        // Rare waits longer, and a roll over the odds says nothing.
        let mut q = Quipper::new();
        assert!(q.cue(&tm(Chatter::Rare), Cue::SongChange, 0, 0).is_some());
        assert_eq!(
            q.cue(&tm(Chatter::Rare), Cue::SongChange, AUTO_MEMBER_EVERY_MS, 0),
            None
        );
        assert_eq!(
            Quipper::new().cue(&tm(Chatter::Rare), Cue::SongChange, 0, 300),
            None
        );
        assert!(
            Quipper::new()
                .cue(&tm(Chatter::Rare), Cue::SongChange, 0, 299)
                .is_some()
        );
    }

    #[test]
    fn an_alien_whose_quip_lost_the_race_answers_the_one_that_won() {
        let (a, b) = (MemberIdx(0), MemberIdx(1));
        let (mut qa, mut qb) = (Quipper::new(), Quipper::new());
        let mut f = Floor::new();
        // A new song: both aliens quip at once, and the host shows the first to arrive.
        let wa = qa.cue(&tm(Chatter::Rare), Cue::SongChange, 0, 0).unwrap();
        let wb = qb.cue(&tm(Chatter::Rare), Cue::SongChange, 0, 0).unwrap();
        let shown = f.offer(a, P, Say::Quip(wa), 0).unwrap();
        assert_eq!(f.offer(b, Q, Say::Quip(wb), 5), Err(Hush::RoomBusy));
        qa.heard(a, &shown, 20);
        qb.heard(b, &shown, 20);
        // The winner does not answer itself, and the loser answers once the quip has gone.
        assert_eq!(qa.answer(&tm(Chatter::Rare), a, &shown, 20, 0), None);
        let (at, reply) = qb.answer(&tm(Chatter::Rare), b, &shown, 20, 0).unwrap();
        let answer = f.offer(b, Q, Say::Reply(reply), at).unwrap();
        qa.heard(a, &answer, at);
        qb.heard(b, &answer, at);
        // Then each keeps quiet for its own gap from when the room showed what it said.
        let (a_free, b_free) = (20 + AUTO_MEMBER_EVERY_MS, at + AUTO_MEMBER_EVERY_MS);
        assert_eq!(qa.cue(&tm(Chatter::Lively), Cue::Loud, a_free - 1, 0), None);
        assert_eq!(qb.cue(&tm(Chatter::Lively), Cue::Loud, b_free - 1, 0), None);
        assert!(qa.cue(&tm(Chatter::Lively), Cue::Loud, a_free, 0).is_some());
        assert!(qb.cue(&tm(Chatter::Lively), Cue::Loud, b_free, 0).is_some());
    }

    #[derive(Debug, Clone)]
    enum Act {
        Typed,
        Quip,
        /// An answer to the bubble this many bubbles back.
        Reply(u8),
        React,
    }

    fn arb_step() -> impl Strategy<Value = (u8, bool, Act, u64)> {
        let act = prop_oneof![
            Just(Act::Typed),
            Just(Act::Quip),
            (0u8..3).prop_map(Act::Reply),
            Just(Act::React),
        ];
        // Member, whether its device changed, what it says, and the time since the last offer.
        (0u8..16, proptest::bool::weighted(0.02), act, 0u64..20_000)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        /// Whatever members send, and however fast, the room never gets talkative.
        #[test]
        fn the_floor_keeps_every_limit(steps in proptest::collection::vec(arb_step(), 1..600)) {
            let mut f = Floor::new();
            let mut now = 0u64;
            let mut peers = [0u8; 16];
            // When, on which device, and what the room showed.
            let mut shown: Vec<(u64, PeerId, Said)> = Vec::new();
            for (m, swap, act, dt) in steps {
                now += dt;
                if swap {
                    peers[usize::from(m)] = peers[usize::from(m)].wrapping_add(1);
                }
                let peer = PeerId([m.wrapping_mul(31).wrapping_add(peers[usize::from(m)]); 32]);
                let say = match act {
                    Act::Typed => words("hey"),
                    Act::Quip => quip(),
                    Act::Reply(back) => {
                        let to = shown.len().checked_sub(1 + usize::from(back)).map_or(0, |i| shown[i].2.id);
                        reply(to)
                    }
                    Act::React => Say::React(Reaction::Comet),
                };
                if let Ok(s) = f.offer(MemberIdx(m), peer, say, now) {
                    shown.push((now, peer, s));
                }
            }
            let auto: Vec<(u64, &Said)> = shown.iter().filter(|(_, _, s)| s.say.is_automatic()).map(|(t, _, s)| (*t, s)).collect();
            // No 10-minute window holds more than two automatic bubbles per gap.
            const WINDOW: u64 = 600_000;
            let most = 2 * (WINDOW / AUTO_GAP_MS + 1) as usize;
            for (i, (t, _)) in auto.iter().enumerate() {
                let n = auto[i..].iter().take_while(|(u, _)| *u < t + WINDOW).count();
                prop_assert!(n <= most, "{n} automatic bubbles in 10 minutes");
            }
            // Never two automatic bubbles on screen at once.
            for w in auto.windows(2) {
                prop_assert!(w[1].0 >= w[0].0 + BUBBLE_MS, "{} then {}", w[0].0, w[1].0);
            }
            for (i, (t, peer, s)) in shown.iter().enumerate() {
                match &s.say {
                    Say::Reply(r) => {
                        // It answers a typed or quipped bubble of another member, once, after it.
                        let (at, _, answered) = shown[..i].iter().find(|(_, _, o)| o.id == r.to()).expect("answers a shown bubble");
                        prop_assert!(matches!(answered.say, Say::Typed(_) | Say::Quip(_)));
                        prop_assert_ne!(answered.from, s.from);
                        prop_assert!(*t >= at + BUBBLE_MS && *t <= at + BUBBLE_MS + REPLY_WINDOW_MS);
                        let answers = shown.iter().filter(|(_, _, o)| matches!(&o.say, Say::Reply(x) if x.to() == r.to())).count();
                        prop_assert_eq!(answers, 1);
                    }
                    Say::Typed(_) => {
                        // One device's typed bubbles at one index are TYPED_EVERY_MS apart. A new
                        // device at the index starts fresh, as the intent buckets do.
                        let before = shown[..i].iter().rev().find(|(_, _, o)| o.from == s.from && matches!(o.say, Say::Typed(_)));
                        if let Some((u, p, _)) = before.filter(|(_, p, _)| p == peer) {
                            prop_assert!(t - u >= TYPED_EVERY_MS, "typed {} then {} on {:?}", u, t, p);
                        }
                    }
                    _ => {}
                }
            }
            // Ids are unique and rise.
            for w in shown.windows(2) {
                prop_assert!(w[1].2.id > w[0].2.id);
            }
        }

        /// An alien never says one line twice in a row, and while its pool holds a line the room
        /// did not show lately, it says one of those.
        #[test]
        fn an_alien_never_repeats_itself_and_steers_clear_of_recent_lines(
            steps in proptest::collection::vec((0u8..3, 0..Cue::COUNT, any::<u32>()), 1..400),
        ) {
            let (me, them) = (MemberIdx(0), MemberIdx(1));
            let mut q = Quipper::new();
            // What the room showed, oldest first, and from whom.
            let mut shown: Vec<(MemberIdx, Line)> = Vec::new();
            let (mut now, mut id) = (0u64, 0u64);
            for (act, cue, roll) in steps {
                // Far enough apart that every gap is over, and a roll that always speaks.
                now += 400_000;
                let (cue, roll) = (Cue::ALL[cue], roll - roll % 1000);
                let recent: Vec<Line> = shown.iter().rev().take(RECENT_LINES).map(|s| s.1).collect();
                let last = shown.iter().rev().find(|s| s.0 == me).map(|s| s.1);
                let (from, say, pool): (MemberIdx, Say, Vec<Line>) = match act {
                    0 => {
                        let line = (roll / 1000 % cue.lines().len() as u32) as u8;
                        (them, Say::Quip(Quip::new(cue, line).unwrap()), Vec::new())
                    }
                    1 => {
                        let quip = q.cue(&tm(Chatter::Lively), cue, now, roll).expect("speaks");
                        let pool = (0..cue.lines().len()).map(|i| Line::Quip(cue, i as u8)).collect();
                        (me, Say::Quip(quip), pool)
                    }
                    _ => {
                        let asked = Said { id, from: them, say: words("hey") };
                        id += 1;
                        q.heard(me, &asked, now);
                        let (at, reply) = q.answer(&tm(Chatter::Lively), me, &asked, now, roll).expect("answers");
                        now = at;
                        let fit = REPLIES[usize::from(reply.line)].0;
                        let pool = (0..REPLIES.len())
                            .filter(|&i| (REPLIES[i].0 == Fit::Any) == (fit == Fit::Any) && REPLIES[i].0.suits(None))
                            .map(|i| Line::Reply(i as u16))
                            .collect();
                        (me, Say::Reply(reply), pool)
                    }
                };
                let line = match &say {
                    Say::Quip(x) => Line::Quip(x.cue, x.line),
                    Say::Reply(r) => Line::Reply(r.line),
                    _ => unreachable!(),
                };
                if from == me {
                    prop_assert_ne!(Some(line), last, "the same line twice in a row");
                    if pool.iter().any(|l| !recent.contains(l)) {
                        prop_assert!(!recent.contains(&line), "{:?} is recent", line);
                    }
                }
                q.heard(me, &Said { id, from, say }, now);
                id += 1;
                shown.push((from, line));
            }
        }

        /// Quippers that follow the room's bubbles never ask for more than the floor allows: on
        /// any run of cues, every automatic bubble they send gets through.
        #[test]
        fn quippers_ask_only_for_what_the_floor_allows(
            cues in proptest::collection::vec((0usize..6, 1_000u64..90_000, any::<u32>()), 1..200),
            lively in any::<bool>(),
            members in 2u8..6,
        ) {
            let level = tm(if lively { Chatter::Lively } else { Chatter::Rare });
            let mut f = Floor::new();
            let mut qs: Vec<Quipper> = (0..members).map(|_| Quipper::new()).collect();
            let mut now = 0u64;
            let mut pending: Vec<(u64, MemberIdx, Reply)> = Vec::new();
            let mut refused = Vec::new();
            for (k, (cue, dt, roll)) in cues.into_iter().enumerate() {
                let until = now + dt;
                // Answers that fall due before the next cue go first, in time order.
                pending.sort_by_key(|p| p.0);
                while let Some(&(at, who, r)) = pending.first() {
                    if at > until { break; }
                    pending.remove(0);
                    match f.offer(who, PeerId([who.0; 32]), Say::Reply(r), at) {
                        Ok(s) => for (i, q) in qs.iter_mut().enumerate() { q.heard(MemberIdx(i as u8), &s, at) },
                        // Another alien answered first, or the bubble was replaced: both allowed.
                        Err(h) => refused.push(h),
                    }
                }
                now = until;
                let who = MemberIdx((k % usize::from(members)) as u8);
                let Some(quip) = qs[usize::from(who.0)].cue(&level, Cue::ALL[cue], now, roll) else { continue };
                let said = f.offer(who, PeerId([who.0; 32]), Say::Quip(quip), now);
                prop_assert!(said.is_ok(), "a quip the quipper chose was refused: {:?}", said);
                let said = said.unwrap();
                for (i, q) in qs.iter_mut().enumerate() {
                    let me = MemberIdx(i as u8);
                    q.heard(me, &said, now);
                    if let Some((at, r)) = q.answer(&level, me, &said, now, roll.rotate_left(i as u32 * 7)) {
                        pending.push((at, me, r));
                    }
                }
            }
            prop_assert!(refused.iter().all(|h| matches!(h, Hush::Answered | Hush::NotAnswerable)), "{:?}", refused);
        }

        /// For any run of cues, bubbles and draws, an alien whose temperament is a saved
        /// `Chatter` level decides exactly as #159's alien did at that level: the same cues
        /// spoken, the same lines, the same answers at the same times.
        #[test]
        fn a_chatter_level_decides_as_it_did_before_temperaments(
            level in prop_oneof![Just(Chatter::Off), Just(Chatter::Rare), Just(Chatter::Lively)],
            run in proptest::collection::vec(
                (0usize..Cue::COUNT, 0u64..200_000, any::<u32>(), 0u8..4, any::<bool>()),
                1..300,
            ),
        ) {
            let temper = Temperament::from_chatter(level);
            let me = MemberIdx(1);
            let (mut now, mut id) = (0u64, 0u64);
            let (mut new, mut old) = (Quipper::new(), legacy::Legacy::default());
            for (cue, dt, roll, from, typed) in run {
                now += dt;
                let cue = Cue::ALL[cue];
                let (a, b) = (new.cue(&temper, cue, now, roll), old.cue(level, cue, now, roll));
                prop_assert_eq!(a, b, "{:?} at {}", cue, now);
                // The room shows what this alien said, or another's bubble.
                id += 1;
                let said = match a {
                    Some(quip) => Said { id, from: me, say: Say::Quip(quip) },
                    None if typed => Said { id, from: MemberIdx(from + 2), say: words("hi") },
                    None => Said { id, from: MemberIdx(from + 2), say: Say::Quip(Quip::new(cue, 0).unwrap()) },
                };
                new.heard(me, &said, now);
                old.heard(me, &said, now);
                let r = roll.rotate_left(11);
                let (a, b) = (new.answer(&temper, me, &said, now, r), old.answer(level, me, &said, now, r));
                prop_assert_eq!(a, b, "answer to {:?} at {}", said, now);
                if let Some((at, reply)) = a {
                    let said = Said { id: id + 1_000_000, from: me, say: Say::Reply(reply) };
                    new.heard(me, &said, at);
                    old.heard(me, &said, at);
                }
            }
        }

        /// With every trait in the middle, the draw picks the line an unweighted draw would.
        #[test]
        fn a_neutral_temperament_draws_the_line_an_unweighted_draw_would(
            cue in 0usize..Cue::COUNT,
            shown in proptest::collection::vec(0u8..60, 0..40),
            draw in any::<u32>(),
        ) {
            let cue = Cue::ALL[cue];
            let mut q = Quipper::new();
            for (i, line) in shown.into_iter().enumerate() {
                let Some(quip) = Quip::new(cue, line) else { continue };
                q.heard(MemberIdx(0), &Said { id: i as u64, from: MemberIdx(0), say: Say::Quip(quip) }, i as u64);
            }
            let pool: Vec<Line> = (0..cue.lines().len()).map(|i| Line::Quip(cue, i as u8)).collect();
            let fresh: Vec<Line> = pool.iter().filter(|l| !q.recent.contains(l)).copied().collect();
            prop_assume!(!fresh.is_empty());
            prop_assert_eq!(
                q.pick(&pool, &Temperament::default(), draw),
                Some(fresh[draw as usize % fresh.len()])
            );
        }

        /// A leaning temperament draws every line it may, and a line whose feeling it leans
        /// toward more often than one it leans away from.
        #[test]
        fn a_leaning_temperament_still_draws_every_fresh_line_and_favors_its_feeling(excitable in 0u8..5) {
            let temper = Temperament { excitable: Step::new(excitable).unwrap(), ..Temperament::default() };
            let pool: Vec<Line> = Cue::SongChange.lines().iter().enumerate().map(|(i, _)| Line::Quip(Cue::SongChange, i as u8)).collect();
            let q = Quipper::new();
            let mut counts = vec![0u32; pool.len()];
            let total: u32 = pool.iter().map(|l| temper.weight(l.feeling())).sum();
            for draw in 0..total {
                let drawn = q.pick(&pool, &temper, draw);
                counts[pool.iter().position(|l| Some(*l) == drawn).unwrap()] += 1;
            }
            // Over one full turn of the draw, each line comes up exactly as often as it weighs.
            for (l, n) in pool.iter().zip(&counts) {
                prop_assert_eq!(*n, temper.weight(l.feeling()), "{:?}", l);
            }
        }
    }

    /// The sheet's bar and Try it show what an alien says about a new song: the shares follow
    /// the weights, and one full turn of the draw brings each feeling up as often as its share.
    #[test]
    fn a_cue_splits_its_quips_by_feeling_as_the_temperament_weighs_them() {
        let even = Temperament::default();
        let lines = Cue::SongChange.lines();
        let shares = Cue::SongChange.shares(&even);
        assert!((shares.iter().map(|s| s.1).sum::<f64>() - 1.0).abs() < 1e-9);
        for &(f, share) in &shares {
            let n = lines.iter().filter(|l| l.0 == f).count();
            assert!(
                (share - n as f64 / lines.len() as f64).abs() < 1e-9,
                "{f:?}"
            );
        }
        let excited = |t: &Temperament| {
            Cue::SongChange
                .shares(t)
                .into_iter()
                .find(|s| s.0 == Feeling::Excited)
                .map_or(0.0, |s| s.1)
        };
        let hyper = Temperament {
            excitable: Step::MAX,
            sass: Step::MIN,
            ..even
        };
        let mellow = Temperament {
            excitable: Step::MIN,
            ..even
        };
        assert!(excited(&hyper) > excited(&even) && excited(&even) > excited(&mellow));

        let total: u32 = lines.iter().map(|l| hyper.weight(l.0)).sum();
        let mut drawn = [0u32; Feeling::ALL.len()];
        for draw in 0..total {
            let quip = Cue::SongChange.sample(&hyper, draw);
            assert_eq!(quip.cue(), Cue::SongChange);
            drawn[quip.feeling() as usize] += 1;
        }
        for (f, share) in Cue::SongChange.shares(&hyper) {
            assert!(
                (f64::from(drawn[f as usize]) / f64::from(total) - share).abs() < 1e-9,
                "{f:?}"
            );
        }
    }
}

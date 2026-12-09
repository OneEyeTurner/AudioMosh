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
//! - Each member's [`Quipper`] decides when its own alien speaks, by its [`Chatter`] level: it
//!   draws from a random value it is given, and stays quiet near another alien's quip.
//!
//! The module is pure: time is `now_ms`, every random draw comes in as an argument.

use std::collections::HashMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_segmentation::UnicodeSegmentation;

use crate::controls::{StageKind, stage_controls};
use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::playing::Shown;
use crate::room::RoomState;
use crate::wire::{MAX_COUNT, breaks_text, is_ignorable};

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

/// What in the music, or on the stage, gives an alien something to say.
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
}

impl Cue {
    pub const ALL: [Cue; 6] = [
        Cue::SongChange,
        Cue::StageEmpty,
        Cue::Quiet,
        Cue::Loud,
        Cue::Fast,
        Cue::Slow,
    ];

    /// This cue's canned lines.
    pub fn lines(self) -> &'static [&'static str] {
        QUIPS[self as usize]
    }

    /// The cue's name, as serde spells it.
    pub fn name(self) -> &'static str {
        ["songChange", "stageEmpty", "quiet", "loud", "fast", "slow"][self as usize]
    }
}

/// The canned quips, by [`Cue`] in declaration order. Every app shows these, so they travel as
/// ids. Append only: a line's index is its id on the wire.
pub const QUIPS: [&[&str]; 6] = [
    // SongChange
    &[
        "New song! Recalibrating my antennae.",
        "Ooh, a fresh transmission.",
        "Next track. Brace your tentacles.",
        "This one came from another galaxy.",
        "Switching frequencies…",
        "A new signal! Scanning…",
    ],
    // StageEmpty
    &[
        "Silence. Did the mothership leave?",
        "Hello? Is this thing on?",
        "Empty stage. Beam something up!",
        "So quiet out here in the void.",
    ],
    // Quiet
    &[
        "Shh… I can hear the stars.",
        "So soft. My antennae tingle.",
        "Whisper mode engaged.",
        "Is it… sleeping?",
    ],
    // Loud
    &[
        "WHOA. My ears just left orbit.",
        "That one rattled my saucer!",
        "Volume level: supernova.",
        "My antennae are vibrating!",
    ],
    // Fast
    &[
        "Too fast! My tentacles can't keep up.",
        "Warp speed, engaged!",
        "This tempo breaks light speed.",
        "Hyperdrive groove!",
    ],
    // Slow
    &[
        "Slow orbit. I like it.",
        "Drifting through space…",
        "Time to float.",
        "A lazy moon kind of song.",
    ],
];

/// The canned answers, each with what it may answer: any bubble, or a quip about one cue.
/// Append only: a line's index is its id on the wire.
pub const REPLIES: &[(Fit, &str)] = &[
    (Fit::Any, "Agreed!"),
    (Fit::Any, "My antennae concur."),
    (Fit::Any, "Seconded, earthling."),
    (Fit::Any, "Beep boop. Yes."),
    (Fit::Any, "👽👍"),
    (Fit::Any, "Ha! Same."),
    (Fit::Any, "Transmitting agreement…"),
    (Fit::Cue(Cue::SongChange), "Good pick, captain."),
    (Fit::Cue(Cue::SongChange), "🛸 I'm on board."),
    (Fit::Cue(Cue::StageEmpty), "I'll wait in orbit."),
    (Fit::Cue(Cue::Quiet), "Shh, you're right. 🌌"),
    (Fit::Cue(Cue::Loud), "My saucer too! ☄️"),
    (Fit::Cue(Cue::Fast), "Hold on to your horns!"),
    (Fit::Cue(Cue::Slow), "Floating with you. 🪐"),
];

/// What a canned answer suits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Any bubble it may answer: typed words or any quip.
    Any,
    /// A quip about this cue.
    Cue(Cue),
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
        self.cue.lines()[usize::from(self.line)]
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
#[serde(try_from = "(u64, u8)", into = "(u64, u8)")]
pub struct Reply {
    to: u64,
    line: u8,
}

impl Reply {
    /// None for a line past the table, or an id no floor reaches (past [`MAX_COUNT`], which a
    /// JavaScript number still holds exactly).
    pub fn new(to: u64, line: u8) -> Option<Reply> {
        (to <= MAX_COUNT && usize::from(line) < REPLIES.len()).then_some(Reply { to, line })
    }

    /// The id of the bubble this answers.
    pub fn to(self) -> u64 {
        self.to
    }

    pub fn text(self) -> &'static str {
        REPLIES[usize::from(self.line)].1
    }
}

impl TryFrom<(u64, u8)> for Reply {
    type Error = &'static str;
    fn try_from((to, line): (u64, u8)) -> Result<Reply, &'static str> {
        Reply::new(to, line).ok_or("no such reply")
    }
}

impl From<Reply> for (u64, u8) {
    fn from(r: Reply) -> (u64, u8) {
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
}

impl Reaction {
    pub const ALL: [Reaction; 10] = [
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
    ];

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

/// How much a member's alien says on its own, a local setting. Off also hides the other aliens'
/// quips and replies on this member's screen; typed words and reactions always show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Chatter {
    Off,
    #[default]
    Rare,
    Lively,
}

impl Chatter {
    /// The least time between two of this alien's own automatic bubbles.
    fn own_every_ms(self) -> u64 {
        match self {
            Chatter::Off => u64::MAX,
            Chatter::Rare => 300_000,
            Chatter::Lively => AUTO_MEMBER_EVERY_MS,
        }
    }

    /// The chance, per thousand, that a cue makes this alien speak.
    fn cue_odds(self, cue: Cue) -> u32 {
        let lively = matches!(self, Chatter::Lively);
        match (self, cue) {
            (Chatter::Off, _) => 0,
            (_, Cue::SongChange) => {
                if lively {
                    600
                } else {
                    300
                }
            }
            _ => {
                if lively {
                    300
                } else {
                    120
                }
            }
        }
    }

    /// The chance, per thousand, that this alien answers another's bubble.
    fn reply_odds(self) -> u32 {
        match self {
            Chatter::Off => 0,
            Chatter::Rare => 200,
            Chatter::Lively => 450,
        }
    }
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
    }

    fn may_speak(&self, level: Chatter, now_ms: u64) -> bool {
        let own = level.own_every_ms();
        level != Chatter::Off
            && after(self.asked_ms, own, now_ms)
            && after(self.mine_ms, own, now_ms)
            && after(self.room_ms, AUTO_GAP_MS, now_ms)
    }

    /// Whether this alien says something about `cue` at `now_ms`, and what.
    pub fn cue(&mut self, level: Chatter, cue: Cue, now_ms: u64, roll: u32) -> Option<Quip> {
        if !self.may_speak(level, now_ms) || roll % 1000 >= level.cue_odds(cue) {
            return None;
        }
        let lines = cue.lines().len() as u32;
        let quip = Quip::new(cue, ((roll / 1000) % lines) as u8)?;
        self.asked_ms = Some(now_ms);
        Some(quip)
    }

    /// Whether this alien, member `me`, answers `said`, which the room showed at `now_ms`, and if
    /// so when to send the answer and what it is. It answers typed words and quips of other
    /// aliens, never a reply, so no chain of answers can start.
    pub fn answer(
        &mut self,
        level: Chatter,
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
        if said.from == me || roll % 1000 >= level.reply_odds() {
            return None;
        }
        // The answer goes once the bubble has gone, after a short pause of its own.
        let send_ms = now_ms + BUBBLE_MS + 300 + u64::from((roll / 1000) % 1500);
        // A reply to typed words starts an exchange, so it must keep the room's gap. A reply to a
        // quip is part of the quip's exchange.
        let starts = fits.is_none();
        let free = level != Chatter::Off
            && after(self.mine_ms, level.own_every_ms(), send_ms)
            && (!starts || after(self.room_ms, AUTO_GAP_MS, send_ms));
        if !free {
            return None;
        }
        let suits: Vec<u8> = REPLIES
            .iter()
            .enumerate()
            .filter(|(_, (fit, _))| *fit == Fit::Any || fits.is_some_and(|c| *fit == Fit::Cue(c)))
            .map(|(i, _)| i as u8)
            .collect();
        let line = suits[((roll / 1_500_000) as usize) % suits.len()];
        let reply = Reply::new(said.id, line)?;
        self.mine_ms = Some(send_ms);
        Some((send_ms, reply))
    }
}

/// What the room plays, as a quip about the music sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OnAir {
    /// Nothing on stage.
    #[default]
    Nothing,
    /// A queue entry, and which of its plays: a repeat is a new song.
    Entry { id: u32, play: u32 },
    /// A live share, and the title and artist of the song it shows, if it shows one.
    Live {
        key: StreamKey,
        song: Option<(String, String)>,
    },
}

impl OnAir {
    /// What member `me` sees on stage in `state`, with the songs the room's shares show: the seat
    /// `me` holds, or the first seat when it holds none.
    pub fn of(state: &RoomState, me: MemberIdx, shown: &Shown) -> OnAir {
        let seat = state.seat_of(me).or(state.stage.first());
        let Some(key) = seat
            .map(|s| s.key)
            .filter(|_| state.members.contains_key(&me))
        else {
            return OnAir::Nothing;
        };
        let Some(c) = stage_controls(state, me).into_iter().find(|c| c.key == key) else {
            // A member's queue holds a seat before its queue task publishes it, and
            // `stage_controls` sees no seat until then. Its playing track is the song from the
            // start, so taking the stage cues a new song, not an empty stage.
            let pending = (key.source == SourceId::QUEUE)
                .then(|| state.playing_track(key.member))
                .flatten();
            return pending.map_or(OnAir::Nothing, |e| OnAir::Entry {
                id: e.id,
                play: e.played,
            });
        };
        match (c.kind, c.entry) {
            (StageKind::Queued, Some(id)) => {
                let play = state
                    .queue
                    .iter()
                    .find(|e| e.id == id)
                    .map_or(0, |e| e.played);
                OnAir::Entry { id, play }
            }
            _ => OnAir::Live {
                key: c.key,
                song: shown
                    .get(&c.key)
                    .map(|p| (p.title.clone(), p.artist.clone())),
            },
        }
    }

    /// What going from `self` to `next` gives an alien to say: a new song, a new share on stage,
    /// or an empty stage. `self` is what [`OnAir::then`] kept. A share that stops showing its song
    /// has not changed songs, and nor has one that shows its first song: taking the stage cued.
    pub fn cue(&self, next: &OnAir) -> Option<Cue> {
        match (self, next) {
            (a, b) if a == b => None,
            (_, OnAir::Nothing) => Some(Cue::StageEmpty),
            (OnAir::Live { key: a, song: s }, OnAir::Live { key: b, song: t })
                if a == b && (s.is_none() || t.is_none()) =>
            {
                None
            }
            _ => Some(Cue::SongChange),
        }
    }

    /// What the next [`OnAir::cue`] compares with after `next`: `next`, except that a share which
    /// stops showing its song keeps the last one it showed, so showing it again is no new song.
    pub fn then(self, next: OnAir) -> OnAir {
        match (&self, &next) {
            (
                OnAir::Live {
                    key: a,
                    song: Some(_),
                },
                OnAir::Live { key: b, song: None },
            ) if a == b => self,
            _ => next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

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
        for (cue, line) in [(0u8, 6u8), (1, 4), (6, 0)] {
            let raw = postcard::to_stdvec(&(cue, line)).unwrap();
            assert!(postcard::from_bytes::<Quip>(&raw).is_err(), "{cue} {line}");
        }
        let raw = postcard::to_stdvec(&(9u64, REPLIES.len() as u8)).unwrap();
        assert!(postcard::from_bytes::<Reply>(&raw).is_err());
        // An answer to an id no floor reaches.
        let raw = postcard::to_stdvec(&(MAX_COUNT + 1, 0u8)).unwrap();
        assert!(postcard::from_bytes::<Reply>(&raw).is_err());
        assert!(Reply::new(MAX_COUNT, 0).is_some());
        assert!(postcard::from_bytes::<Reaction>(&[10]).is_err());
        // Every good one comes back as it went.
        for cue in Cue::ALL {
            for line in 0..cue.lines().len() as u8 {
                let q = Quip::new(cue, line).unwrap();
                let back: Quip = postcard::from_bytes(&postcard::to_stdvec(&q).unwrap()).unwrap();
                assert_eq!(back, q);
            }
        }
        for r in Reaction::ALL {
            let back: Reaction = postcard::from_bytes(&postcard::to_stdvec(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
    }

    #[test]
    fn the_canned_lines_fit_a_bubble_and_every_cue_has_answers() {
        for cue in Cue::ALL {
            let lines = cue.lines();
            assert!(lines.len() >= 4, "{cue:?} has a handful of lines");
            assert!(lines.len() <= usize::from(u8::MAX));
            for line in lines {
                assert!(
                    Words::new(line).is_some_and(|w| w.as_str() == *line),
                    "{line}"
                );
            }
            assert!(
                REPLIES.iter().any(|(f, _)| *f == Fit::Cue(cue)),
                "{cue:?} has an answer of its own"
            );
        }
        for (_, line) in REPLIES {
            assert!(
                Words::new(line).is_some_and(|w| w.as_str() == *line),
                "{line}"
            );
        }
        let mut all: Vec<&str> = QUIPS.iter().flat_map(|l| l.iter().copied()).collect();
        all.extend(REPLIES.iter().map(|(_, l)| *l));
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "no line twice");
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
            assert_eq!(q.cue(Chatter::Off, Cue::SongChange, 1_000_000, roll), None);
        }
        let theirs = Said {
            id: 4,
            from: MemberIdx(2),
            say: quip(),
        };
        assert_eq!(q.answer(Chatter::Off, me, &theirs, 0, 0), None);
        // Lively with a roll of 0 always answers a quip, never a reply or a reaction or itself.
        assert!(q.answer(Chatter::Lively, me, &theirs, 0, 0).is_some());
        let mut q = Quipper::new();
        for say in [reply(4), Say::React(Reaction::Ufo)] {
            let s = Said {
                id: 5,
                from: MemberIdx(2),
                say,
            };
            assert_eq!(q.answer(Chatter::Lively, me, &s, 0, 0), None);
        }
        let mine = Said {
            id: 6,
            from: me,
            say: quip(),
        };
        assert_eq!(q.answer(Chatter::Lively, me, &mine, 0, 0), None);
    }

    #[test]
    fn an_answer_fits_what_it_answers() {
        for cue in Cue::ALL {
            for roll in (0..2_000_000_000u32).step_by(7_919_993) {
                let said = Said {
                    id: 1,
                    from: MemberIdx(2),
                    say: Say::Quip(Quip::new(cue, 0).unwrap()),
                };
                let mut q = Quipper::new();
                if let Some((at, r)) = q.answer(Chatter::Lively, MemberIdx(1), &said, 0, roll) {
                    assert!(
                        (BUBBLE_MS..=BUBBLE_MS + REPLY_WINDOW_MS).contains(&at),
                        "{at}"
                    );
                    let fit = REPLIES[usize::from(r.line)].0;
                    assert!(
                        fit == Fit::Any || fit == Fit::Cue(cue),
                        "{fit:?} for {cue:?}"
                    );
                }
            }
        }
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
        assert_eq!(q.cue(Chatter::Lively, Cue::Loud, AUTO_GAP_MS - 1, 0), None);
        assert!(q.cue(Chatter::Lively, Cue::Loud, AUTO_GAP_MS, 0).is_some());
        assert_eq!(
            q.cue(
                Chatter::Lively,
                Cue::Loud,
                AUTO_GAP_MS + AUTO_MEMBER_EVERY_MS - 1,
                0
            ),
            None
        );
        assert!(
            q.cue(
                Chatter::Lively,
                Cue::Loud,
                AUTO_GAP_MS + AUTO_MEMBER_EVERY_MS,
                0
            )
            .is_some()
        );
        // Rare waits longer, and a roll over the odds says nothing.
        let mut q = Quipper::new();
        assert!(q.cue(Chatter::Rare, Cue::SongChange, 0, 0).is_some());
        assert_eq!(
            q.cue(Chatter::Rare, Cue::SongChange, AUTO_MEMBER_EVERY_MS, 0),
            None
        );
        assert_eq!(
            Quipper::new().cue(Chatter::Rare, Cue::SongChange, 0, 300),
            None
        );
        assert!(
            Quipper::new()
                .cue(Chatter::Rare, Cue::SongChange, 0, 299)
                .is_some()
        );
    }

    #[test]
    fn an_alien_whose_quip_lost_the_race_answers_the_one_that_won() {
        let (a, b) = (MemberIdx(0), MemberIdx(1));
        let (mut qa, mut qb) = (Quipper::new(), Quipper::new());
        let mut f = Floor::new();
        // A new song: both aliens quip at once, and the host shows the first to arrive.
        let wa = qa.cue(Chatter::Rare, Cue::SongChange, 0, 0).unwrap();
        let wb = qb.cue(Chatter::Rare, Cue::SongChange, 0, 0).unwrap();
        let shown = f.offer(a, P, Say::Quip(wa), 0).unwrap();
        assert_eq!(f.offer(b, Q, Say::Quip(wb), 5), Err(Hush::RoomBusy));
        qa.heard(a, &shown, 20);
        qb.heard(b, &shown, 20);
        // The winner does not answer itself, and the loser answers once the quip has gone.
        assert_eq!(qa.answer(Chatter::Rare, a, &shown, 20, 0), None);
        let (at, reply) = qb.answer(Chatter::Rare, b, &shown, 20, 0).unwrap();
        let answer = f.offer(b, Q, Say::Reply(reply), at).unwrap();
        qa.heard(a, &answer, at);
        qb.heard(b, &answer, at);
        // Then each keeps quiet for its own gap from when the room showed what it said.
        let (a_free, b_free) = (20 + AUTO_MEMBER_EVERY_MS, at + AUTO_MEMBER_EVERY_MS);
        assert_eq!(qa.cue(Chatter::Lively, Cue::Loud, a_free - 1, 0), None);
        assert_eq!(qb.cue(Chatter::Lively, Cue::Loud, b_free - 1, 0), None);
        assert!(qa.cue(Chatter::Lively, Cue::Loud, a_free, 0).is_some());
        assert!(qb.cue(Chatter::Lively, Cue::Loud, b_free, 0).is_some());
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

    mod on_air {
        use std::sync::Arc;

        use super::*;
        use crate::ids::{PeerAddr, SourceId};
        use crate::playing::Playing;
        use crate::room::{Intent, ModeKind, SourceInfo, SourceKind, apply, join};

        fn go(s: &mut RoomState, who: u8, intent: Intent) {
            apply(s, MemberIdx(who), intent, 0).unwrap();
        }

        fn publish(s: &mut RoomState, who: u8, src: u8) {
            let info = SourceInfo {
                label: "x".into(),
                kind: SourceKind::Apps,
                remote: Default::default(),
            };
            go(s, who, Intent::Publish(SourceId(src), info));
        }

        fn room() -> RoomState {
            let mut s = RoomState::default();
            for i in 0..2 {
                let name = format!("m{i}").into();
                join(&mut s, PeerId([i; 32]), name, PeerAddr::default()).unwrap();
            }
            s
        }

        fn song(title: &str) -> Arc<Playing> {
            Arc::new(Playing {
                title: title.into(),
                artist: "band".into(),
                art: None,
                paused: false,
            })
        }

        /// The cues a member sees, one per step, keeping what the driver keeps.
        fn cues(steps: &[OnAir]) -> Vec<Option<Cue>> {
            let mut kept = steps[0].clone();
            steps[1..]
                .iter()
                .map(|next| {
                    let cue = kept.cue(next);
                    kept = kept.clone().then(next.clone());
                    cue
                })
                .collect()
        }

        #[test]
        fn a_new_song_a_new_share_and_an_empty_stage_are_cues() {
            let mut s = room();
            let me = MemberIdx(1);
            let mut shown = Shown::new();
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            publish(&mut s, 0, 0);
            let key = s.first_seat().unwrap();
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("one"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("one"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("two"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.remove(&key);
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("two"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.remove(&key);
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("three"));
            steps.push(OnAir::of(&s, me, &shown));
            go(&mut s, 0, Intent::Unpublish(SourceId(0)));
            steps.push(OnAir::of(&s, me, &shown));
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // a share took the stage
                    None,                  // it showed its first song: one cue per share
                    None,                  // the same song again
                    Some(Cue::SongChange), // the next song
                    None,                  // it stopped showing it
                    None,                  // and showed the same one again
                    None,                  // a blank between songs
                    Some(Cue::SongChange), // then a new one
                    Some(Cue::StageEmpty),
                ]
            );
        }

        #[test]
        fn each_queued_play_is_a_new_song() {
            let mut s = room();
            let me = MemberIdx(0);
            let shown = Shown::new();
            go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
            let enqueue = Intent::Enqueue {
                title: "song".into(),
                duration_ms: Some(1000),
            };
            go(&mut s, 1, enqueue.clone());
            go(&mut s, 1, enqueue);
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            publish(&mut s, 1, SourceId::QUEUE.0);
            steps.push(OnAir::of(&s, me, &shown));
            let (id, play) = (s.queue[0].id, s.queue[0].played);
            go(&mut s, 1, Intent::TrackEnded { id, play });
            steps.push(OnAir::of(&s, me, &shown));
            assert_eq!(cues(&steps), [Some(Cue::SongChange), Some(Cue::SongChange)]);
            assert!(matches!(steps[2], OnAir::Entry { id: next, .. } if next != id));
        }

        #[test]
        fn a_personal_queue_taking_the_stage_is_a_new_song() {
            let mut s = room();
            let me = MemberIdx(0);
            let shown = Shown::new();
            publish(&mut s, 0, 0);
            let enqueue = Intent::Enqueue {
                title: "song".into(),
                duration_ms: Some(1000),
            };
            go(&mut s, 1, enqueue.clone());
            go(&mut s, 1, enqueue);
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            let queue = StreamKey {
                member: MemberIdx(1),
                source: SourceId::QUEUE,
            };
            // Open mode puts the queue on stage before its owner's queue task publishes it.
            go(&mut s, 1, Intent::TakeStage(queue));
            assert_eq!(s.first_seat(), Some(queue));
            steps.push(OnAir::of(&s, me, &shown));
            publish(&mut s, 1, SourceId::QUEUE.0);
            steps.push(OnAir::of(&s, me, &shown));
            for _ in 0..2 {
                let e = s.playing_tracks().next().unwrap();
                let (id, play) = (e.id, e.played);
                go(&mut s, 1, Intent::TrackEnded { id, play });
                steps.push(OnAir::of(&s, me, &shown));
            }
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // the queue took the stage: its first track is the song
                    None,                  // its owner published it
                    Some(Cue::SongChange), // the next track
                    Some(Cue::StageEmpty), // the queue ran out and left the stage free
                ]
            );
        }

        #[test]
        fn in_multi_a_member_hears_about_its_own_seat_else_the_first() {
            let mut s = room();
            let (host, ann) = (MemberIdx(0), MemberIdx(1));
            let bo = MemberIdx(2);
            join(&mut s, PeerId([2; 32]), "m2".into(), PeerAddr::default()).unwrap();
            publish(&mut s, 1, 0);
            go(&mut s, 0, Intent::SetMode(ModeKind::Multi));
            publish(&mut s, 2, 0);
            let key = |m: MemberIdx| StreamKey {
                member: m,
                source: SourceId(0),
            };
            let mut shown = Shown::new();
            shown.insert(key(ann), song("Ann's"));
            shown.insert(key(bo), song("Bo's"));
            let on_air = |me| match OnAir::of(&s, me, &shown) {
                OnAir::Live { key, song } => (key.member, song.map(|(t, _)| t)),
                other => panic!("{other:?}"),
            };
            assert_eq!(on_air(ann), (ann, Some("Ann's".into())));
            assert_eq!(on_air(bo), (bo, Some("Bo's".into())), "its own seat");
            assert_eq!(
                on_air(host),
                (ann, Some("Ann's".into())),
                "no seat: the first"
            );
        }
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

        /// Quippers that follow the room's bubbles never ask for more than the floor allows: on
        /// any run of cues, every automatic bubble they send gets through.
        #[test]
        fn quippers_ask_only_for_what_the_floor_allows(
            cues in proptest::collection::vec((0usize..6, 1_000u64..90_000, any::<u32>()), 1..200),
            lively in any::<bool>(),
            members in 2u8..6,
        ) {
            let level = if lively { Chatter::Lively } else { Chatter::Rare };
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
                let Some(quip) = qs[usize::from(who.0)].cue(level, Cue::ALL[cue], now, roll) else { continue };
                let said = f.offer(who, PeerId([who.0; 32]), Say::Quip(quip), now);
                prop_assert!(said.is_ok(), "a quip the quipper chose was refused: {:?}", said);
                let said = said.unwrap();
                for (i, q) in qs.iter_mut().enumerate() {
                    let me = MemberIdx(i as u8);
                    q.heard(me, &said, now);
                    if let Some((at, r)) = q.answer(level, me, &said, now, roll.rotate_left(i as u32 * 7)) {
                        pending.push((at, me, r));
                    }
                }
            }
            prop_assert!(refused.iter().all(|h| matches!(h, Hush::Answered | Hush::NotAnswerable)), "{:?}", refused);
        }
    }
}

//! An alien's temperament: five traits, each a [`Step`] from 0 to 4 with 2 in the middle, that
//! change what a member's own alien does, and a bubble [`Tint`] that styles what it says. Both are
//! the member's own choice. The room sees them as a member's [`crate::looks::Looks`]; the aliens
//! of other members use them only to draw it.
//!
//! The middle of every trait is how the aliens behaved before temperaments, and `chatty` at its
//! old three levels is exactly [`Chatter`]: Off, Rare and Lively (see [`Temperament::from_chatter`]).

use serde::{Deserialize, Serialize};

use crate::chatter::{Chatter, Cue, Feeling};

/// How strong one trait is: 0 to 4, with [`Step::MID`] in the middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Step(u8);

impl Step {
    pub const MIN: Step = Step(0);
    pub const MID: Step = Step(2);
    pub const MAX: Step = Step(4);
    /// How many steps a trait has.
    pub const COUNT: usize = 5;

    /// `None` past the last step.
    pub fn new(n: u8) -> Option<Step> {
        (usize::from(n) < Step::COUNT).then_some(Step(n))
    }

    /// Total: a byte past the last step, `UNSET` included, is the middle.
    pub fn from_byte(b: u8) -> Step {
        Step::new(b).unwrap_or(Step::MID)
    }

    pub fn get(self) -> u8 {
        self.0
    }

    fn index(self) -> usize {
        usize::from(self.0)
    }

    /// The step on the other side of the middle: 0 and 4 swap, 1 and 3 swap.
    fn flipped(self) -> Step {
        Step(Step::MAX.0 - self.0)
    }
}

impl Default for Step {
    fn default() -> Step {
        Step::MID
    }
}

impl TryFrom<u8> for Step {
    type Error = &'static str;
    fn try_from(n: u8) -> Result<Step, &'static str> {
        Step::new(n).ok_or("no such step")
    }
}

impl From<Step> for u8 {
    fn from(s: Step) -> u8 {
        s.0
    }
}

/// How far a feeling's line weight moves from [`NEUTRAL_WEIGHT`], by step: a quarter to four times.
const WEIGHTS: [u32; Step::COUNT] = [4, 8, 16, 32, 64];
/// The weight of a line whose feeling no trait leans on. Every line weighs this at the middle.
pub const NEUTRAL_WEIGHT: u32 = 16;

/// The chance, per thousand, that a cue which starts a song makes this alien speak, by `chatty`.
const SONG_ODDS: [u32; Step::COUNT] = [0, 150, 300, 450, 600];
/// The same for every other cue.
const OTHER_ODDS: [u32; Step::COUNT] = [0, 60, 120, 200, 300];
/// The chance, per thousand, that this alien answers another's bubble, by `chatty`.
const REPLY_ODDS: [u32; Step::COUNT] = [0, 100, 200, 320, 450];
/// The least time between two of this alien's own automatic bubbles, by `chatty`. Never below the
/// floor's own gap for a member (`AUTO_MEMBER_EVERY_MS`, 2 min).
const OWN_EVERY_MS: [u64; Step::COUNT] = [u64::MAX, 480_000, 300_000, 180_000, 120_000];

/// The five traits. Each sits at [`Step::MID`] by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Temperament {
    /// How much it says on its own. 0 is silent, and hides the other aliens' quips here.
    pub chatty: Step,
    /// How often it says things in an excited voice rather than a chill one.
    pub excitable: Step,
    /// How easily it joins in with the room's love for a song: the app's `wonOver` in `feelings.ts`.
    pub easy: Step,
    /// How hard it dances: the app scales its sway by this.
    pub party: Step,
    /// How often it says things in a smug or weird voice rather than a wholesome one.
    pub sass: Step,
}

impl Temperament {
    /// The temperament a saved [`Chatter`] means: its `chatty` step, the rest in the middle.
    pub fn from_chatter(c: Chatter) -> Temperament {
        let chatty = match c {
            Chatter::Off => Step::MIN,
            Chatter::Rare => Step::MID,
            Chatter::Lively => Step::MAX,
        };
        Temperament {
            chatty,
            ..Temperament::default()
        }
    }

    /// The nearest [`Chatter`], which the settings file keeps for older builds to read.
    pub fn chatter(&self) -> Chatter {
        match self.chatty.get() {
            0 => Chatter::Off,
            1 | 2 => Chatter::Rare,
            _ => Chatter::Lively,
        }
    }

    /// This alien never speaks on its own, and the other aliens' quips and answers are hidden
    /// from its member.
    pub fn silent(&self) -> bool {
        self.chatty == Step::MIN
    }

    /// The least time between two of this alien's own automatic bubbles.
    pub fn own_every_ms(&self) -> u64 {
        OWN_EVERY_MS[self.chatty.index()]
    }

    /// The chance, per thousand, that `cue` makes this alien speak.
    pub fn cue_odds(&self, cue: Cue) -> u32 {
        let odds = if cue.starts_song() {
            &SONG_ODDS
        } else {
            &OTHER_ODDS
        };
        odds[self.chatty.index()]
    }

    /// The chance, per thousand, that this alien answers another's bubble.
    pub fn reply_odds(&self) -> u32 {
        REPLY_ODDS[self.chatty.index()]
    }

    /// How likely a canned line in `feeling` is to be drawn, [`NEUTRAL_WEIGHT`] being the middle.
    /// `excitable` leans toward excited lines and away from chill ones, `sass` toward smug and
    /// weird ones and away from wholesome ones, each from a quarter to four times. Confused and
    /// plain lines never move. With every trait in the middle every line weighs the same.
    pub fn weight(&self, feeling: Feeling) -> u32 {
        match feeling {
            Feeling::Excited => WEIGHTS[self.excitable.index()],
            Feeling::Chill => WEIGHTS[self.excitable.flipped().index()],
            Feeling::Smug | Feeling::Weird => WEIGHTS[self.sass.index()],
            Feeling::Wholesome => WEIGHTS[self.sass.flipped().index()],
            Feeling::Confused | Feeling::Plain => NEUTRAL_WEIGHT,
        }
    }
}

/// What a bubble's edge looks like, on top of the feeling's own colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Finish {
    #[default]
    None,
    Outline,
    Glow,
    Shine,
}

impl Finish {
    /// In wire order: a finish's byte is its index here.
    pub const ALL: [Finish; 4] = [Finish::None, Finish::Outline, Finish::Glow, Finish::Shine];

    pub fn to_byte(self) -> u8 {
        Finish::ALL.iter().position(|f| *f == self).unwrap_or(0) as u8
    }

    /// Total: a byte past the last finish, `UNSET` included, is the default.
    pub fn from_byte(b: u8) -> Finish {
        Finish::ALL.get(usize::from(b)).copied().unwrap_or_default()
    }
}

/// The color a [`Finish`] takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TintColor {
    /// The sender's own alien color.
    #[default]
    Alien,
    Lemon,
    Cyan,
    Pink,
    Lime,
    White,
    Rainbow,
}

impl TintColor {
    /// In wire order: a color's byte is its index here.
    pub const ALL: [TintColor; 7] = [
        TintColor::Alien,
        TintColor::Lemon,
        TintColor::Cyan,
        TintColor::Pink,
        TintColor::Lime,
        TintColor::White,
        TintColor::Rainbow,
    ];

    pub fn to_byte(self) -> u8 {
        TintColor::ALL.iter().position(|c| *c == self).unwrap_or(0) as u8
    }

    /// Total: a byte past the last color, `UNSET` included, is the default.
    pub fn from_byte(b: u8) -> TintColor {
        TintColor::ALL
            .get(usize::from(b))
            .copied()
            .unwrap_or_default()
    }
}

/// How a member's bubbles are tinted. The feeling's color always shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tint {
    pub finish: Finish,
    pub color: TintColor,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chatter::{AUTO_MEMBER_EVERY_MS, Feeling};

    fn at(f: impl Fn(&mut Temperament, Step), step: u8) -> Temperament {
        let mut t = Temperament::default();
        f(&mut t, Step::new(step).unwrap());
        t
    }

    #[test]
    fn a_step_is_zero_to_four_and_the_middle_is_two() {
        assert_eq!(Step::new(4), Some(Step::MAX));
        assert_eq!(Step::new(5), None);
        assert_eq!(Step::default(), Step::MID);
        assert_eq!(Step::from_byte(1), Step::new(1).unwrap());
        for b in [5, 6, 200, 255] {
            assert_eq!(Step::from_byte(b), Step::MID);
        }
        assert!(serde_json::from_str::<Step>("5").is_err());
        assert_eq!(serde_json::from_str::<Step>("3").unwrap().get(), 3);
        assert_eq!(Temperament::default().chatty, Step::MID);
    }

    #[test]
    fn a_neutral_temperament_weighs_every_line_alike() {
        let t = Temperament::default();
        for f in Feeling::ALL {
            assert_eq!(t.weight(f), NEUTRAL_WEIGHT, "{f:?}");
        }
    }

    #[test]
    fn excitable_trades_excited_lines_for_chill_ones() {
        let w = |s, f| at(|t, s| t.excitable = s, s).weight(f);
        assert_eq!(
            [0, 1, 2, 3, 4].map(|s| w(s, Feeling::Excited)),
            [4, 8, 16, 32, 64]
        );
        assert_eq!(
            [0, 1, 2, 3, 4].map(|s| w(s, Feeling::Chill)),
            [64, 32, 16, 8, 4]
        );
        for f in [
            Feeling::Smug,
            Feeling::Weird,
            Feeling::Wholesome,
            Feeling::Confused,
        ] {
            assert_eq!(w(0, f), NEUTRAL_WEIGHT, "{f:?}");
        }
    }

    #[test]
    fn sass_trades_wholesome_lines_for_smug_and_weird_ones() {
        let w = |s, f| at(|t, s| t.sass = s, s).weight(f);
        for f in [Feeling::Smug, Feeling::Weird] {
            assert_eq!([0, 1, 2, 3, 4].map(|s| w(s, f)), [4, 8, 16, 32, 64]);
        }
        assert_eq!(
            [0, 1, 2, 3, 4].map(|s| w(s, Feeling::Wholesome)),
            [64, 32, 16, 8, 4]
        );
        assert_eq!(w(4, Feeling::Excited), NEUTRAL_WEIGHT);
        assert_eq!(w(4, Feeling::Plain), NEUTRAL_WEIGHT);
    }

    #[test]
    fn chatter_maps_to_chatty_and_back() {
        for c in [Chatter::Off, Chatter::Rare, Chatter::Lively] {
            let t = Temperament::from_chatter(c);
            assert_eq!(t.chatter(), c);
            assert_eq!(
                (t.excitable, t.easy, t.party, t.sass),
                (Step::MID, Step::MID, Step::MID, Step::MID)
            );
        }
        assert_eq!(
            Temperament::from_chatter(Chatter::default()),
            Temperament::default()
        );
        let by_step = [0, 1, 2, 3, 4].map(|s| at(|t, s| t.chatty = s, s).chatter());
        assert_eq!(
            by_step,
            [
                Chatter::Off,
                Chatter::Rare,
                Chatter::Rare,
                Chatter::Lively,
                Chatter::Lively
            ]
        );
        assert!(Temperament::from_chatter(Chatter::Off).silent());
        assert!(!Temperament::default().silent());
    }

    #[test]
    fn chatty_never_quips_more_often_than_the_floor_lets_a_member() {
        for s in 1..5 {
            let t = at(|t, s| t.chatty = s, s);
            assert!(t.own_every_ms() >= AUTO_MEMBER_EVERY_MS, "{s}");
        }
        assert_eq!(at(|t, s| t.chatty = s, 0).own_every_ms(), u64::MAX);
        // Each step is chattier than the one before.
        for cue in Cue::ALL {
            let odds: Vec<u32> = (0..5)
                .map(|s| at(|t, s| t.chatty = s, s).cue_odds(cue))
                .collect();
            assert!(odds.windows(2).all(|w| w[0] < w[1]), "{cue:?} {odds:?}");
        }
    }

    #[test]
    fn finish_and_color_bytes_are_total() {
        for (i, f) in Finish::ALL.into_iter().enumerate() {
            assert_eq!(f.to_byte(), i as u8);
            assert_eq!(Finish::from_byte(i as u8), f);
        }
        for (i, c) in TintColor::ALL.into_iter().enumerate() {
            assert_eq!(c.to_byte(), i as u8);
            assert_eq!(TintColor::from_byte(i as u8), c);
        }
        for b in [4, 7, 100, 255] {
            assert_eq!(Finish::from_byte(b), Finish::None);
        }
        for b in [7, 100, 255] {
            assert_eq!(TintColor::from_byte(b), TintColor::Alien);
        }
    }

    #[test]
    fn the_ui_sees_camel_case_names() {
        let t = Temperament {
            chatty: Step::new(4).unwrap(),
            ..Temperament::default()
        };
        assert_eq!(
            serde_json::to_value(t).unwrap(),
            serde_json::json!({"chatty": 4, "excitable": 2, "easy": 2, "party": 2, "sass": 2})
        );
        let tint = Tint {
            finish: Finish::Glow,
            color: TintColor::Rainbow,
        };
        assert_eq!(
            serde_json::to_value(tint).unwrap(),
            serde_json::json!({"finish": "glow", "color": "rainbow"})
        );
        // A missing trait is the middle, and an unknown key is ignored.
        let t: Temperament = serde_json::from_str(r#"{"sass": 0, "mood": 9}"#).unwrap();
        assert_eq!((t.sass.get(), t.chatty), (0, Step::MID));
        assert!(serde_json::from_str::<Temperament>(r#"{"sass": 5}"#).is_err());
    }
}

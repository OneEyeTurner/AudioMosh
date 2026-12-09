//! A member's looks: the bytes that say how their alien and its bubbles are drawn, which every
//! member's app reads to draw them. One message carries them all, so the host paces them and
//! restates them in one place (see ARCHITECTURE.md, Speech bubbles).
//!
//! The layout is positional, one byte per part, and it only grows at the end:
//!
//! | bytes | part |
//! |---|---|
//! | 0 | stage mark |
//! | 1-5 | saucer |
//! | 6-24 | alien parts: a [`Look`] |
//! | 25-37 | saucer extras |
//! | 38-42 | temperament: chatty, excitable, easy, party, sass |
//! | 43-44 | bubble tint: finish, color |
//!
//! Byte [`UNSET`] means "no choice" for every part, and a reader takes a missing byte, `UNSET` or
//! a byte past a part's options as that part's default. So an older writer, a newer one and a
//! peer that never sends looks all read the same way. A sender that only sets some parts leaves
//! the others `UNSET`.

use serde::{Deserialize, Serialize};

use crate::look::{LOOK_BYTES, Look};
use crate::temper::{Finish, Step, Temperament, Tint, TintColor};

/// The longest looks a peer may send.
pub const MAX_LOOKS: usize = 64;
/// A part with no choice.
pub const UNSET: u8 = 255;
/// Where the alien's [`LOOK_BYTES`] start.
pub const ALIEN_AT: usize = 6;
/// Where the temperament's five bytes start.
pub const TEMPERAMENT_AT: usize = 38;
/// Where the bubble tint's two bytes start.
pub const TINT_AT: usize = 43;
/// How long the looks this build writes are.
const WRITTEN: usize = TINT_AT + 2;

/// A member's looks as bytes. At most [`MAX_LOOKS`] long: decoding does not check it, so a frame
/// carrying more fails in `validate` as a limit, and no code holds one that long.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Looks(Vec<u8>);

impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Looks({} bytes)", self.0.len())
    }
}

impl Looks {
    /// The looks this build writes: every part this build does not set `UNSET`, then the
    /// temperament and the tint.
    pub fn new(temperament: Temperament, tint: Tint) -> Looks {
        let mut bytes = vec![UNSET; WRITTEN];
        let Temperament {
            chatty,
            excitable,
            easy,
            party,
            sass,
        } = temperament;
        bytes[TEMPERAMENT_AT..TINT_AT]
            .copy_from_slice(&[chatty, excitable, easy, party, sass].map(Step::get));
        bytes[TINT_AT] = tint.finish.to_byte();
        bytes[TINT_AT + 1] = tint.color.to_byte();
        Looks(bytes)
    }

    /// These looks wearing `look`: its bytes in the alien's place, which [`Looks::new`] leaves
    /// `UNSET`.
    pub fn with_alien(mut self, look: &Look) -> Looks {
        let end = ALIEN_AT + LOOK_BYTES;
        if self.0.len() < end {
            self.0.resize(end, UNSET);
        }
        self.0[ALIEN_AT..end].copy_from_slice(&look.bytes());
        self
    }

    /// `None` for more than [`MAX_LOOKS`] bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Looks> {
        (bytes.len() <= MAX_LOOKS).then_some(Looks(bytes))
    }

    /// Looks of any length, for tests of the limit.
    #[cfg(test)]
    pub(crate) fn unchecked(bytes: Vec<u8>) -> Looks {
        Looks(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether these looks are within the limit a peer may send.
    pub fn within_limit(&self) -> bool {
        self.0.len() <= MAX_LOOKS
    }

    /// The byte of the part at `at`: `UNSET` when the looks end before it.
    fn byte(&self, at: usize) -> u8 {
        self.0.get(at).copied().unwrap_or(UNSET)
    }

    /// The five traits, each in the middle when its byte is missing, `UNSET` or past the last step.
    pub fn temperament(&self) -> Temperament {
        let step = |i: usize| Step::from_byte(self.byte(TEMPERAMENT_AT + i));
        Temperament {
            chatty: step(0),
            excitable: step(1),
            easy: step(2),
            party: step(3),
            sass: step(4),
        }
    }

    /// The alien, read over `base`, the member's own avatar as [`Look::from_old`] reads it: each
    /// part whose byte is missing, `UNSET` or unknown is the base's.
    pub fn alien(&self, base: Look) -> Look {
        let end = self.0.len().min(ALIEN_AT + LOOK_BYTES);
        let bytes = self.0.get(ALIEN_AT..end).unwrap_or_default();
        Look::parse(bytes, base).unwrap_or(base)
    }

    /// The bubble tint, each part its default when its byte is missing, `UNSET` or unknown.
    pub fn tint(&self) -> Tint {
        Tint {
            finish: Finish::from_byte(self.byte(TINT_AT)),
            color: TintColor::from_byte(self.byte(TINT_AT + 1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> (Temperament, Tint) {
        let t = Temperament {
            chatty: Step::new(4).unwrap(),
            excitable: Step::new(0).unwrap(),
            easy: Step::new(3).unwrap(),
            party: Step::new(1).unwrap(),
            sass: Step::new(4).unwrap(),
        };
        let tint = Tint {
            finish: Finish::Shine,
            color: TintColor::Pink,
        };
        (t, tint)
    }

    #[test]
    fn the_layout_is_pinned() {
        let (t, tint) = some();
        let looks = Looks::new(t, tint);
        let bytes = looks.as_bytes();
        assert_eq!(bytes.len(), 45);
        assert!(bytes[..TEMPERAMENT_AT].iter().all(|&b| b == UNSET));
        assert_eq!(&bytes[TEMPERAMENT_AT..], &[4, 0, 3, 1, 4, 3, 3]);
        assert_eq!(ALIEN_AT, 6);
        assert_eq!(ALIEN_AT + LOOK_BYTES, 25);
        assert_eq!(TEMPERAMENT_AT, 38);
        assert_eq!(TINT_AT, 43);
        assert_eq!(UNSET, 255);
        assert_eq!(MAX_LOOKS, 64);
    }

    #[test]
    fn looks_read_back_what_was_written() {
        let (t, tint) = some();
        let looks = Looks::new(t, tint);
        assert_eq!((looks.temperament(), looks.tint()), (t, tint));
        let plain = Looks::new(Temperament::default(), Tint::default());
        assert_eq!(plain.temperament(), Temperament::default());
        assert_eq!(plain.tint(), Tint::default());
    }

    #[test]
    fn a_missing_unset_or_unknown_byte_is_the_default() {
        let none = Looks::default();
        assert_eq!(none.temperament(), Temperament::default());
        assert_eq!(none.tint(), Tint::default());
        // A writer from before the tint: only the temperament is there.
        let (t, _) = some();
        let mut short = Looks::new(t, Tint::default()).0;
        short.truncate(TINT_AT);
        let short = Looks(short);
        assert_eq!(short.temperament(), t);
        assert_eq!(short.tint(), Tint::default());
        // A writer that set a part's byte past this build's options, and one that left it unset.
        for b in [7, 9, 200, UNSET] {
            let mut bytes = vec![UNSET; TINT_AT + 2];
            bytes[TEMPERAMENT_AT + 1] = b;
            bytes[TINT_AT] = b;
            bytes[TINT_AT + 1] = b;
            let looks = Looks(bytes);
            assert_eq!(looks.temperament(), Temperament::default(), "{b}");
            assert_eq!(looks.tint(), Tint::default(), "{b}");
        }
        // A byte only the parts that have that many options know.
        let mut bytes = vec![UNSET; TINT_AT + 2];
        bytes[TINT_AT + 1] = 6;
        assert_eq!(Looks(bytes).tint().color, TintColor::Rainbow);
    }

    fn an_alien() -> Look {
        let mut b = Look::from_old(crate::avatar::Avatar::default()).bytes();
        b[0] = 9; // the eighth new head
        b[7] = 3; // a hat 0.4.0 lacks
        b[11] = 13 * 8 + 5; // a mixed skin
        b[12] = 194; // a grey backdrop
        Look::strict(&b).unwrap()
    }

    #[test]
    fn the_alien_fills_its_place_and_nothing_else() {
        let (t, tint) = some();
        let plain = Looks::new(t, tint);
        let worn = plain.clone().with_alien(&an_alien());
        let (bytes, before) = (worn.as_bytes(), plain.as_bytes());
        assert_eq!(bytes.len(), before.len());
        assert_eq!(&bytes[ALIEN_AT..ALIEN_AT + LOOK_BYTES], &an_alien().bytes());
        assert_eq!(&bytes[..ALIEN_AT], &before[..ALIEN_AT]);
        assert_eq!(
            &bytes[ALIEN_AT + LOOK_BYTES..],
            &before[ALIEN_AT + LOOK_BYTES..]
        );
        assert_eq!((worn.temperament(), worn.tint()), (t, tint));
        // Looks too short to hold it grow to hold it.
        let short = Looks::default().with_alien(&an_alien());
        assert_eq!(short.as_bytes().len(), ALIEN_AT + LOOK_BYTES);
        assert!(short.as_bytes()[..ALIEN_AT].iter().all(|&b| b == UNSET));
    }

    #[test]
    fn the_alien_reads_back_over_the_avatar() {
        let base = Look::from_old(crate::avatar::Avatar::default());
        let worn = Looks::new(Temperament::default(), Tint::default()).with_alien(&an_alien());
        assert_eq!(worn.alien(base), an_alien());
        // No alien, as from `mosh` or a build before looks, is the avatar's.
        assert_eq!(
            Looks::new(Temperament::default(), Tint::default()).alien(base),
            base
        );
        assert_eq!(Looks::default().alien(base), base);
        // A writer that stops inside the alien: the parts it sent, then the avatar's.
        let mut cut = worn.as_bytes().to_vec();
        cut.truncate(ALIEN_AT + 8);
        let read = Looks(cut).alien(base).bytes();
        assert_eq!(&read[..8], &an_alien().bytes()[..8]);
        assert_eq!(&read[8..], &base.bytes()[8..]);
        // A byte past a slot's options, as a newer build's new option, keeps that part's base.
        let mut odd = worn.as_bytes().to_vec();
        odd[ALIEN_AT] = 200;
        odd[ALIEN_AT + 11] = 250;
        let read = Looks(odd).alien(base).bytes();
        assert_eq!((read[0], read[11]), (base.bytes()[0], base.bytes()[11]));
        assert_eq!(&read[1..11], &an_alien().bytes()[1..11]);
    }

    #[test]
    fn unset_names_no_option_of_any_alien_part() {
        assert!(crate::look::SLOTS.iter().all(|s| !s.names(UNSET)));
    }

    #[test]
    fn looks_bytes_are_limited() {
        assert!(Looks::from_bytes(vec![0; MAX_LOOKS]).is_some());
        assert!(Looks::from_bytes(vec![0; MAX_LOOKS + 1]).is_none());
        assert!(Looks(vec![0; MAX_LOOKS]).within_limit());
        assert!(!Looks(vec![0; MAX_LOOKS + 1]).within_limit());
    }
}

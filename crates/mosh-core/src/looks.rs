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
//! | 6-24 | alien parts |
//! | 25-37 | saucer extras |
//! | 38-42 | temperament: chatty, excitable, easy, party, sass |
//! | 43-44 | bubble tint: finish, color |
//!
//! Byte [`UNSET`] means "no choice" for every part, and a reader takes a missing byte, `UNSET` or
//! a byte past a part's options as that part's default. So an older writer, a newer one and a
//! peer that never sends looks all read the same way. A sender that only sets some parts leaves
//! the others `UNSET`.

use serde::{Deserialize, Serialize};

use crate::avatar::Avatar;
use crate::mark::StageMark;
use crate::saucer::Saucer;
use crate::temper::{Finish, Step, Temperament, Tint, TintColor};

/// The longest looks a peer may send.
pub const MAX_LOOKS: usize = 64;
/// A part with no choice.
pub const UNSET: u8 = 255;
/// Where the stage mark's byte is.
pub const STAGE_MARK_AT: usize = 0;
/// Where the saucer's five bytes start: hull, paint, lights, dome, trim.
pub const SAUCER_AT: usize = 1;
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
    /// The looks this build writes: the stage mark, the saucer, every part this build does not
    /// set `UNSET`, then the temperament and the tint. A `None` saucer leaves its five bytes
    /// `UNSET`, so every screen flies the saucer of the member's alien.
    pub fn new(
        mark: StageMark,
        saucer: Option<Saucer>,
        temperament: Temperament,
        tint: Tint,
    ) -> Looks {
        let mut bytes = vec![UNSET; WRITTEN];
        bytes[STAGE_MARK_AT] = mark.to_byte();
        if let Some(saucer) = saucer {
            bytes[SAUCER_AT..SAUCER_AT + Saucer::BYTES].copy_from_slice(&saucer.to_bytes());
        }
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

    /// The mark the alien wears on stage: the ring when its byte is missing, `UNSET` or past the
    /// last mark, so a member on an older build, or one who never picked, shows the ring.
    pub fn stage_mark(&self) -> StageMark {
        StageMark::from_byte(self.byte(STAGE_MARK_AT))
    }

    /// The saucer this member flies: each part its byte names, and the part `avatar`'s
    /// [`Saucer::from_alien`] gives when its byte is missing, `UNSET` or past the part's options.
    /// So a member on an older build, one who never picked and one who picked some parts all get
    /// a whole saucer, the same on every screen.
    pub fn saucer(&self, avatar: &Avatar) -> Saucer {
        let mut bytes = [UNSET; Saucer::BYTES];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = self.byte(SAUCER_AT + i);
        }
        Saucer::from_bytes_or(bytes, Saucer::from_alien(avatar))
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
    use crate::avatar::{Backdrop, Head};
    use crate::saucer::{Dome, Hull, Lights, Paint, Trim};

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
        let looks = Looks::new(StageMark::PartyHat, None, t, tint);
        let bytes = looks.as_bytes();
        assert_eq!(bytes.len(), 45);
        assert_eq!(bytes[STAGE_MARK_AT], 11);
        assert!(bytes[1..TEMPERAMENT_AT].iter().all(|&b| b == UNSET));
        assert_eq!(SAUCER_AT, 1);
        assert_eq!(&bytes[TEMPERAMENT_AT..], &[4, 0, 3, 1, 4, 3, 3]);
        assert_eq!(STAGE_MARK_AT, 0);
        assert_eq!(TEMPERAMENT_AT, 38);
        assert_eq!(TINT_AT, 43);
        assert_eq!(UNSET, 255);
        assert_eq!(MAX_LOOKS, 64);
    }

    #[test]
    fn looks_read_back_what_was_written() {
        let (t, tint) = some();
        for mark in StageMark::ALL {
            let looks = Looks::new(mark, None, t, tint);
            assert_eq!(
                (looks.stage_mark(), looks.temperament(), looks.tint()),
                (mark, t, tint)
            );
        }
        let plain = Looks::new(
            StageMark::default(),
            None,
            Temperament::default(),
            Tint::default(),
        );
        assert_eq!(plain.stage_mark(), StageMark::Ring);
        assert_eq!(plain.temperament(), Temperament::default());
        assert_eq!(plain.tint(), Tint::default());
    }

    #[test]
    fn a_missing_unset_or_unknown_byte_is_the_default() {
        let none = Looks::default();
        assert_eq!(none.stage_mark(), StageMark::Ring);
        assert_eq!(none.temperament(), Temperament::default());
        assert_eq!(none.tint(), Tint::default());
        // A writer from before the tint: only the temperament is there.
        let (t, _) = some();
        let mut short = Looks::new(StageMark::Moon, None, t, Tint::default()).0;
        short.truncate(TINT_AT);
        let short = Looks(short);
        assert_eq!(short.stage_mark(), StageMark::Moon);
        assert_eq!(short.temperament(), t);
        assert_eq!(short.tint(), Tint::default());
        // A writer that set a part's byte past this build's options, and one that left it unset.
        for b in [7, 9, 200, UNSET] {
            let mut bytes = vec![UNSET; TINT_AT + 2];
            bytes[TEMPERAMENT_AT + 1] = b;
            bytes[TINT_AT] = b;
            bytes[TINT_AT + 1] = b;
            let looks = Looks(bytes);
            assert_eq!(looks.stage_mark(), StageMark::Ring, "{b}");
            assert_eq!(looks.temperament(), Temperament::default(), "{b}");
            assert_eq!(looks.tint(), Tint::default(), "{b}");
        }
        // A mark byte past the 15, and a looks that is only a mark: the ring, and a mark this
        // build knows.
        for b in [15, 16, 99, UNSET] {
            assert_eq!(Looks(vec![b]).stage_mark(), StageMark::Ring, "{b}");
        }
        assert_eq!(Looks(vec![14]).stage_mark(), StageMark::Stache);
        // A byte only the parts that have that many options know.
        let mut bytes = vec![UNSET; TINT_AT + 2];
        bytes[TINT_AT + 1] = 6;
        assert_eq!(Looks(bytes).tint().color, TintColor::Rainbow);
    }

    fn flown() -> Saucer {
        Saucer {
            hull: Hull::Ringed,
            paint: Paint::Gold,
            lights: Lights::Rainbow,
            dome: Dome::Open,
            trim: Trim::Stars,
        }
    }

    #[test]
    fn a_saucer_takes_bytes_1_to_5_and_nothing_else() {
        let (t, tint) = some();
        let with = Looks::new(StageMark::Moon, Some(flown()), t, tint);
        let without = Looks::new(StageMark::Moon, None, t, tint);
        assert_eq!(&with.as_bytes()[1..6], &[2, 7, 5, 5, 4]);
        assert_eq!(&without.as_bytes()[1..6], &[UNSET; 5]);
        assert_eq!(with.as_bytes().len(), without.as_bytes().len());
        assert_eq!(with.as_bytes()[..1], without.as_bytes()[..1]);
        assert_eq!(with.as_bytes()[6..], without.as_bytes()[6..]);
        assert_eq!(
            (with.stage_mark(), with.temperament(), with.tint()),
            (StageMark::Moon, t, tint)
        );
        assert_eq!(with.saucer(&Avatar::default()), flown());
    }

    #[test]
    fn a_saucer_that_was_not_sent_is_the_aliens() {
        let alien = Avatar {
            head: Head::Bulb,
            backdrop: Backdrop::Plum,
            ..Avatar::default()
        };
        let from_alien = Saucer::from_alien(&alien);
        let unset = Looks::new(
            StageMark::Ring,
            None,
            Temperament::default(),
            Tint::default(),
        );
        assert_eq!(unset.saucer(&alien), from_alien);
        assert_eq!(Looks::default().saucer(&alien), from_alien);
        assert_eq!(
            Looks::from_bytes(vec![3]).unwrap().saucer(&alien),
            from_alien
        );
        // The alien decides, so two aliens fly two saucers.
        assert_ne!(
            Looks::default().saucer(&alien),
            Looks::default().saucer(&Avatar::default())
        );
    }

    /// A saucer comes whole, a part at a time: a part whose byte is missing, `UNSET` or past its
    /// options is the alien's, and the others are the member's.
    #[test]
    fn a_saucer_falls_back_part_by_part() {
        let alien = Avatar::default();
        let fallback = Saucer::from_alien(&alien).to_bytes();
        let sent = flown().to_bytes();
        for part in 0..5 {
            for bad in [UNSET, 6, 10, 200] {
                let mut bytes = vec![UNSET; TINT_AT + 2];
                bytes[SAUCER_AT..SAUCER_AT + 5].copy_from_slice(&sent);
                bytes[SAUCER_AT + part] = bad;
                let got = Looks::from_bytes(bytes).unwrap().saucer(&alien).to_bytes();
                // Past its options for this part: Dome and Lights have six, the rest fewer.
                let options = [4, 10, 6, 6, 5][part];
                let mut want = sent;
                if usize::from(bad) >= options {
                    want[part] = fallback[part];
                } else {
                    want[part] = bad;
                }
                assert_eq!(got, want, "part {part} byte {bad}");
            }
            // Looks that end inside the saucer.
            let mut short = sent.to_vec();
            short.insert(0, 0);
            short.truncate(1 + part);
            let got = Looks::from_bytes(short).unwrap().saucer(&alien).to_bytes();
            let mut want = fallback;
            want[..part].copy_from_slice(&sent[..part]);
            assert_eq!(got, want, "ends after {part} parts");
        }
    }

    #[test]
    fn looks_bytes_are_limited() {
        assert!(Looks::from_bytes(vec![0; MAX_LOOKS]).is_some());
        assert!(Looks::from_bytes(vec![0; MAX_LOOKS + 1]).is_none());
        assert!(Looks(vec![0; MAX_LOOKS]).within_limit());
        assert!(!Looks(vec![0; MAX_LOOKS + 1]).within_limit());
    }
}

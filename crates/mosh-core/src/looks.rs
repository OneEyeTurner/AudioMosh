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
//! | 25-37 | saucer look: a [`SaucerLook`] |
//! | 38-42 | temperament: chatty, excitable, easy, party, sass |
//! | 43-44 | bubble tint: finish, color |
//! | 45-46 | laser: type, impact |
//!
//! Byte [`UNSET`] means "no choice" for every part, and a reader takes a missing byte, `UNSET` or
//! a byte past a part's options as that part's default. So an older writer, a newer one and a
//! peer that never sends looks all read the same way. A sender that only sets some parts leaves
//! the others `UNSET`.

use serde::{Deserialize, Serialize};

use crate::avatar::Avatar;
use crate::look::{LOOK_BYTES, Look};
use crate::mark::StageMark;
use crate::saucer::{SAUCER_LOOK_BYTES, Saucer, SaucerLook};
use crate::temper::{Finish, Step, Temperament, Tint, TintColor};

/// The longest looks a peer may send.
pub const MAX_LOOKS: usize = 64;
/// A part with no choice.
pub const UNSET: u8 = 255;
/// Where the stage mark's byte is.
pub const STAGE_MARK_AT: usize = 0;
/// Where the saucer's five bytes start: hull, paint, lights, dome, trim.
pub const SAUCER_AT: usize = 1;
/// Where the alien's [`LOOK_BYTES`] start.
pub const ALIEN_AT: usize = 6;
/// Where the saucer look's [`SAUCER_LOOK_BYTES`] start.
pub const SAUCER_LOOK_AT: usize = ALIEN_AT + LOOK_BYTES;
/// Where the temperament's five bytes start.
pub const TEMPERAMENT_AT: usize = 38;
/// Where the bubble tint's two bytes start.
pub const TINT_AT: usize = 43;
/// Where the laser's two bytes start.
pub const LASER_AT: usize = 45;
/// How long the looks this build writes are.
const WRITTEN: usize = LASER_AT + 2;

/// How a member's laser looks: the byte of its type and of the mark its impact leaves. Each
/// member's app names the options and draws a byte past its own as the first, so a newer build's
/// laser shows as the default and never fails. See ARCHITECTURE.md, Action lasers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Laser {
    pub kind: u8,
    pub impact: u8,
}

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
    /// set `UNSET`, then the temperament, the tint and the laser. A `None` saucer leaves its five
    /// bytes `UNSET`, so every screen flies the saucer of the member's alien.
    pub fn new(
        mark: StageMark,
        saucer: Option<Saucer>,
        temperament: Temperament,
        tint: Tint,
        laser: Laser,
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
        bytes[LASER_AT] = laser.kind;
        bytes[LASER_AT + 1] = laser.impact;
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

    /// These looks flying `look`: its bytes in the saucer look's place, which [`Looks::new`]
    /// leaves `UNSET`.
    pub fn with_saucer_look(mut self, look: &SaucerLook) -> Looks {
        let end = SAUCER_LOOK_AT + SAUCER_LOOK_BYTES;
        if self.0.len() < end {
            self.0.resize(end, UNSET);
        }
        self.0[SAUCER_LOOK_AT..end].copy_from_slice(&look.bytes());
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

    /// The saucer this member flies, with every part: the bytes of the saucer look over
    /// [`SaucerLook::from_old`] of [`Looks::saucer`], so a part whose byte is missing, `UNSET` or
    /// unknown is the #153 saucer's. A member on an older build, or one that sends no saucer look,
    /// flies its #153 saucer.
    pub fn saucer_look(&self, avatar: &Avatar) -> SaucerLook {
        let base = SaucerLook::from_old(self.saucer(avatar));
        let end = self.0.len().min(SAUCER_LOOK_AT + SAUCER_LOOK_BYTES);
        let bytes = self.0.get(SAUCER_LOOK_AT..end).unwrap_or_default();
        SaucerLook::parse(bytes, base).unwrap_or(base)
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

    /// The laser, each part 0 when its byte is missing or `UNSET`. A byte past this build's
    /// options stays as it is: the app that draws it knows the options.
    pub fn laser(&self) -> Laser {
        let part = |at| match self.byte(at) {
            UNSET => 0,
            b => b,
        };
        Laser {
            kind: part(LASER_AT),
            impact: part(LASER_AT + 1),
        }
    }
}

/// The alien a member wears: the one its looks carry, read over its avatar as
/// [`Look::from_old`] reads it, so each part whose byte is missing, `UNSET` or unknown is the
/// avatar's. A member that sends no looks wears its avatar.
pub fn alien(looks: Option<&Looks>, avatar: Avatar) -> Look {
    let base = Look::from_old(avatar);
    let Some(Looks(bytes)) = looks else {
        return base;
    };
    let end = bytes.len().min(ALIEN_AT + LOOK_BYTES);
    Look::parse(bytes.get(ALIEN_AT..end).unwrap_or_default(), base).unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::{Backdrop, Head};
    use crate::saucer::{Dome, Hull, Lights, Paint, Trim};

    const LASER: Laser = Laser { kind: 4, impact: 3 };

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
        let looks = Looks::new(StageMark::PartyHat, None, t, tint, LASER);
        let bytes = looks.as_bytes();
        assert_eq!(bytes.len(), 47);
        assert_eq!(bytes[STAGE_MARK_AT], 11);
        assert!(bytes[1..TEMPERAMENT_AT].iter().all(|&b| b == UNSET));
        assert_eq!(SAUCER_AT, 1);
        assert_eq!(&bytes[TEMPERAMENT_AT..], &[4, 0, 3, 1, 4, 3, 3, 4, 3]);
        assert_eq!(STAGE_MARK_AT, 0);
        assert_eq!(ALIEN_AT, 6);
        assert_eq!(ALIEN_AT + LOOK_BYTES, 25);
        assert_eq!(TEMPERAMENT_AT, 38);
        assert_eq!(TINT_AT, 43);
        assert_eq!(LASER_AT, 45);
        assert_eq!(UNSET, 255);
        assert_eq!(MAX_LOOKS, 64);
    }

    #[test]
    fn looks_read_back_what_was_written() {
        let (t, tint) = some();
        for mark in StageMark::ALL {
            let looks = Looks::new(mark, None, t, tint, LASER);
            assert_eq!(
                (
                    looks.stage_mark(),
                    looks.temperament(),
                    looks.tint(),
                    looks.laser()
                ),
                (mark, t, tint, LASER)
            );
        }
        let plain = Looks::new(
            StageMark::default(),
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        assert_eq!(plain.stage_mark(), StageMark::Ring);
        assert_eq!(plain.temperament(), Temperament::default());
        assert_eq!(plain.tint(), Tint::default());
        assert_eq!(plain.laser(), Laser::default());
    }

    #[test]
    fn a_missing_unset_or_unknown_byte_is_the_default() {
        let none = Looks::default();
        assert_eq!(none.stage_mark(), StageMark::Ring);
        assert_eq!(none.temperament(), Temperament::default());
        assert_eq!(none.tint(), Tint::default());
        assert_eq!(none.laser(), Laser::default());
        // A writer from before the tint: only the temperament is there.
        let (t, _) = some();
        let mut short = Looks::new(StageMark::Moon, None, t, Tint::default(), LASER).0;
        short.truncate(TINT_AT);
        let short = Looks(short);
        assert_eq!(short.stage_mark(), StageMark::Moon);
        assert_eq!(short.temperament(), t);
        assert_eq!(short.tint(), Tint::default());
        assert_eq!(short.laser(), Laser::default());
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
        // A laser from a newer build keeps its bytes, for the app to draw as its default; one
        // left unset is the first.
        let mut bytes = vec![UNSET; LASER_AT + 2];
        bytes[LASER_AT] = 200;
        let looks = Looks(bytes);
        assert_eq!(
            looks.laser(),
            Laser {
                kind: 200,
                impact: 0
            }
        );
    }

    fn an_alien() -> Look {
        let mut b = Look::from_old(Avatar::default()).bytes();
        b[0] = 9;
        b[7] = 3;
        b[11] = 13 * 8 + 5;
        b[12] = 194;
        Look::strict(&b).unwrap()
    }

    #[test]
    fn the_alien_fills_its_place_and_nothing_else() {
        let (t, tint) = some();
        let plain = Looks::new(StageMark::Star, None, t, tint, LASER);
        let worn = plain.clone().with_alien(&an_alien());
        let (bytes, before) = (worn.as_bytes(), plain.as_bytes());
        assert_eq!(bytes.len(), before.len());
        assert_eq!(&bytes[ALIEN_AT..ALIEN_AT + LOOK_BYTES], &an_alien().bytes());
        assert_eq!(&bytes[..ALIEN_AT], &before[..ALIEN_AT]);
        assert_eq!(
            &bytes[ALIEN_AT + LOOK_BYTES..],
            &before[ALIEN_AT + LOOK_BYTES..]
        );
        assert_eq!(
            (
                worn.stage_mark(),
                worn.temperament(),
                worn.tint(),
                worn.laser()
            ),
            (StageMark::Star, t, tint, LASER)
        );
        let short = Looks::default().with_alien(&an_alien());
        assert_eq!(short.as_bytes().len(), ALIEN_AT + LOOK_BYTES);
        assert!(short.as_bytes()[..ALIEN_AT].iter().all(|&b| b == UNSET));
    }

    #[test]
    fn the_alien_reads_back_over_the_avatar() {
        let avatar = Avatar::default();
        let base = Look::from_old(avatar);
        let plain = Looks::new(
            StageMark::default(),
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        let worn = plain.clone().with_alien(&an_alien());
        assert_eq!(alien(Some(&worn), avatar), an_alien());
        assert_eq!(alien(Some(&plain), avatar), base);
        assert_eq!(alien(Some(&Looks::default()), avatar), base);
        assert_eq!(alien(None, avatar), base);
        let mut cut = worn.as_bytes().to_vec();
        cut.truncate(ALIEN_AT + 8);
        let read = alien(Some(&Looks(cut)), avatar).bytes();
        assert_eq!(&read[..8], &an_alien().bytes()[..8]);
        assert_eq!(&read[8..], &base.bytes()[8..]);
        let mut odd = worn.as_bytes().to_vec();
        odd[ALIEN_AT] = 200;
        odd[ALIEN_AT + 11] = 250;
        let read = alien(Some(&Looks(odd)), avatar).bytes();
        assert_eq!((read[0], read[11]), (base.bytes()[0], base.bytes()[11]));
        assert_eq!(&read[1..11], &an_alien().bytes()[1..11]);
    }

    #[test]
    fn unset_names_no_option_of_any_alien_part() {
        assert!(crate::look::SLOTS.iter().all(|s| !s.names(UNSET)));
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
        let with = Looks::new(StageMark::Moon, Some(flown()), t, tint, LASER);
        let without = Looks::new(StageMark::Moon, None, t, tint, LASER);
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
            LASER,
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
    fn a_saucer_look_takes_bytes_25_to_37_and_nothing_else() {
        let (t, tint) = some();
        let plain = Looks::new(StageMark::Moon, Some(flown()), t, tint, LASER);
        let look = SaucerLook::from_old(Saucer::from_alien(&Avatar::random([9; 8])));
        let worn = plain.clone().with_saucer_look(&look);
        let (bytes, before) = (worn.as_bytes(), plain.as_bytes());
        assert_eq!(SAUCER_LOOK_AT, 25);
        assert_eq!(bytes.len(), before.len());
        assert_eq!(
            &bytes[SAUCER_LOOK_AT..SAUCER_LOOK_AT + SAUCER_LOOK_BYTES],
            &look.bytes()
        );
        assert_eq!(&bytes[..SAUCER_LOOK_AT], &before[..SAUCER_LOOK_AT]);
        assert_eq!(&bytes[TEMPERAMENT_AT..], &before[TEMPERAMENT_AT..]);
        assert_eq!(worn.saucer_look(&Avatar::default()), look);
        let short = Looks::default().with_saucer_look(&look);
        assert_eq!(short.as_bytes().len(), SAUCER_LOOK_AT + SAUCER_LOOK_BYTES);
        assert!(
            short.as_bytes()[..SAUCER_LOOK_AT]
                .iter()
                .all(|&b| b == UNSET)
        );
    }

    /// An older build's looks hold no saucer look, `UNSET` or nothing at all, and fly the #153
    /// saucer they carry, or the alien's.
    #[test]
    fn looks_with_no_saucer_look_fly_the_old_saucer() {
        let alien = Avatar::default();
        let (t, tint) = some();
        let mut cases = vec![
            Looks::new(StageMark::Moon, Some(flown()), t, tint, LASER),
            Looks::new(StageMark::Moon, None, t, tint, LASER),
            Looks::default(),
        ];
        let mut cut = Looks::new(StageMark::Moon, Some(flown()), t, tint, LASER).0;
        cut.truncate(SAUCER_LOOK_AT);
        cases.push(Looks(cut.clone()));
        cut.truncate(SAUCER_LOOK_AT - 10);
        cases.push(Looks(cut));
        for looks in cases {
            assert_eq!(
                looks.saucer_look(&alien),
                SaucerLook::from_old(looks.saucer(&alien)),
                "{looks:?}"
            );
        }
        let with = Looks::new(StageMark::Moon, Some(flown()), t, tint, LASER);
        assert_eq!(
            with.saucer_look(&alien),
            SaucerLook::from_old(flown()),
            "the saucer from bytes 1 to 5"
        );
    }

    /// A saucer look is read over the #153 saucer, a part at a time.
    #[test]
    fn a_saucer_look_falls_back_part_by_part() {
        let alien = Avatar::default();
        let base = SaucerLook::from_old(flown()).bytes();
        let sent = SaucerLook::from_old(Saucer::from_alien(&Avatar::random([9; 8]))).bytes();
        let all = || {
            let mut bytes = vec![UNSET; SAUCER_LOOK_AT];
            bytes[SAUCER_AT..SAUCER_AT + Saucer::BYTES].copy_from_slice(&flown().to_bytes());
            bytes.extend_from_slice(&sent);
            bytes
        };
        assert_eq!(Looks(all()).saucer_look(&alien).bytes(), sent);
        for part in 0..SAUCER_LOOK_BYTES {
            for bad in [UNSET, 240] {
                let mut bytes = all();
                bytes[SAUCER_LOOK_AT + part] = bad;
                let mut want = sent;
                want[part] = base[part];
                let got = Looks(bytes).saucer_look(&alien).bytes();
                assert_eq!(got, want, "part {part} byte {bad}");
            }
            // Looks that end inside the saucer look.
            let mut bytes = all();
            bytes.truncate(SAUCER_LOOK_AT + part);
            let mut want = base;
            want[..part].copy_from_slice(&sent[..part]);
            assert_eq!(
                Looks(bytes).saucer_look(&alien).bytes(),
                want,
                "ends at {part}"
            );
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

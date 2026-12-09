//! A member's look: the alien's choices as 19 bytes, one per slot.
//!
//! Eleven slots are shapes (head, eyes, eye style, mouth, top, face mark, pattern, hat, glasses,
//! neck, sky) and eight are colors (skin, backdrop, and one for each part that takes a color). A
//! shape byte is the option's index. A color byte is `hue * 8 + tone` (0 to 191), one of 8 greys
//! (192 to 199), or [`CLASSIC`] plus the part's classic index. [`SLOTS`] says how many options
//! each slot has; every rule here reads that one table.
//!
//! A look that arrives from outside is parsed over a base, the member's own [`Avatar`] as
//! [`Look::from_old`] reads it: a byte that names no option keeps the base's, so a look from a
//! newer build degrades instead of failing. `app/src/lib/look.cases.json` holds the cases that
//! the app's `look.ts` passes too.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::avatar::{AVATAR_BYTES, Avatar};

/// The bytes of a look: one per slot.
pub const LOOK_BYTES: usize = 19;
/// The most bytes [`Look::parse`] reads. A longer look is refused.
pub const MAX_LOOK_BYTES: usize = 64;
/// A color byte of this value or more is the part's classic color number `byte - CLASSIC`.
pub const CLASSIC: u8 = 200;
/// Color bytes below this are `hue * 8 + tone`; up to [`CLASSIC`] they are greys.
const HUES: u8 = 24;
const TONES: u8 = 8;
pub(crate) const GREYS: u8 = 8;
pub(crate) const MIXED: u8 = HUES * TONES;

/// What a slot's byte can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// One of this many options, by index.
    Shape(u8),
    /// A mixed color, a grey, or one of this many classics.
    Color(u8),
}

impl Slot {
    /// Whether `byte` names an option of this slot.
    pub const fn names(self, byte: u8) -> bool {
        match self {
            Slot::Shape(n) => byte < n,
            Slot::Color(classics) => {
                byte < MIXED + GREYS || (byte >= CLASSIC && byte - CLASSIC < classics)
            }
        }
    }
}

/// The slots in byte order: head, eyes, look, mouth, top, extra, pattern, hat, glasses, neck, sky,
/// then skin, backdrop, eyeColor, topColor, patternColor, hatColor, glassesColor, neckColor.
pub const SLOTS: [Slot; LOOK_BYTES] = [
    Slot::Shape(14),
    Slot::Shape(6),
    Slot::Shape(12),
    Slot::Shape(14),
    Slot::Shape(14),
    Slot::Shape(10),
    Slot::Shape(8),
    Slot::Shape(12),
    Slot::Shape(9),
    Slot::Shape(6),
    Slot::Shape(5),
    Slot::Color(12),
    Slot::Color(10),
    Slot::Color(1),
    Slot::Color(1),
    Slot::Color(1),
    Slot::Color(1),
    Slot::Color(1),
    Slot::Color(1),
];

/// The slots the 0.4.0 avatar has, in its byte order, and where each lands in a look. Its six
/// shapes keep their slot; its skin and backdrop are the look's classics.
const OLD_SLOTS: [usize; AVATAR_BYTES] = [0, 1, 2, 3, 4, 5, 11, 12];

/// Reads `bytes` over `base`, one byte per slot: a byte that names an option of its slot replaces
/// the base's, a missing or invalid byte keeps it, and bytes past the last slot are ignored. None
/// for more than [`MAX_LOOK_BYTES`] bytes. [`Look::parse`] and `SaucerLook::parse` read this way.
pub(crate) fn parse_over<const N: usize>(
    bytes: &[u8],
    base: [u8; N],
    slots: [Slot; N],
) -> Option<[u8; N]> {
    if bytes.len() > MAX_LOOK_BYTES {
        return None;
    }
    let mut b = base;
    for ((out, slot), &byte) in b.iter_mut().zip(slots).zip(bytes) {
        if slot.names(byte) {
            *out = byte;
        }
    }
    Some(b)
}

/// Whether every byte names an option of its slot.
pub(crate) fn all_name<const N: usize>(bytes: &[u8; N], slots: [Slot; N]) -> bool {
    bytes.iter().zip(slots).all(|(&b, s)| s.names(b))
}

/// A look: one byte per slot. Not every value of the type names options: [`Look::is_valid`] says,
/// and the constructors and serde only make valid ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look([u8; LOOK_BYTES]);

impl Look {
    /// The nearest look of an old avatar: its shapes where they were, the new shapes plain, its
    /// skin and backdrop as classics, and every other color the part's own.
    pub fn from_old(avatar: Avatar) -> Look {
        let mut b = [0; LOOK_BYTES];
        for (i, slot) in SLOTS.iter().enumerate() {
            if matches!(slot, Slot::Color(_)) {
                b[i] = CLASSIC;
            }
        }
        for (old, slot) in avatar.to_bytes().into_iter().zip(OLD_SLOTS) {
            b[slot] = match SLOTS[slot] {
                Slot::Shape(_) => old,
                Slot::Color(_) => CLASSIC + old,
            };
        }
        Look(b)
    }

    /// Reads a look from bytes over `base`. A byte that names an option of its slot replaces the
    /// base's; a missing byte, or one that names nothing, keeps it; bytes past the last slot are
    /// ignored. None only for more than [`MAX_LOOK_BYTES`] bytes.
    pub fn parse(bytes: &[u8], base: Look) -> Option<Look> {
        parse_over(bytes, base.0, SLOTS).map(Look)
    }

    /// The look from exactly [`LOOK_BYTES`] bytes, each naming an option of its slot.
    pub fn strict(bytes: &[u8]) -> Option<Look> {
        let b: [u8; LOOK_BYTES] = bytes.try_into().ok()?;
        Look(b).is_valid().then_some(Look(b))
    }

    /// Whether every byte names an option of its slot.
    pub fn is_valid(&self) -> bool {
        all_name(&self.0, SLOTS)
    }

    pub fn bytes(&self) -> [u8; LOOK_BYTES] {
        self.0
    }
}

impl Serialize for Look {
    /// A JSON array of the 19 numbers.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Look {
    /// Strict: exactly 19 bytes that all name options.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Look, D::Error> {
        let bytes = Vec::<u8>::deserialize(d)?;
        Look::strict(&bytes)
            .ok_or_else(|| D::Error::custom("a look is 19 bytes that each name an option"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::{Backdrop, Extra, Eyes, Head, Look as OldLook, Mouth, Skin, Top};
    use serde_json::Value;

    fn cases() -> Value {
        serde_json::from_str(include_str!("../../../app/src/lib/look.cases.json")).unwrap()
    }

    fn avatar(v: &Value) -> Avatar {
        serde_json::from_value(v.clone()).unwrap()
    }

    fn bytes(v: &Value) -> Vec<u8> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap() as u8)
            .collect()
    }

    #[test]
    fn the_table_matches_the_shared_cases() {
        let c = cases();
        assert_eq!(c["maxBytes"], MAX_LOOK_BYTES);
        let slots = c["slots"].as_array().unwrap();
        assert_eq!(slots.len(), LOOK_BYTES);
        for (s, want) in SLOTS.iter().zip(slots) {
            let n = want["count"]
                .as_u64()
                .or(want["classics"].as_u64())
                .unwrap() as u8;
            let kind = match s {
                Slot::Shape(n) => ("shape", *n),
                Slot::Color(n) => ("color", *n),
            };
            assert_eq!(kind, (want["kind"].as_str().unwrap(), n), "{want}");
        }
    }

    #[test]
    fn every_slot_accepts_exactly_its_options() {
        for (i, slot) in SLOTS.iter().enumerate() {
            let want: Vec<u8> = match slot {
                Slot::Shape(n) => (0..*n).collect(),
                Slot::Color(n) => (0..MIXED + GREYS).chain(CLASSIC..CLASSIC + n).collect(),
            };
            let got: Vec<u8> = (0..=255).filter(|&b| slot.names(b)).collect();
            assert_eq!(got, want, "slot {i}");
        }
    }

    #[test]
    fn strict_and_serde_refuse_what_names_no_option() {
        let ok = Look::from_old(Avatar::default());
        assert!(ok.is_valid());
        assert_eq!(Look::strict(&ok.bytes()), Some(ok));
        assert_eq!(Look::strict(&ok.bytes()[..18]), None);
        let mut long = ok.bytes().to_vec();
        long.push(0);
        assert_eq!(Look::strict(&long), None);
        for (i, slot) in SLOTS.iter().enumerate() {
            for b in (0..=255).filter(|&b| !slot.names(b)) {
                let mut bad = ok.bytes();
                bad[i] = b;
                assert_eq!(Look::strict(&bad), None, "slot {i} byte {b}");
                assert!(serde_json::from_value::<Look>(bad.to_vec().into()).is_err());
            }
        }
        assert!(serde_json::from_str::<Look>("[256]").is_err());
        assert!(serde_json::from_str::<Look>("{}").is_err());
    }

    #[test]
    fn serde_is_a_json_array_of_numbers() {
        let look = Look::from_old(Avatar::default());
        let text = serde_json::to_string(&look).unwrap();
        assert_eq!(
            text,
            "[0,1,1,0,1,0,0,0,0,0,0,200,200,200,200,200,200,200,200]"
        );
        assert_eq!(serde_json::from_str::<Look>(&text).unwrap(), look);
    }

    #[test]
    fn from_old_maps_every_old_option() {
        for (i, &h) in Head::ALL.iter().enumerate() {
            let b = Look::from_old(Avatar {
                head: h,
                ..Avatar::default()
            })
            .bytes();
            assert_eq!(b[0] as usize, i);
        }
        for (i, &v) in Eyes::ALL.iter().enumerate() {
            assert_eq!(
                Look::from_old(Avatar {
                    eyes: v,
                    ..Avatar::default()
                })
                .bytes()[1] as usize,
                i
            );
        }
        for (i, &v) in OldLook::ALL.iter().enumerate() {
            assert_eq!(
                Look::from_old(Avatar {
                    look: v,
                    ..Avatar::default()
                })
                .bytes()[2] as usize,
                i
            );
        }
        for (i, &v) in Mouth::ALL.iter().enumerate() {
            assert_eq!(
                Look::from_old(Avatar {
                    mouth: v,
                    ..Avatar::default()
                })
                .bytes()[3] as usize,
                i
            );
        }
        for (i, &v) in Top::ALL.iter().enumerate() {
            assert_eq!(
                Look::from_old(Avatar {
                    top: v,
                    ..Avatar::default()
                })
                .bytes()[4] as usize,
                i
            );
        }
        for (i, &v) in Extra::ALL.iter().enumerate() {
            assert_eq!(
                Look::from_old(Avatar {
                    extra: v,
                    ..Avatar::default()
                })
                .bytes()[5] as usize,
                i
            );
        }
        for (i, &v) in Skin::ALL.iter().enumerate() {
            let b = Look::from_old(Avatar {
                skin: v,
                ..Avatar::default()
            })
            .bytes();
            assert_eq!(b[11] as usize, 200 + i);
        }
        for (i, &v) in Backdrop::ALL.iter().enumerate() {
            let b = Look::from_old(Avatar {
                backdrop: v,
                ..Avatar::default()
            })
            .bytes();
            assert_eq!(b[12] as usize, 200 + i);
        }
        // Everything else is a new slot at its plain value, and every result is valid.
        for r in 0..=255u8 {
            let b = Look::from_old(Avatar::random([
                r,
                r / 2,
                r / 3,
                r / 5,
                r / 7,
                r / 11,
                r / 13,
                r / 17,
            ]));
            assert!(b.is_valid());
            assert!(b.bytes()[6..11].iter().all(|&x| x == 0));
            assert!(b.bytes()[13..].iter().all(|&x| x == CLASSIC));
        }
    }

    #[test]
    fn from_old_passes_the_shared_cases() {
        for case in cases()["fromOld"].as_array().unwrap() {
            let got = Look::from_old(avatar(&case["avatar"])).bytes().to_vec();
            assert_eq!(got, bytes(&case["want"]), "{case}");
        }
    }

    #[test]
    fn parse_passes_the_shared_cases() {
        let cases = cases();
        let all = cases["parse"].as_array().unwrap();
        assert!(all.len() >= 7);
        for case in all {
            let got = Look::parse(
                &bytes(&case["bytes"]),
                Look::from_old(avatar(&case["avatar"])),
            );
            let want = (!case["want"].is_null()).then(|| bytes(&case["want"]));
            assert_eq!(got.map(|l| l.bytes().to_vec()), want, "{}", case["why"]);
        }
    }

    #[test]
    fn parse_always_gives_a_valid_look() {
        let base = Look::from_old(Avatar::default());
        for r in 0..=255u8 {
            let noise: Vec<u8> = (0..MAX_LOOK_BYTES as u8)
                .map(|i| r.wrapping_mul(i).wrapping_add(i))
                .collect();
            assert!(Look::parse(&noise, base).unwrap().is_valid());
        }
    }
}

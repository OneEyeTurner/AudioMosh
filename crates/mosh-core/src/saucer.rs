//! The saucer a member's alien flies over the room: five small choices, never an image.
//!
//! A [`Saucer`] is a hull, a paint, the colour of its lights, a dome and a trim. Every part is an
//! enum whose variants name drawings the app holds, so a peer can send nothing but the choice.
//! Each part is one byte, its index, in bytes 1 to 5 of a member's [`crate::looks::Looks`]. A
//! member who never picked flies the saucer [`Saucer::from_alien`] derives from its alien, so
//! every screen draws the same one without a byte on the wire.
//!
//! The lists are fixed once they ship: `settings.json` stores each part by name, and a part
//! added later would be a variant an older build reads there, which the persisted files rule
//! forbids. A later part needs a field of its own.
//!
//! A [`SaucerLook`] is the saucer with every part: 13 bytes, one per slot, in bytes 25 to 37 of a
//! member's looks. It reads like [`crate::look::Look`]: a byte that names no option keeps the
//! base's, which is [`SaucerLook::from_old`] of the member's #153 saucer. `app/src/lib/saucer.cases.json`
//! holds the cases that the app's `saucer.ts` passes too.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::avatar::Avatar;
use crate::look::{CLASSIC, Slot, all_name, parse_over};

macro_rules! part {
    ($(#[$doc:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        #[repr(u8)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Every option, in wire order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The wire byte: the option's index.
            pub fn to_byte(self) -> u8 {
                self as u8
            }

            /// The option a wire byte names, or `None` for a byte past the list or
            /// [`crate::looks::UNSET`].
            pub fn from_byte(b: u8) -> Option<$name> {
                Self::ALL.get(usize::from(b)).copied()
            }

            /// The option a name in the settings file's camelCase spelling names, such as
            /// `"pod"`: what `mosh join --saucer=` takes.
            pub fn from_name(name: &str) -> Option<$name> {
                use serde::de::value::{Error, StrDeserializer};
                $name::deserialize(StrDeserializer::<Error>::new(name)).ok()
            }
        }
    };
}

part! {
    /// The shape of the saucer.
    Hull { Classic, Flat, Ringed, Pod }
}
part! {
    /// The hull's paint, an entry of the app's paint palette.
    Paint { Silver, Steel, Cobalt, Mint, Lilac, Peach, Cherry, Gold, Sea, Snow }
}
part! {
    /// The colour of the lights around the rim.
    Lights { Lemon, Cyan, Pink, Lime, White, Rainbow }
}
part! {
    /// The glass over the alien. `Open` shows the alien with no glass.
    Dome { Clear, Mint, Rose, Amber, Violet, Open }
}
part! {
    /// What is painted on the hull.
    Trim { Plain, Stripe, Checks, Flames, Stars }
}

/// A member's saucer. `Copy`, five bytes on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saucer {
    pub hull: Hull,
    pub paint: Paint,
    pub lights: Lights,
    pub dome: Dome,
    pub trim: Trim,
}

/// The domes a derived saucer picks from: every dome but `Open`.
const CLOSED_DOMES: &[Dome] = Dome::ALL.split_at(5).0;

/// The option `n` picks, wrapping past the last.
fn wrap<T: Copy>(all: &[T], n: usize) -> T {
    all[n % all.len()]
}

impl Saucer {
    /// How many bytes a saucer takes in a member's looks.
    pub const BYTES: usize = 5;

    /// The saucer of a member who never picked one, from its alien: the head picks the hull, the
    /// skin the paint, the backdrop the lights, the eyes the dome and the extra
    /// the trim. A part with fewer or more options than its alien source wraps around, so the
    /// same alien flies the same saucer on every screen.
    pub fn from_alien(avatar: &Avatar) -> Saucer {
        Saucer {
            hull: wrap(Hull::ALL, avatar.head as usize),
            paint: wrap(Paint::ALL, avatar.skin as usize + 3),
            lights: wrap(Lights::ALL, avatar.backdrop as usize),
            dome: wrap(CLOSED_DOMES, avatar.eyes as usize),
            trim: wrap(Trim::ALL, avatar.extra as usize),
        }
    }

    /// The wire form: each part's index, in declaration order.
    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        [
            self.hull.to_byte(),
            self.paint.to_byte(),
            self.lights.to_byte(),
            self.dome.to_byte(),
            self.trim.to_byte(),
        ]
    }

    /// The saucer of five wire bytes, each part `fallback`'s when its byte names no option.
    pub fn from_bytes_or(b: [u8; Self::BYTES], fallback: Saucer) -> Saucer {
        Saucer {
            hull: Hull::from_byte(b[0]).unwrap_or(fallback.hull),
            paint: Paint::from_byte(b[1]).unwrap_or(fallback.paint),
            lights: Lights::from_byte(b[2]).unwrap_or(fallback.lights),
            dome: Dome::from_byte(b[3]).unwrap_or(fallback.dome),
            trim: Trim::from_byte(b[4]).unwrap_or(fallback.trim),
        }
    }
}

/// The bytes of a saucer look: one per slot.
pub const SAUCER_LOOK_BYTES: usize = 13;

/// The slots in byte order: hull, dome, rim, lights, trail, pattern, decal, then paint, domeTint,
/// lightColor, trailColor, patternColor, decalColor. Each list of options starts with the #153
/// saucer's, in its order. Every rule here reads this one table.
pub const SLOTS: [Slot; SAUCER_LOOK_BYTES] = [
    Slot::Shape(10),
    Slot::Shape(6),
    Slot::Shape(6),
    Slot::Shape(6),
    Slot::Shape(10),
    Slot::Shape(7),
    Slot::Shape(8),
    Slot::Color(10),
    Slot::Color(5),
    Slot::Color(6),
    Slot::Color(1),
    Slot::Color(1),
    Slot::Color(1),
];

/// The saucer with every part: one byte per slot. Not every value of the type names options:
/// [`SaucerLook::is_valid`] says, and the constructors and serde only make valid ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaucerLook([u8; SAUCER_LOOK_BYTES]);

impl SaucerLook {
    /// The saucer look of a #153 saucer: its hull where it was, the bubble dome in its tint's
    /// classic or the open top, a smooth rim, chasers in the light color's classic, no trail, and
    /// its trim as a pattern (stripe, checks) or a decal (flames, stars) in its classic color.
    pub fn from_old(saucer: Saucer) -> SaucerLook {
        let (dome, tint) = match saucer.dome {
            Dome::Open => (1, CLASSIC),
            d => (0, CLASSIC + d.to_byte()),
        };
        let (pattern, decal) = match saucer.trim {
            Trim::Plain => (0, 0),
            Trim::Stripe => (1, 0),
            Trim::Checks => (2, 0),
            Trim::Flames => (0, 1),
            Trim::Stars => (0, 2),
        };
        SaucerLook([
            saucer.hull.to_byte(),
            dome,
            0,
            0,
            0,
            pattern,
            decal,
            CLASSIC + saucer.paint.to_byte(),
            tint,
            CLASSIC + saucer.lights.to_byte(),
            CLASSIC,
            CLASSIC,
            CLASSIC,
        ])
    }

    /// Reads a saucer look from bytes over `base`. A byte that names an option of its slot
    /// replaces the base's; a missing byte, or one that names nothing, keeps it; bytes past the
    /// last slot are ignored. None only for more than [`crate::look::MAX_LOOK_BYTES`] bytes, the limit of an
    /// alien's look too.
    pub fn parse(bytes: &[u8], base: SaucerLook) -> Option<SaucerLook> {
        parse_over(bytes, base.0, SLOTS).map(SaucerLook)
    }

    /// The saucer look from exactly [`SAUCER_LOOK_BYTES`] bytes, each naming an option of its slot.
    pub fn strict(bytes: &[u8]) -> Option<SaucerLook> {
        let b: [u8; SAUCER_LOOK_BYTES] = bytes.try_into().ok()?;
        SaucerLook(b).is_valid().then_some(SaucerLook(b))
    }

    /// Whether every byte names an option of its slot.
    pub fn is_valid(&self) -> bool {
        all_name(&self.0, SLOTS)
    }

    pub fn bytes(&self) -> [u8; SAUCER_LOOK_BYTES] {
        self.0
    }
}

impl Serialize for SaucerLook {
    /// A JSON array of the 13 numbers.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(s)
    }
}

impl<'de> Deserialize<'de> for SaucerLook {
    /// Strict: exactly 13 bytes that all name options.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<SaucerLook, D::Error> {
        let bytes = Vec::<u8>::deserialize(d)?;
        SaucerLook::strict(&bytes)
            .ok_or_else(|| D::Error::custom("a saucer look is 13 bytes that each name an option"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::{Backdrop, Extra, Eyes, Head, Skin};

    #[test]
    fn the_lists_are_pinned() {
        assert_eq!(
            [
                Hull::ALL.len(),
                Paint::ALL.len(),
                Lights::ALL.len(),
                Dome::ALL.len(),
                Trim::ALL.len()
            ],
            [4, 10, 6, 6, 5]
        );
        assert_eq!(Saucer::BYTES, 5);
    }

    fn every<T: Copy>(all: &'static [T]) -> impl Iterator<Item = (u8, T)> {
        all.iter().copied().enumerate().map(|(i, p)| (i as u8, p))
    }

    #[test]
    fn each_part_is_its_index_and_a_byte_past_the_list_is_none() {
        macro_rules! check {
            ($t:ident) => {
                for (i, p) in every($t::ALL) {
                    assert_eq!(p.to_byte(), i);
                    assert_eq!($t::from_byte(i), Some(p));
                }
                for b in $t::ALL.len() as u8..=u8::MAX {
                    assert_eq!($t::from_byte(b), None, "{} {b}", stringify!($t));
                }
            };
        }
        check!(Hull);
        check!(Paint);
        check!(Lights);
        check!(Dome);
        check!(Trim);
        assert_eq!(Dome::from_byte(crate::looks::UNSET), None);
    }

    #[test]
    fn a_part_is_found_by_its_json_name() {
        assert_eq!(Hull::from_name("pod"), Some(Hull::Pod));
        assert_eq!(Dome::from_name("open"), Some(Dome::Open));
        for name in ["Pod", "", "pod ", "lasers", "\"pod\""] {
            assert_eq!(Hull::from_name(name), None, "{name:?}");
        }
        for &h in Hull::ALL {
            let name = serde_json::to_value(h).unwrap();
            assert_eq!(Hull::from_name(name.as_str().unwrap()), Some(h));
        }
    }

    #[test]
    fn json_is_the_contracts_camel_case() {
        let s = Saucer {
            hull: Hull::Classic,
            paint: Paint::Silver,
            lights: Lights::Lemon,
            dome: Dome::Clear,
            trim: Trim::Plain,
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"hull":"classic","paint":"silver","lights":"lemon","dome":"clear","trim":"plain"}"#
        );
        let back: Saucer = serde_json::from_str(
            r#"{"hull":"ringed","paint":"sea","lights":"rainbow","dome":"open","trim":"stars"}"#,
        )
        .unwrap();
        assert_eq!(back.to_bytes(), [2, 8, 5, 5, 4]);
        assert!(serde_json::from_str::<Saucer>(r#"{"hull":"classic"}"#).is_err());
        assert!(
            serde_json::from_str::<Saucer>(
                r#"{"hull":"Classic","paint":"silver","lights":"lemon","dome":"clear","trim":"plain"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn five_bytes_round_trip_and_a_bad_byte_takes_the_fallback() {
        let fallback = Saucer::from_alien(&Avatar::default());
        for (i, hull) in every(Hull::ALL) {
            for (j, paint) in every(Paint::ALL) {
                let (k, l, m) = (i % 6, j % 6, (i + j) % 5);
                let s = Saucer {
                    hull,
                    paint,
                    lights: Lights::ALL[usize::from(k)],
                    dome: Dome::ALL[usize::from(l)],
                    trim: Trim::ALL[usize::from(m)],
                };
                assert_eq!(s.to_bytes(), [i, j, k, l, m]);
                assert_eq!(Saucer::from_bytes_or(s.to_bytes(), fallback), s);
            }
        }
        let odd = Saucer {
            hull: Hull::Pod,
            paint: Paint::Snow,
            lights: Lights::Rainbow,
            dome: Dome::Open,
            trim: Trim::Stars,
        };
        assert_eq!(odd.to_bytes(), [3, 9, 5, 5, 4]);
        // A byte past its part's options takes the fallback, one part at a time.
        let options = [4, 10, 6, 6, 5];
        for part in 0..5 {
            for bad in [4, 6, 10, 99, crate::looks::UNSET] {
                let mut b = odd.to_bytes();
                b[part] = bad;
                let mut want = b;
                if usize::from(bad) >= options[part] {
                    want[part] = fallback.to_bytes()[part];
                }
                let got = Saucer::from_bytes_or(b, fallback);
                assert_eq!(got.to_bytes(), want, "part {part} byte {bad}");
            }
        }
    }

    /// The contract's rule, written out for each choice of the alien.
    #[test]
    fn from_alien_follows_the_rule_for_every_choice() {
        let base = Avatar::default();
        for (i, head) in every(Head::ALL) {
            let s = Saucer::from_alien(&Avatar { head, ..base });
            assert_eq!(s.hull, Hull::ALL[usize::from(i) % 4], "head {i}");
        }
        for (i, skin) in every(Skin::ALL) {
            let s = Saucer::from_alien(&Avatar { skin, ..base });
            assert_eq!(s.paint, Paint::ALL[(usize::from(i) + 3) % 10], "skin {i}");
        }
        for (i, backdrop) in every(Backdrop::ALL) {
            let s = Saucer::from_alien(&Avatar { backdrop, ..base });
            assert_eq!(s.lights, Lights::ALL[usize::from(i) % 6], "backdrop {i}");
        }
        for (i, eyes) in every(Eyes::ALL) {
            let s = Saucer::from_alien(&Avatar { eyes, ..base });
            assert_eq!(s.dome, Dome::ALL[usize::from(i) % 5], "eyes {i}");
            assert_ne!(s.dome, Dome::Open);
        }
        for (i, extra) in every(Extra::ALL) {
            let s = Saucer::from_alien(&Avatar { extra, ..base });
            assert_eq!(s.trim, Trim::ALL[usize::from(i) % 5], "extra {i}");
        }
        // The default alien: round, two eyes, plain, lime, night.
        assert_eq!(
            Saucer::from_alien(&base).to_bytes(),
            [0, 3, 0, 1, 0],
            "the CLI's alien"
        );
        // A part reads only its own field.
        let a = Saucer::from_alien(&Avatar {
            head: Head::Square,
            skin: Skin::Silver,
            backdrop: Backdrop::Sand,
            eyes: Eyes::Four,
            extra: Extra::Blush,
            ..base
        });
        assert_eq!(a.to_bytes(), [1, 4, 3, 3, 4]);
    }

    #[test]
    fn from_alien_never_opens_the_dome() {
        for a in 0..=u8::MAX {
            let avatar = Avatar::random([a; 8]);
            assert_ne!(Saucer::from_alien(&avatar).dome, Dome::Open);
        }
    }

    fn cases() -> serde_json::Value {
        serde_json::from_str(include_str!("../../../app/src/lib/saucer.cases.json")).unwrap()
    }

    fn saucer(v: &serde_json::Value) -> Saucer {
        serde_json::from_value(v.clone()).unwrap()
    }

    fn bytes(v: &serde_json::Value) -> Vec<u8> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap() as u8)
            .collect()
    }

    #[test]
    fn the_saucer_look_table_matches_the_shared_cases() {
        let c = cases();
        assert_eq!(c["maxBytes"], crate::look::MAX_LOOK_BYTES);
        let slots = c["slots"].as_array().unwrap();
        assert_eq!(slots.len(), SAUCER_LOOK_BYTES);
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
            if let Some(options) = c["options"].get(want["key"].as_str().unwrap()) {
                assert_eq!(options.as_array().unwrap().len(), usize::from(n), "{want}");
            }
        }
        // The colors keep #153's classics, so `from_old` is exact.
        assert_eq!(SLOTS[7], Slot::Color(Paint::ALL.len() as u8));
        assert_eq!(SLOTS[8], Slot::Color(Dome::ALL.len() as u8 - 1));
        assert_eq!(SLOTS[9], Slot::Color(Lights::ALL.len() as u8));
    }

    #[test]
    fn every_saucer_look_slot_accepts_exactly_its_options() {
        for (i, slot) in SLOTS.iter().enumerate() {
            let want: Vec<u8> = match slot {
                Slot::Shape(n) => (0..*n).collect(),
                Slot::Color(n) => (0..crate::look::MIXED + crate::look::GREYS)
                    .chain(CLASSIC..CLASSIC + n)
                    .collect(),
            };
            let got: Vec<u8> = (0..=255).filter(|&b| slot.names(b)).collect();
            assert_eq!(got, want, "slot {i}");
        }
    }

    #[test]
    fn strict_and_serde_refuse_what_names_no_option() {
        let ok = SaucerLook::from_old(Saucer::from_alien(&Avatar::default()));
        assert!(ok.is_valid());
        assert_eq!(SaucerLook::strict(&ok.bytes()), Some(ok));
        assert_eq!(SaucerLook::strict(&ok.bytes()[..12]), None);
        let mut long = ok.bytes().to_vec();
        long.push(0);
        assert_eq!(SaucerLook::strict(&long), None);
        for (i, slot) in SLOTS.iter().enumerate() {
            for b in (0..=255).filter(|&b| !slot.names(b)) {
                let mut bad = ok.bytes();
                bad[i] = b;
                assert_eq!(SaucerLook::strict(&bad), None, "slot {i} byte {b}");
                assert!(serde_json::from_value::<SaucerLook>(bad.to_vec().into()).is_err());
            }
        }
        assert!(serde_json::from_str::<SaucerLook>("[256]").is_err());
        assert!(serde_json::from_str::<SaucerLook>("{}").is_err());
    }

    #[test]
    fn saucer_look_serde_is_a_json_array_of_numbers() {
        let look = SaucerLook::from_old(Saucer::from_alien(&Avatar::default()));
        let text = serde_json::to_string(&look).unwrap();
        assert_eq!(text, "[0,0,0,0,0,0,0,203,201,200,200,200,200]");
        assert_eq!(serde_json::from_str::<SaucerLook>(&text).unwrap(), look);
    }

    #[test]
    fn from_old_passes_the_shared_cases() {
        let all = cases()["fromOld"].as_array().unwrap().clone();
        assert!(all.len() >= 5);
        for case in all {
            let got = SaucerLook::from_old(saucer(&case["saucer"])).bytes();
            assert_eq!(got.to_vec(), bytes(&case["want"]), "{case}");
        }
    }

    #[test]
    fn parse_passes_the_shared_cases() {
        let c = cases();
        let all = c["parse"].as_array().unwrap();
        assert!(all.len() >= 7);
        for case in all {
            let got = SaucerLook::parse(
                &bytes(&case["bytes"]),
                SaucerLook::from_old(saucer(&case["saucer"])),
            );
            let want = (!case["want"].is_null()).then(|| bytes(&case["want"]));
            assert_eq!(got.map(|l| l.bytes().to_vec()), want, "{}", case["why"]);
        }
    }

    #[test]
    fn parse_always_gives_a_valid_saucer_look() {
        let base = SaucerLook::from_old(Saucer::from_alien(&Avatar::default()));
        for r in 0..=255u8 {
            let noise: Vec<u8> = (0..crate::look::MAX_LOOK_BYTES as u8)
                .map(|i| r.wrapping_mul(i).wrapping_add(i))
                .collect();
            assert!(SaucerLook::parse(&noise, base).unwrap().is_valid());
        }
    }

    /// Every #153 saucer flies as itself after a trip over the wire: `from_old`, its bytes, then
    /// `parse` over any other base.
    #[test]
    fn all_7200_old_saucers_survive_the_wire() {
        let other = SaucerLook::from_old(Saucer::from_alien(&Avatar::random([200; 8])));
        let mut n = 0;
        for &hull in Hull::ALL {
            for &paint in Paint::ALL {
                for &lights in Lights::ALL {
                    for &dome in Dome::ALL {
                        for &trim in Trim::ALL {
                            let look = SaucerLook::from_old(Saucer {
                                hull,
                                paint,
                                lights,
                                dome,
                                trim,
                            });
                            assert!(look.is_valid());
                            assert_eq!(SaucerLook::parse(&look.bytes(), other), Some(look));
                            n += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(n, 7200);
    }
}

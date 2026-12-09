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

use serde::{Deserialize, Serialize};

use crate::avatar::Avatar;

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
}

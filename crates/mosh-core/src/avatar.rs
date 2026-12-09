//! A member's alien avatar: eight small choices, never an image.
//!
//! An [`Avatar`] is a head shape, how many eyes and what they look like, a mouth, what grows on
//! top, one extra, a skin colour and a backdrop colour. Every field is an enum with a handful of
//! options, and the colours name entries of a palette the app draws from, so a peer can send
//! nothing but these choices: no image, no URL, no path, no RGB. The app draws the alien as SVG.
//!
//! On the wire an avatar is exactly [`AVATAR_BYTES`] bytes, one per field in declaration order,
//! each the option's index. Decoding refuses any byte past its field's last option, so a bad
//! avatar fails the frame it came in, like any other limit. In JSON (the settings file and the
//! UI) it is an object of camelCase option names.
//!
//! [`Pace`] is how often a member may change its avatar, as the host enforces it.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The size of an avatar on the wire.
pub const AVATAR_BYTES: usize = 8;

macro_rules! feature {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        #[repr(u8)]
        pub enum $name {
            $($(#[$vdoc])* $variant),+
        }

        impl $name {
            /// Every option, in wire order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The option at wire index `i`.
            pub fn from_index(i: u8) -> Option<$name> {
                Self::ALL.get(usize::from(i)).copied()
            }

            /// The option a random byte picks.
            fn pick(r: u8) -> $name {
                Self::ALL[usize::from(r) % Self::ALL.len()]
            }
        }
    };
}

feature! {
    /// The outline of the head.
    Head { Round, Egg, Bean, Bulb, Blob, Square }
}
feature! {
    /// How many eyes.
    Eyes { One, Two, Three, Four }
}
feature! {
    /// What every eye looks like.
    Look { Dot, Googly, Sleepy, Starry, Spiral }
}
feature! {
    /// The mouth.
    Mouth { Smile, Grin, Ooh, Fangs, Tongue, Zigzag }
}
feature! {
    /// What grows on top of the head: antennae, ears, fins or nothing.
    Top { Bare, Antennae, Antenna, PointyEars, RoundEars, Fins }
}
feature! {
    /// One more touch on the face.
    Extra { Plain, Spots, Freckles, Horn, Blush }
}
feature! {
    /// The skin, an entry of the app's skin palette. Every entry is light enough for the dark
    /// features drawn on it.
    Skin {
        Lime, Mint, Aqua, Sky, Periwinkle, Lilac, Orchid, Bubblegum, Coral, Tangerine, Lemon,
        Silver,
    }
}
feature! {
    /// The circle behind the alien, an entry of the app's backdrop palette.
    Backdrop { Night, Nebula, Deep, Forest, Plum, Cream, Dawn, Rose, Ice, Sand }
}

/// A member's alien. `Copy`, eight bytes on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(remote = "Avatar", rename_all = "camelCase", deny_unknown_fields)]
pub struct Avatar {
    pub head: Head,
    pub eyes: Eyes,
    pub look: Look,
    pub mouth: Mouth,
    pub top: Top,
    pub extra: Extra,
    pub skin: Skin,
    pub backdrop: Backdrop,
}

impl Default for Avatar {
    /// The alien a member gets when it chose none, such as the `mosh` CLI.
    fn default() -> Avatar {
        Avatar {
            head: Head::Round,
            eyes: Eyes::Two,
            look: Look::Googly,
            mouth: Mouth::Smile,
            top: Top::Antennae,
            extra: Extra::Plain,
            skin: Skin::Lime,
            backdrop: Backdrop::Night,
        }
    }
}

/// Which byte of an avatar names no option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("avatar byte {0} names no option")]
pub struct BadAvatar(pub usize);

impl Avatar {
    /// An avatar from eight random bytes, one per field. The caller draws them, so this stays
    /// pure.
    pub fn random(r: [u8; AVATAR_BYTES]) -> Avatar {
        Avatar {
            head: Head::pick(r[0]),
            eyes: Eyes::pick(r[1]),
            look: Look::pick(r[2]),
            mouth: Mouth::pick(r[3]),
            top: Top::pick(r[4]),
            extra: Extra::pick(r[5]),
            skin: Skin::pick(r[6]),
            backdrop: Backdrop::pick(r[7]),
        }
    }

    /// The wire form: each field's option index, in declaration order.
    pub fn to_bytes(self) -> [u8; AVATAR_BYTES] {
        [
            self.head as u8,
            self.eyes as u8,
            self.look as u8,
            self.mouth as u8,
            self.top as u8,
            self.extra as u8,
            self.skin as u8,
            self.backdrop as u8,
        ]
    }

    /// Reads the wire form, refusing a byte past its field's last option.
    pub fn from_bytes(b: [u8; AVATAR_BYTES]) -> Result<Avatar, BadAvatar> {
        Ok(Avatar {
            head: Head::from_index(b[0]).ok_or(BadAvatar(0))?,
            eyes: Eyes::from_index(b[1]).ok_or(BadAvatar(1))?,
            look: Look::from_index(b[2]).ok_or(BadAvatar(2))?,
            mouth: Mouth::from_index(b[3]).ok_or(BadAvatar(3))?,
            top: Top::from_index(b[4]).ok_or(BadAvatar(4))?,
            extra: Extra::from_index(b[5]).ok_or(BadAvatar(5))?,
            skin: Skin::from_index(b[6]).ok_or(BadAvatar(6))?,
            backdrop: Backdrop::from_index(b[7]).ok_or(BadAvatar(7))?,
        })
    }
}

// Postcard gets the eight bytes; JSON gets named options.
impl Serialize for Avatar {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            Avatar::serialize(self, s)
        } else {
            self.to_bytes().serialize(s)
        }
    }
}

impl<'de> Deserialize<'de> for Avatar {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Avatar, D::Error> {
        if d.is_human_readable() {
            Avatar::deserialize(d)
        } else {
            let bytes = <[u8; AVATAR_BYTES]>::deserialize(d)?;
            Avatar::from_bytes(bytes).map_err(D::Error::custom)
        }
    }
}

/// Changes a member may make at once before [`Pace`] holds the next one back.
pub const AVATAR_BURST: u32 = 4;
/// After the burst, one change lands per this many milliseconds.
pub const AVATAR_EVERY_MS: u64 = 2_000;

/// How often one member's avatar changes in the room: a burst of [`AVATAR_BURST`], then one
/// every [`AVATAR_EVERY_MS`]. A change that comes too soon waits, and a later one takes its
/// place, so the room always ends on the member's newest avatar and a member clicking through
/// the maker costs the room at most one snapshot every 2 s. Time is the caller's monotonic
/// `now_ms`.
///
/// It holds any value that is paced the same way: an avatar, or a member's looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pace<T> {
    credit: u32,
    /// When the credit last grew, or reached full.
    since_ms: u64,
    waiting: Option<T>,
}

impl<T> Pace<T> {
    pub fn new(now_ms: u64) -> Pace<T> {
        Pace {
            credit: AVATAR_BURST,
            since_ms: now_ms,
            waiting: None,
        }
    }

    fn earn(&mut self, now_ms: u64) {
        let earned = now_ms.saturating_sub(self.since_ms) / AVATAR_EVERY_MS;
        let room = u64::from(AVATAR_BURST - self.credit);
        if earned >= room {
            self.credit = AVATAR_BURST;
            self.since_ms = self.since_ms.max(now_ms);
        } else {
            // `earned` is below the burst, so it fits a u32.
            self.credit += earned as u32;
            self.since_ms += earned * AVATAR_EVERY_MS;
        }
    }

    /// The value to show now, or `None` when it waits for [`Pace::release`].
    pub fn offer(&mut self, value: T, now_ms: u64) -> Option<T> {
        self.earn(now_ms);
        if self.waiting.is_none() && self.credit > 0 {
            self.credit -= 1;
            return Some(value);
        }
        self.waiting = Some(value);
        None
    }

    /// The waiting value, once the pace allows it.
    pub fn release(&mut self, now_ms: u64) -> Option<T> {
        self.waiting.as_ref()?;
        self.earn(now_ms);
        if self.credit == 0 {
            return None;
        }
        self.credit -= 1;
        self.waiting.take()
    }

    /// Drops the waiting value: the member came back with a newer one in its `Hello`.
    pub fn cancel(&mut self) {
        self.waiting = None;
    }

    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many options each wire byte has.
    const COUNTS: [usize; AVATAR_BYTES] = [
        Head::ALL.len(),
        Eyes::ALL.len(),
        Look::ALL.len(),
        Mouth::ALL.len(),
        Top::ALL.len(),
        Extra::ALL.len(),
        Skin::ALL.len(),
        Backdrop::ALL.len(),
    ];

    fn every_avatar_option() -> Vec<Avatar> {
        // One avatar per option of each field, the other fields at their defaults.
        let mut out = Vec::new();
        for (field, &n) in COUNTS.iter().enumerate() {
            for i in 0..n {
                let mut b = Avatar::default().to_bytes();
                b[field] = i as u8;
                out.push(Avatar::from_bytes(b).unwrap());
            }
        }
        out
    }

    #[test]
    fn every_field_accepts_exactly_its_options() {
        for (field, &n) in COUNTS.iter().enumerate() {
            for v in 0..=u8::MAX {
                let mut b = Avatar::default().to_bytes();
                b[field] = v;
                let got = Avatar::from_bytes(b);
                if usize::from(v) < n {
                    assert_eq!(got.unwrap().to_bytes()[field], v, "field {field} value {v}");
                } else {
                    assert_eq!(got, Err(BadAvatar(field)), "field {field} value {v}");
                }
            }
        }
    }

    #[test]
    fn options_are_a_handful_each() {
        for n in COUNTS {
            assert!((4..=12).contains(&n), "{n} options");
        }
    }

    #[test]
    fn the_wire_form_is_exactly_eight_bytes() {
        for a in every_avatar_option() {
            let bytes = postcard::to_stdvec(&a).unwrap();
            assert_eq!(bytes, a.to_bytes(), "{a:?}");
            assert_eq!(postcard::from_bytes::<Avatar>(&bytes), Ok(a));
        }
    }

    #[test]
    fn postcard_refuses_a_bad_or_short_avatar() {
        for (field, &n) in COUNTS.iter().enumerate() {
            let mut b = Avatar::default().to_bytes();
            b[field] = n as u8;
            assert!(postcard::from_bytes::<Avatar>(&b).is_err(), "field {field}");
        }
        let b = Avatar::default().to_bytes();
        assert!(postcard::from_bytes::<Avatar>(&b[..AVATAR_BYTES - 1]).is_err());
    }

    #[test]
    fn json_uses_option_names_and_refuses_unknown_ones() {
        let a = Avatar {
            top: Top::PointyEars,
            ..Avatar::default()
        };
        let json = serde_json::to_value(a).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "head": "round", "eyes": "two", "look": "googly", "mouth": "smile",
                "top": "pointyEars", "extra": "plain", "skin": "lime", "backdrop": "night",
            })
        );
        assert_eq!(serde_json::from_value::<Avatar>(json.clone()).unwrap(), a);
        let mut bad = json.clone();
        bad["skin"] = "plaid".into();
        assert!(serde_json::from_value::<Avatar>(bad).is_err());
        let mut extra = json.clone();
        extra["hat"] = "fez".into();
        assert!(serde_json::from_value::<Avatar>(extra).is_err());
        let mut missing = json;
        missing.as_object_mut().unwrap().remove("mouth");
        assert!(serde_json::from_value::<Avatar>(missing).is_err());
    }

    #[test]
    fn random_covers_every_option_and_needs_no_rng() {
        for (field, &n) in COUNTS.iter().enumerate() {
            let mut seen = vec![false; n];
            for v in 0..=u8::MAX {
                let mut r = [0; AVATAR_BYTES];
                r[field] = v;
                seen[usize::from(Avatar::random(r).to_bytes()[field])] = true;
            }
            assert!(seen.iter().all(|s| *s), "field {field}");
        }
        assert_eq!(Avatar::random([7; 8]), Avatar::random([7; 8]));
    }

    fn alien(n: u8) -> Avatar {
        Avatar::random([n; AVATAR_BYTES])
    }

    #[test]
    fn a_burst_lands_at_once_then_one_every_two_seconds() {
        let mut p = Pace::new(1_000);
        for n in 0..AVATAR_BURST as u8 {
            assert_eq!(p.offer(alien(n), 1_000), Some(alien(n)));
        }
        assert_eq!(p.offer(alien(10), 1_000), None);
        assert!(p.waiting());
        assert_eq!(p.release(1_000 + AVATAR_EVERY_MS - 1), None);
        assert_eq!(p.release(1_000 + AVATAR_EVERY_MS), Some(alien(10)));
        assert!(!p.waiting());
        assert_eq!(p.release(1_000 + AVATAR_EVERY_MS), None);
        // Spent again: the next change waits a whole step.
        assert_eq!(p.offer(alien(11), 1_000 + AVATAR_EVERY_MS + 1), None);
        assert_eq!(p.release(1_000 + 2 * AVATAR_EVERY_MS - 1), None);
        assert_eq!(p.release(1_000 + 2 * AVATAR_EVERY_MS), Some(alien(11)));
    }

    #[test]
    fn a_newer_change_replaces_the_waiting_one() {
        let mut p = Pace::new(0);
        for n in 0..AVATAR_BURST as u8 {
            p.offer(alien(n), 0);
        }
        assert_eq!(p.offer(alien(20), 10), None);
        assert_eq!(p.offer(alien(21), 20), None);
        // Credit came back, but a change waits, so a new one queues behind it instead of
        // jumping ahead.
        assert_eq!(p.offer(alien(22), AVATAR_EVERY_MS), None);
        assert_eq!(p.release(AVATAR_EVERY_MS), Some(alien(22)));
        assert_eq!(p.release(10 * AVATAR_EVERY_MS), None);
    }

    #[test]
    fn credit_refills_to_the_burst_and_no_further() {
        let mut p = Pace::new(0);
        for n in 0..AVATAR_BURST as u8 {
            p.offer(alien(n), 0);
        }
        let later = 100 * AVATAR_EVERY_MS;
        for n in 0..AVATAR_BURST as u8 {
            assert_eq!(p.offer(alien(n), later), Some(alien(n)), "change {n}");
        }
        assert_eq!(p.offer(alien(9), later), None);
        // Partial steps carry over: two credits after 2.5 steps, the half step kept.
        let mut p = Pace::new(0);
        for n in 0..AVATAR_BURST as u8 {
            p.offer(alien(n), 0);
        }
        let t = 5 * AVATAR_EVERY_MS / 2;
        assert!(p.offer(alien(1), t).is_some());
        assert!(p.offer(alien(2), t).is_some());
        assert!(p.offer(alien(3), t).is_none());
        assert_eq!(p.release(3 * AVATAR_EVERY_MS - 1), None);
        assert_eq!(p.release(3 * AVATAR_EVERY_MS), Some(alien(3)));
    }

    #[test]
    fn a_clock_that_stands_still_or_steps_back_earns_nothing() {
        let mut p = Pace::new(5_000);
        for n in 0..AVATAR_BURST as u8 {
            p.offer(alien(n), 5_000);
        }
        assert_eq!(p.offer(alien(9), 0), None);
        assert_eq!(p.release(4_000), None);
        assert_eq!(p.release(5_000 + AVATAR_EVERY_MS), Some(alien(9)));
    }

    #[test]
    fn cancel_drops_the_waiting_change() {
        let mut p = Pace::new(0);
        for n in 0..=AVATAR_BURST as u8 {
            p.offer(alien(n), 0);
        }
        assert!(p.waiting());
        p.cancel();
        assert!(!p.waiting());
        assert_eq!(p.release(AVATAR_EVERY_MS), None);
    }
}

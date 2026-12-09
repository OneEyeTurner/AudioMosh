//! The mark a member's alien wears while it is on stage.
//!
//! A [`StageMark`] is one of a fixed list of drawings the app holds: a ring, a star, a hat. Only
//! its index travels, as byte 0 of a member's [`crate::looks::Looks`], so a peer can send nothing
//! but the choice. A mark is decoration, so a byte this build does not know, and
//! [`crate::looks::UNSET`], read as [`StageMark::Ring`], the default, and never fail the frame
//! they came in.
//!
//! The list is fixed once it ships: `settings.json` stores the mark by name, and a mark added
//! later would be a variant an older build reads there, which the persisted files rule forbids.
//! A later mark needs a field of its own.

use serde::{Deserialize, Serialize};

/// A member's on-stage mark. Wire byte: its index in [`StageMark::ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum StageMark {
    /// A clean ring in the accent colour, just outside the alien. What a member who never chose
    /// one shows, and what a byte from a newer build reads as.
    #[default]
    Ring,
    Star,
    Eq,
    Pulse,
    Beam,
    Moon,
    Signal,
    Stars,
    Nebula,
    Plasma,
    Dust,
    PartyHat,
    Shades,
    CowFan,
    Stache,
}

impl StageMark {
    /// Every mark, in wire order.
    pub const ALL: [StageMark; 15] = [
        StageMark::Ring,
        StageMark::Star,
        StageMark::Eq,
        StageMark::Pulse,
        StageMark::Beam,
        StageMark::Moon,
        StageMark::Signal,
        StageMark::Stars,
        StageMark::Nebula,
        StageMark::Plasma,
        StageMark::Dust,
        StageMark::PartyHat,
        StageMark::Shades,
        StageMark::CowFan,
        StageMark::Stache,
    ];

    /// The wire byte.
    pub fn to_byte(self) -> u8 {
        self as u8
    }

    /// The mark a wire byte names. Total: a byte past the list, a newer build's mark or
    /// [`crate::looks::UNSET`], is the ring.
    pub fn from_byte(b: u8) -> StageMark {
        Self::ALL.get(usize::from(b)).copied().unwrap_or_default()
    }

    /// The camelCase name the settings file, the UI and the CLI use.
    pub fn name(self) -> &'static str {
        match self {
            StageMark::Ring => "ring",
            StageMark::Star => "star",
            StageMark::Eq => "eq",
            StageMark::Pulse => "pulse",
            StageMark::Beam => "beam",
            StageMark::Moon => "moon",
            StageMark::Signal => "signal",
            StageMark::Stars => "stars",
            StageMark::Nebula => "nebula",
            StageMark::Plasma => "plasma",
            StageMark::Dust => "dust",
            StageMark::PartyHat => "partyHat",
            StageMark::Shades => "shades",
            StageMark::CowFan => "cowFan",
            StageMark::Stache => "stache",
        }
    }

    /// The mark `name` names, or `None` for a name this build does not know.
    pub fn from_name(name: &str) -> Option<StageMark> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_byte_is_the_index_and_every_byte_decodes() {
        for (i, m) in StageMark::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(m.to_byte()), i);
            assert_eq!(StageMark::from_byte(m.to_byte()), m);
        }
        for b in StageMark::ALL.len() as u8..=u8::MAX {
            assert_eq!(StageMark::from_byte(b), StageMark::Ring, "byte {b}");
        }
    }

    /// 255 is "unset" in every part of [`crate::looks::Looks`]: no mark chosen, so the ring.
    #[test]
    fn byte_255_is_the_ring() {
        assert_eq!(StageMark::from_byte(crate::looks::UNSET), StageMark::Ring);
        assert_eq!(StageMark::from_byte(255), StageMark::Ring);
    }

    #[test]
    fn names_match_serde_and_read_back() {
        for m in StageMark::ALL {
            assert_eq!(serde_json::to_value(m).unwrap(), m.name());
            assert_eq!(
                serde_json::from_value::<StageMark>(m.name().into()).unwrap(),
                m
            );
            assert_eq!(StageMark::from_name(m.name()), Some(m));
        }
        assert_eq!(StageMark::PartyHat.name(), "partyHat");
        assert_eq!(StageMark::CowFan.name(), "cowFan");
        assert_eq!(StageMark::from_name("PartyHat"), None);
        assert_eq!(StageMark::from_name("fez"), None);
        assert_eq!(StageMark::default(), StageMark::Ring);
    }
}

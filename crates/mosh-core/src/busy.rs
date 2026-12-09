//! Menu presence: which menu that covers the room each member works in, so friends see that
//! member's alien go to work at the control that opens it. Peers learn one byte per member and
//! nothing from inside the menu.
//!
//! Each app says its menu, or none, and says it again every [`RESTATE_MS`] while one is open. The
//! host keeps a [`Board`] of the members at work, forgets a member [`FORGET_MS`] after its last
//! word or at once when it leaves or drops, so an app that crashed in a menu does not leave an
//! alien at work, and sends the board at most every [`BOARD_EVERY_MS`]. Pure: time enters as
//! `now_ms`.

use std::collections::BTreeMap;

use crate::ids::MemberIdx;

/// An app says its open menu again this often.
pub const RESTATE_MS: u64 = 20_000;
/// The host forgets a member's menu this long after its last word.
pub const FORGET_MS: u64 = 30_000;
/// The host sends the board at most this often.
pub const BOARD_EVERY_MS: u64 = 250;

/// A menu that covers the room. On the wire it is its byte: bytes never change meaning, a new
/// menu goes after the last, and a byte this build does not know reads as [`Menu::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Menu {
    Other = 0,
    Settings = 1,
    Library = 2,
    Share = 3,
    Invite = 4,
    Sequencer = 5,
    Temperament = 6,
    Favorites = 7,
}

impl Menu {
    /// Every menu, in byte order.
    pub const ALL: [Menu; 8] = [
        Menu::Other,
        Menu::Settings,
        Menu::Library,
        Menu::Share,
        Menu::Invite,
        Menu::Sequencer,
        Menu::Temperament,
        Menu::Favorites,
    ];

    pub fn from_byte(b: u8) -> Menu {
        Menu::ALL
            .get(usize::from(b))
            .copied()
            .unwrap_or(Menu::Other)
    }

    pub fn to_byte(self) -> u8 {
        self as u8
    }

    /// The app's name for the menu.
    pub fn name(self) -> &'static str {
        match self {
            Menu::Other => "other",
            Menu::Settings => "settings",
            Menu::Library => "library",
            Menu::Share => "share",
            Menu::Invite => "invite",
            Menu::Sequencer => "sequencer",
            Menu::Temperament => "temperament",
            Menu::Favorites => "favorites",
        }
    }

    /// The menu with the app's name `name`, or `None` for a name this build does not know.
    pub fn from_name(name: &str) -> Option<Menu> {
        Menu::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// The host's record of who works in which menu. Each host starts its own: members restate
/// their menus to a new host.
#[derive(Debug, Default)]
pub struct Board {
    /// Each member at work: its menu, and when it last said so.
    at_work: BTreeMap<MemberIdx, (Menu, u64)>,
    /// What [`Board::take`] last returned.
    sent: Vec<(MemberIdx, Menu)>,
    sent_at: Option<u64>,
}

impl Board {
    /// Member `who` works in `menu`, or in none. `who` comes from the connection.
    pub fn set(&mut self, who: MemberIdx, menu: Option<Menu>, now_ms: u64) {
        match menu {
            Some(menu) => self.at_work.insert(who, (menu, now_ms)),
            None => self.at_work.remove(&who),
        };
    }

    /// Member `who` left or dropped.
    pub fn leave(&mut self, who: MemberIdx) {
        self.at_work.remove(&who);
    }

    /// The board to send, in member order, when it changed since the last one and that went at
    /// least [`BOARD_EVERY_MS`] ago. First forgets each member silent for [`FORGET_MS`].
    pub fn take(&mut self, now_ms: u64) -> Option<Vec<(MemberIdx, Menu)>> {
        self.at_work
            .retain(|_, (_, at)| now_ms < at.saturating_add(FORGET_MS));
        let now = self.list();
        if now == self.sent
            || self
                .sent_at
                .is_some_and(|at| now_ms < at.saturating_add(BOARD_EVERY_MS))
        {
            return None;
        }
        self.sent.clone_from(&now);
        self.sent_at = Some(now_ms);
        Some(now)
    }

    /// When to call [`Board::take`] next: once a change may go, or a member is to be forgotten.
    /// `None` while neither waits.
    pub fn next_due(&self) -> Option<u64> {
        let change = (self.list() != self.sent).then(|| {
            self.sent_at
                .map_or(0, |at| at.saturating_add(BOARD_EVERY_MS))
        });
        let forget = self
            .at_work
            .values()
            .map(|(_, at)| at.saturating_add(FORGET_MS))
            .min();
        change.into_iter().chain(forget).min()
    }

    fn list(&self) -> Vec<(MemberIdx, Menu)> {
        self.at_work
            .iter()
            .map(|(m, (menu, _))| (*m, *menu))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    #[test]
    fn a_menu_is_its_byte_and_an_unknown_byte_reads_as_other() {
        for (b, menu) in Menu::ALL.into_iter().enumerate() {
            assert_eq!(menu.to_byte(), b as u8);
            assert_eq!(Menu::from_byte(b as u8), menu);
            assert_eq!(Menu::from_name(menu.name()), Some(menu));
        }
        assert_eq!(Menu::from_byte(8), Menu::Other);
        assert_eq!(Menu::from_byte(u8::MAX), Menu::Other);
        assert_eq!(Menu::from_name("Settings"), None);
        assert_eq!(Menu::from_name("queue"), None);
    }

    #[test]
    fn the_board_goes_out_when_it_changes() {
        let mut b = Board::default();
        assert_eq!((b.take(0), b.next_due()), (None, None), "nobody at work");
        b.set(m(2), Some(Menu::Library), 0);
        b.set(m(1), Some(Menu::Settings), 0);
        assert_eq!(b.next_due(), Some(0));
        assert_eq!(
            b.take(0),
            Some(vec![(m(1), Menu::Settings), (m(2), Menu::Library)])
        );
        assert_eq!(b.take(1_000), None, "unchanged");
        // Saying the same again changes nothing.
        b.set(m(1), Some(Menu::Settings), 1_000);
        assert_eq!(b.take(1_000), None);
        b.set(m(1), None, 2_000);
        assert_eq!(b.take(2_000), Some(vec![(m(2), Menu::Library)]));
        b.leave(m(2));
        assert_eq!(
            b.take(3_000),
            Some(vec![]),
            "a member who left is at work no more"
        );
    }

    #[test]
    fn the_board_goes_out_at_most_every_250_ms_with_the_last_word() {
        let mut b = Board::default();
        b.set(m(1), Some(Menu::Settings), 0);
        assert!(b.take(0).is_some());
        b.set(m(1), Some(Menu::Library), 10);
        b.set(m(1), Some(Menu::Share), 20);
        assert_eq!(b.next_due(), Some(BOARD_EVERY_MS));
        assert_eq!(b.take(BOARD_EVERY_MS - 1), None);
        assert_eq!(b.take(BOARD_EVERY_MS), Some(vec![(m(1), Menu::Share)]));
        // Changed and changed back before it could go: nothing to send.
        b.set(m(1), Some(Menu::Invite), 300);
        b.set(m(1), Some(Menu::Share), 310);
        assert_eq!(b.take(2 * BOARD_EVERY_MS), None);
    }

    #[test]
    fn a_member_silent_for_30_s_is_forgotten_and_one_that_restates_is_kept() {
        let mut b = Board::default();
        b.set(m(1), Some(Menu::Settings), 0);
        b.set(m(2), Some(Menu::Library), 0);
        assert!(b.take(0).is_some());
        b.set(m(2), Some(Menu::Library), RESTATE_MS);
        assert_eq!(b.next_due(), Some(FORGET_MS));
        assert_eq!(b.take(FORGET_MS - 1), None);
        assert_eq!(b.take(FORGET_MS), Some(vec![(m(2), Menu::Library)]));
        assert_eq!(b.next_due(), Some(RESTATE_MS + FORGET_MS));
    }
}

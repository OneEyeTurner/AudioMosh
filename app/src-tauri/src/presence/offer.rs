//! "Let Discord friends ask to join": while this member hosts with the setting on, Discord shows
//! the join code of an ask-first invite made for it, and its Ask to Join button. Every friend
//! who clicks still knocks and waits for the host's Admit.
//!
//! The invite is labelled [`DISCORD_LABEL`], a label no link from the invite panel may take, so
//! the app knows it and never lets it lose its approval. It admits new people for 15 minutes and
//! a fresh one replaces it after 10, so a code on a profile stops working at most 5 minutes after
//! Discord stops showing it. Turning the setting off, turning presence off and losing the host
//! role turn every Discord invite off at once.

use mosh_core::invite::{InviteId, InviteInfo, InviteStatus};

/// The label of the invites this module makes.
pub const DISCORD_LABEL: &str = "Discord";
/// How long a Discord invite admits new people.
pub const TTL_MS: u64 = 15 * 60_000;
/// How long until a fresh invite replaces the one Discord shows.
pub const ROTATE_MS: u64 = 10 * 60_000;

/// Whether `label` is the one kept for Discord's invites, in any case and with spaces around it.
pub fn is_discord_label(label: &str) -> bool {
    label.trim().eq_ignore_ascii_case(DISCORD_LABEL)
}

/// Whether `invite` is one of the Discord invites.
pub fn is_discord(invite: &InviteInfo) -> bool {
    invite.label.as_deref().is_some_and(is_discord_label)
}

/// What the follower does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Make a Discord invite and show its code.
    Mint,
    /// Take the code away, and turn off these Discord invites that still admit people.
    Withdraw(Vec<InviteId>),
    /// Nothing until something changes, or until this time, to rotate.
    Wait(Option<u64>),
}

/// The Discord invites of one room, as plain rules over `now_ms`, the follower's monotonic clock.
#[derive(Debug, Default)]
pub struct Offers {
    /// The invite whose code Discord shows, and when it was made.
    current: Option<(InviteId, u64)>,
    /// The host turned that invite off. No new one until the offer stops and starts again.
    stopped: bool,
}

impl Offers {
    /// The next step, given whether to offer a code now (the setting is on, presence is on and
    /// this member hosts) and the host's invites.
    pub fn step(
        &mut self,
        want: bool,
        invites: &[InviteInfo],
        now_ms: u64,
        rotate_ms: u64,
    ) -> Step {
        let live = || {
            invites
                .iter()
                .filter(|i| is_discord(i) && i.status == InviteStatus::Live)
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        if !want {
            self.stopped = false;
            let live = live();
            return match self.current.take().is_some() || !live.is_empty() {
                true => Step::Withdraw(live),
                false => Step::Wait(None),
            };
        }
        if self.stopped {
            return Step::Wait(None);
        }
        let Some((id, made)) = self.current else {
            return Step::Mint;
        };
        let rotate_at = made.saturating_add(rotate_ms);
        let shown = invites.iter().find(|i| i.id == id && is_discord(i));
        match shown.map(|i| i.status) {
            Some(InviteStatus::Revoked) => {
                self.current = None;
                self.stopped = true;
                Step::Withdraw(live())
            }
            Some(InviteStatus::Live) if now_ms < rotate_at => Step::Wait(Some(rotate_at)),
            // Time to rotate, or it expired or was used up, or the gate forgot it.
            _ => Step::Mint,
        }
    }

    /// The invite whose code Discord shows.
    pub fn current(&self) -> Option<InviteId> {
        self.current.map(|(id, _)| id)
    }

    /// The invite `id` was made at `now_ms`, and Discord shows its code from now on.
    pub fn minted(&mut self, id: InviteId, now_ms: u64) {
        self.current = Some((id, now_ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROTATE: u64 = 1_000;

    fn invite(id: u32, label: Option<&str>, status: InviteStatus) -> InviteInfo {
        InviteInfo {
            id: InviteId(id),
            label: label.map(Into::into),
            created_ms: 0,
            expires_ms: Some(TTL_MS),
            max_uses: None,
            uses: 0,
            approval: true,
            status,
        }
    }

    fn discord(id: u32, status: InviteStatus) -> InviteInfo {
        invite(id, Some(DISCORD_LABEL), status)
    }

    #[test]
    fn the_discord_label_is_known_in_any_case() {
        for l in ["Discord", "discord", " DISCORD ", "Discord\n"] {
            assert!(is_discord_label(l), "{l:?}");
        }
        for l in ["", "Discord friends", "Disc ord", "My Discord"] {
            assert!(!is_discord_label(l), "{l:?}");
        }
        assert!(is_discord(&discord(1, InviteStatus::Live)));
        assert!(!is_discord(&invite(1, None, InviteStatus::Live)));
        assert!(!is_discord(&invite(1, Some("Raid"), InviteStatus::Live)));
    }

    #[test]
    fn it_mints_when_asked_and_rotates_after_the_period() {
        let mut o = Offers::default();
        assert_eq!(o.step(false, &[], 0, ROTATE), Step::Wait(None));
        assert_eq!(o.step(true, &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 10);
        let one = [discord(1, InviteStatus::Live)];
        assert_eq!(o.step(true, &one, 500, ROTATE), Step::Wait(Some(1_010)));
        assert_eq!(
            o.step(true, &one, 1_010, ROTATE),
            Step::Mint,
            "time to rotate"
        );
        o.minted(InviteId(2), 1_010);
        // The old one keeps admitting until it expires on its own.
        let two = [
            discord(1, InviteStatus::Live),
            discord(2, InviteStatus::Live),
        ];
        assert_eq!(o.step(true, &two, 1_100, ROTATE), Step::Wait(Some(2_010)));
    }

    #[test]
    fn stopping_the_offer_takes_the_code_away_and_turns_off_every_discord_invite() {
        let mut o = Offers::default();
        assert_eq!(o.step(true, &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(2), 0);
        let mixed = [
            discord(1, InviteStatus::Live),
            discord(2, InviteStatus::Live),
            discord(3, InviteStatus::Expired),
            invite(4, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(
            o.step(false, &mixed, 5, ROTATE),
            Step::Withdraw(vec![InviteId(1), InviteId(2)])
        );
        let after = [
            discord(1, InviteStatus::Revoked),
            discord(2, InviteStatus::Revoked),
            invite(4, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(o.step(false, &after, 6, ROTATE), Step::Wait(None));
        // Starting again makes a fresh one.
        assert_eq!(o.step(true, &after, 7, ROTATE), Step::Mint);
    }

    #[test]
    fn a_discord_invite_the_host_turned_off_stays_off_until_the_offer_restarts() {
        let mut o = Offers::default();
        assert_eq!(o.step(true, &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 0);
        let off = [discord(1, InviteStatus::Revoked)];
        assert_eq!(o.step(true, &off, 5, ROTATE), Step::Withdraw(vec![]));
        assert_eq!(
            o.step(true, &off, 5_000, ROTATE),
            Step::Wait(None),
            "not even to rotate"
        );
        assert_eq!(o.step(false, &off, 5_001, ROTATE), Step::Wait(None));
        assert_eq!(o.step(true, &off, 5_002, ROTATE), Step::Mint);
    }

    #[test]
    fn a_discord_invite_that_expired_or_was_pruned_is_replaced() {
        let mut o = Offers::default();
        assert_eq!(o.step(true, &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 0);
        // A computer that slept past the expiry.
        let expired = [discord(1, InviteStatus::Expired)];
        assert_eq!(o.step(true, &expired, 10, ROTATE), Step::Mint);
        o.minted(InviteId(2), 10);
        assert_eq!(o.step(true, &[], 20, ROTATE), Step::Mint, "pruned");
        o.minted(InviteId(3), 20);
        // A new gate may give the same id to a link the host made: that is not Discord's.
        let reused = [invite(3, Some("Raid"), InviteStatus::Live)];
        assert_eq!(
            o.step(true, &reused, 30, ROTATE),
            Step::Mint,
            "not Discord's"
        );
    }
}

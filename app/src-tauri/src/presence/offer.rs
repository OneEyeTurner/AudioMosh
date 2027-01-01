//! "Let Discord friends ask to join": while this member hosts with the setting on, Discord shows
//! the join code of an ask-first invite made for it, and its Ask to Join button. Every friend
//! who clicks still knocks and waits for the host's Admit.
//!
//! The invite is labelled [`DISCORD_LABEL`], a label no link from the invite panel may take, so
//! the app knows it and never lets it lose its approval. It admits new people for 15 minutes and
//! a fresh one replaces it after 10. Once the host's gate lists the fresh one, the old one
//! expires at once, so only the code Discord shows admits anyone new. A kick, and the host no
//! longer sharing the code with its members, replace it at once ([`Offers::rotate_now`]), since
//! members hold the old one. A friend the old one let in
//! still gets back in on its key, and a knock waiting on it still waits for the host. Turning the
//! setting off, turning presence off and losing the host role turn every Discord invite off at
//! once, with the knocks waiting on any of them.
//!
//! The invite a member's friends knock with (`member_invite`) is kept by the same rules under its
//! own label. [`Offers`] holds the rules and [`Kept`] runs them on a room.

use std::time::Duration;

use mosh_core::invite::{InviteId, InviteInfo, InvitePolicy, InviteStatus, Knock};
use mosh_engine::{GateView, Room};
use tokio::sync::watch;
use tokio::time::{Instant, timeout};

use super::Offering;

/// The label of the invites this module makes.
pub const DISCORD_LABEL: &str = "Discord";
/// How long a Discord invite admits new people.
pub const TTL_MS: u64 = 15 * 60_000;
/// How long until a fresh invite replaces the one Discord shows.
pub const ROTATE_MS: u64 = 10 * 60_000;
/// Every Discord invite, and every member invite: anyone who uses it knocks, a device the host
/// knows from another room too, and all of them together hold one invite's share of the room's
/// knock slots.
pub const POLICY: InvitePolicy = InvitePolicy {
    ttl_ms: Some(TTL_MS),
    max_uses: None,
    approval: true,
    always_ask: true,
    shared_knocks: true,
};

/// Whether `label` is `kept`, a label the app keeps for itself, in any case and with spaces
/// around it.
pub fn is_label(label: &str, kept: &str) -> bool {
    label.trim().eq_ignore_ascii_case(kept)
}

/// Whether `invite` is one of those the app keeps under `kept`.
pub fn labelled(invite: &InviteInfo, kept: &str) -> bool {
    invite.label.as_deref().is_some_and(|l| is_label(l, kept))
}

/// What the follower does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Make a Discord invite and show its code.
    Mint,
    /// Take the code away, and turn off these Discord invites: those that still admit people,
    /// and those a knock still waits on.
    Withdraw(Vec<InviteId>),
    /// Keep the code, and make these older Discord invites expire now, so only the shown one
    /// admits anyone new.
    Retire(Vec<InviteId>),
    /// Nothing until something changes, or until this time, to rotate.
    Wait(Option<u64>),
}

/// The invites of one label in one room, as plain rules over `now_ms`, the follower's monotonic
/// clock.
#[derive(Debug)]
pub struct Offers {
    /// What marks these invites: [`DISCORD_LABEL`] or the member invite's.
    label: &'static str,
    /// The invite whose code is handed out, and when it was made.
    current: Option<(InviteId, u64)>,
    /// That invite must go now: people hold its code who should not.
    due: bool,
    /// The host turned that invite off. No new one until the offer stops and starts again.
    stopped: bool,
}

impl Offers {
    pub fn new(label: &'static str) -> Self {
        Offers {
            label,
            current: None,
            due: false,
            stopped: false,
        }
    }

    /// The next step, given whether to offer a code now (the setting is on and this member hosts),
    /// the host's invites and its knocks.
    pub fn step(
        &mut self,
        want: bool,
        invites: &[InviteInfo],
        knocks: &[Knock],
        now_ms: u64,
        rotate_ms: u64,
    ) -> Step {
        let open = |i: &InviteInfo| {
            i.status == InviteStatus::Live || knocks.iter().any(|k| k.via.invite() == Some(i.id))
        };
        let open = || {
            invites
                .iter()
                .filter(|i| labelled(i, self.label) && open(i))
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        if !want {
            self.stopped = false;
            self.due = false;
            let open = open();
            return match self.current.take().is_some() || !open.is_empty() {
                true => Step::Withdraw(open),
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
        let shown = invites
            .iter()
            .find(|i| i.id == id && labelled(i, self.label));
        match shown.map(|i| i.status) {
            Some(InviteStatus::Revoked) => {
                self.current = None;
                self.due = false;
                self.stopped = true;
                Step::Withdraw(open())
            }
            Some(InviteStatus::Live) if now_ms < rotate_at && !self.due => {
                // The gate lists the shown invite, so the code works: older ones go.
                let older: Vec<InviteId> = invites
                    .iter()
                    .filter(|i| {
                        labelled(i, self.label) && i.status == InviteStatus::Live && i.id != id
                    })
                    .map(|i| i.id)
                    .collect();
                match older.is_empty() {
                    true => Step::Wait(Some(rotate_at)),
                    false => Step::Retire(older),
                }
            }
            // Time to rotate, or it expired or was used up, or the gate forgot it.
            _ => Step::Mint,
        }
    }

    /// Whether the gate lists the invite whose code Discord shows as live, so the code works.
    pub fn live(&self, invites: &[InviteInfo]) -> bool {
        self.current.is_some_and(|(id, _)| {
            invites
                .iter()
                .any(|i| i.id == id && i.status == InviteStatus::Live)
        })
    }

    /// Replaces the shown invite at the next step instead of when its time comes. The old one is
    /// retired, never revoked, so whoever it let in stays and whoever knocks on it still waits.
    pub fn rotate_now(&mut self) {
        self.due = self.current.is_some();
    }

    /// The room would not make a fresh invite. The one that had to go now, if any, goes all the
    /// same: retire it.
    pub fn mint_failed(&mut self) -> Option<InviteId> {
        let due = std::mem::take(&mut self.due);
        self.current.filter(|_| due).map(|(id, _)| id)
    }

    /// The invite `id` was made at `now_ms`, and its code is the one handed out from now on.
    pub fn minted(&mut self, id: InviteId, now_ms: u64) {
        self.current = Some((id, now_ms));
        self.due = false;
    }
}

/// One invite a hosting room keeps by [`Offers`]' rules, with its code: the one Discord shows, and
/// the one for members' friends.
pub struct Kept {
    label: &'static str,
    offers: Offers,
    offering: Offering,
    /// What [`Offers`] counts its time from.
    start: Instant,
    /// Set after the room would not make an invite: not asked again before this.
    retry_at: Option<Instant>,
    generation: u64,
    code: Option<String>,
}

impl Kept {
    /// `generation` counts the times the offer stopped and started, as the caller has it now.
    pub fn new(label: &'static str, offering: Offering, generation: u64) -> Self {
        Kept {
            label,
            offers: Offers::new(label),
            offering,
            start: Instant::now(),
            retry_at: None,
            generation,
            code: None,
        }
    }

    /// The code to hand the room's members while `sharing`: only one that works.
    pub fn shared(&self, invites: &[InviteInfo], sharing: bool) -> Option<String> {
        self.code
            .clone()
            .filter(|_| sharing && self.offers.live(invites))
    }

    /// Replaces the code at the next step: people hold it who should not.
    pub fn rotate_now(&mut self) {
        self.offers.rotate_now();
        self.retry_at = None;
    }

    /// Does on `room` what the rules say now. `want` is whether to keep a code at all, and a new
    /// `generation` that the offer stopped and started since the last step. `show` hears each
    /// change of the code. Gives when to step again at the latest.
    pub async fn step(
        &mut self,
        room: &Room,
        gate: &mut watch::Receiver<GateView>,
        want: bool,
        generation: u64,
        view: &GateView,
        mut show: impl FnMut(Option<&str>),
    ) -> Option<Instant> {
        let (invites, knocks) = (&view.invites, &view.knocks);
        let now = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let rotate = self.offering.rotate_ms;
        let mut steps = Vec::with_capacity(2);
        // The offer went off and on again since the last look: end the old one first.
        if generation != self.generation {
            self.generation = generation;
            self.retry_at = None;
            steps.push(self.offers.step(false, invites, knocks, now, rotate));
        }
        // After a failed invite, wait before the next try. Stopping never waits.
        if !want || self.retry_at.is_none_or(|t| Instant::now() >= t) {
            self.retry_at = None;
            steps.push(self.offers.step(want, invites, knocks, now, rotate));
        }
        let mut wake = None;
        for step in steps {
            match step {
                Step::Withdraw(ids) => {
                    self.code = None;
                    show(None);
                    for id in ids {
                        // Only fails once this member no longer hosts, and the invite died then.
                        let _ = room.revoke_invite(id);
                    }
                }
                Step::Retire(ids) => {
                    // Not revoked: the friends let in through an old code still get back in.
                    for id in ids {
                        let _ = room.retire_invite(id);
                    }
                }
                Step::Mint => match room.invite(POLICY, Some(self.label.into())).await {
                    Ok((id, ticket)) => {
                        self.offers.minted(id, now);
                        self.code = Some(ticket.join_code());
                        show(self.code.as_deref());
                        // The host answers before it publishes the gate. Until the gate lists
                        // the new invite, the rules would think it gone and make another.
                        let listed = gate.wait_for(|g| g.invites.iter().any(|i| i.id == id));
                        let _ = timeout(Duration::from_secs(2), listed).await;
                        wake = Some(Instant::now());
                    }
                    // A code already handed out keeps working until its invite expires, and goes
                    // once it does. One that had to go now goes now, and the place it leaves in
                    // the gate may be the one a fresh invite needs, so that one is asked for as
                    // soon as the gate shows it gone.
                    Err(_) => match self.offers.mint_failed() {
                        Some(id) => {
                            show(None);
                            let _ = room.retire_invite(id);
                        }
                        None => {
                            if !self.offers.live(invites) {
                                show(None);
                            }
                            self.retry_at = Some(
                                Instant::now() + Duration::from_millis(self.offering.retry_ms),
                            );
                        }
                    },
                },
                Step::Wait(at) => {
                    let at = at.map(|ms| self.start + Duration::from_millis(ms));
                    wake = wake.or(at);
                }
            }
        }
        wake.or(self.retry_at)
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
    fn every_discord_invite_asks_first_and_shares_one_invites_knocks() {
        // Everyone knocks, known devices too, and Discord never takes the room's knock slots.
        let p = POLICY;
        let flags = (p.approval, p.always_ask, p.shared_knocks);
        assert_eq!(flags, (true, true, true));
        assert_eq!((p.ttl_ms, p.max_uses), (Some(TTL_MS), None));
    }

    #[test]
    fn a_kept_label_is_known_in_any_case() {
        for l in ["Discord", "discord", " DISCORD ", "Discord\n"] {
            assert!(is_label(l, DISCORD_LABEL), "{l:?}");
        }
        for l in ["", "Discord friends", "Disc ord", "My Discord"] {
            assert!(!is_label(l, DISCORD_LABEL), "{l:?}");
        }
        let kept = |i| labelled(&i, DISCORD_LABEL);
        assert!(kept(discord(1, InviteStatus::Live)));
        assert!(!kept(invite(1, None, InviteStatus::Live)));
        assert!(!kept(invite(1, Some("Raid"), InviteStatus::Live)));
    }

    #[test]
    fn it_mints_when_asked_and_rotates_after_the_period() {
        let mut o = Offers::new(DISCORD_LABEL);
        assert_eq!(o.step(false, &[], &[], 0, ROTATE), Step::Wait(None));
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 10);
        let one = [discord(1, InviteStatus::Live)];
        assert_eq!(
            o.step(true, &one, &[], 500, ROTATE),
            Step::Wait(Some(1_010))
        );
        assert_eq!(
            o.step(true, &one, &[], 1_010, ROTATE),
            Step::Mint,
            "time to rotate"
        );
        o.minted(InviteId(2), 1_010);
        // Once the gate lists the new one, the old one goes, so one code works at a time.
        let two = [
            discord(1, InviteStatus::Live),
            discord(2, InviteStatus::Live),
            invite(3, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(
            o.step(true, &two, &[], 1_100, ROTATE),
            Step::Retire(vec![InviteId(1)])
        );
        let retired = [
            discord(1, InviteStatus::Expired),
            discord(2, InviteStatus::Live),
            invite(3, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(
            o.step(true, &retired, &[], 1_200, ROTATE),
            Step::Wait(Some(2_010))
        );
    }

    #[test]
    fn stopping_the_offer_takes_the_code_away_and_turns_off_every_discord_invite() {
        let mut o = Offers::new(DISCORD_LABEL);
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(2), 0);
        let mixed = [
            discord(1, InviteStatus::Live),
            discord(2, InviteStatus::Live),
            discord(3, InviteStatus::Expired),
            invite(4, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(
            o.step(false, &mixed, &[], 5, ROTATE),
            Step::Withdraw(vec![InviteId(1), InviteId(2)])
        );
        let after = [
            discord(1, InviteStatus::Revoked),
            discord(2, InviteStatus::Revoked),
            invite(4, Some("Raid"), InviteStatus::Live),
        ];
        assert_eq!(o.step(false, &after, &[], 6, ROTATE), Step::Wait(None));
        // Starting again makes a fresh one.
        assert_eq!(o.step(true, &after, &[], 7, ROTATE), Step::Mint);
    }

    #[test]
    fn a_rotation_due_now_mints_at_once_and_retires_the_old_code() {
        let mut o = Offers::new(DISCORD_LABEL);
        o.rotate_now();
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 0);
        let one = [discord(1, InviteStatus::Live)];
        assert_eq!(
            o.step(true, &one, &[], 1, ROTATE),
            Step::Wait(Some(1_000)),
            "nothing was due before the first code"
        );
        o.rotate_now();
        // Due until a fresh one is made, however often it is asked for.
        o.rotate_now();
        assert_eq!(o.step(true, &one, &[], 2, ROTATE), Step::Mint);
        o.minted(InviteId(2), 2);
        let two = [
            discord(1, InviteStatus::Live),
            discord(2, InviteStatus::Live),
        ];
        assert_eq!(
            o.step(true, &two, &[], 3, ROTATE),
            Step::Retire(vec![InviteId(1)])
        );
        assert_eq!(
            o.step(true, &two[1..], &[], 4, ROTATE),
            Step::Wait(Some(1_002)),
            "once"
        );
    }

    #[test]
    fn a_code_that_had_to_go_goes_when_no_fresh_one_can_be_made() {
        let mut o = Offers::new(DISCORD_LABEL);
        o.minted(InviteId(1), 0);
        assert_eq!(o.mint_failed(), None, "a timed rotation keeps the old code");
        o.rotate_now();
        assert_eq!(o.mint_failed(), Some(InviteId(1)));
        assert_eq!(o.mint_failed(), None);
        let retired = [discord(1, InviteStatus::Expired)];
        assert!(!o.live(&retired));
        assert_eq!(o.step(true, &retired, &[], 1, ROTATE), Step::Mint);
    }

    #[test]
    fn stopping_the_offer_forgets_a_rotation_that_was_due() {
        let mut o = Offers::new(DISCORD_LABEL);
        o.minted(InviteId(1), 0);
        o.rotate_now();
        let live = [discord(1, InviteStatus::Live)];
        assert_eq!(
            o.step(false, &live, &[], 1, ROTATE),
            Step::Withdraw(vec![InviteId(1)])
        );
        o.minted(InviteId(2), 2);
        let fresh = [discord(2, InviteStatus::Live)];
        assert_eq!(
            o.step(true, &fresh, &[], 3, ROTATE),
            Step::Wait(Some(1_002))
        );
    }

    fn knock(id: u32, invite: u32) -> Knock {
        Knock {
            id: mosh_core::invite::KnockId(id),
            peer: mosh_core::ids::PeerId([id as u8; 32]),
            name: format!("k{id}"),
            via: InviteId(invite).into(),
            since_ms: 0,
            deadline_ms: 120_000,
            kicked_before: false,
        }
    }

    #[test]
    fn stopping_the_offer_also_turns_off_dead_discord_invites_that_knocks_wait_on() {
        let mut o = Offers::new(DISCORD_LABEL);
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(2), 0);
        let invites = [
            discord(1, InviteStatus::Expired),
            discord(2, InviteStatus::Live),
            discord(3, InviteStatus::Expired),
            invite(4, Some("Raid"), InviteStatus::Expired),
        ];
        // Knocks on the expired Discord invite 1 and on the host's own link 4.
        let knocks = [knock(1, 1), knock(2, 4)];
        assert_eq!(
            o.step(false, &invites, &knocks, 5, ROTATE),
            Step::Withdraw(vec![InviteId(1), InviteId(2)])
        );
        // Nothing left to turn off once they went.
        let after = [
            discord(1, InviteStatus::Revoked),
            discord(2, InviteStatus::Revoked),
            discord(3, InviteStatus::Expired),
            invite(4, Some("Raid"), InviteStatus::Expired),
        ];
        assert_eq!(
            o.step(false, &after, &[knock(2, 4)], 6, ROTATE),
            Step::Wait(None)
        );
    }

    #[test]
    fn a_discord_invite_the_host_turned_off_stays_off_until_the_offer_restarts() {
        let mut o = Offers::new(DISCORD_LABEL);
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 0);
        let off = [discord(1, InviteStatus::Revoked)];
        assert_eq!(o.step(true, &off, &[], 5, ROTATE), Step::Withdraw(vec![]));
        assert_eq!(
            o.step(true, &off, &[], 5_000, ROTATE),
            Step::Wait(None),
            "not even to rotate"
        );
        assert_eq!(o.step(false, &off, &[], 5_001, ROTATE), Step::Wait(None));
        assert_eq!(o.step(true, &off, &[], 5_002, ROTATE), Step::Mint);
    }

    #[test]
    fn a_discord_invite_that_expired_or_was_pruned_is_replaced() {
        let mut o = Offers::new(DISCORD_LABEL);
        assert_eq!(o.step(true, &[], &[], 0, ROTATE), Step::Mint);
        o.minted(InviteId(1), 0);
        // A computer that slept past the expiry.
        let expired = [discord(1, InviteStatus::Expired)];
        assert_eq!(o.step(true, &expired, &[], 10, ROTATE), Step::Mint);
        o.minted(InviteId(2), 10);
        assert_eq!(o.step(true, &[], &[], 20, ROTATE), Step::Mint, "pruned");
        o.minted(InviteId(3), 20);
        // A new gate may give the same id to a link the host made: that is not Discord's.
        let reused = [invite(3, Some("Raid"), InviteStatus::Live)];
        assert_eq!(
            o.step(true, &reused, &[], 30, ROTATE),
            Step::Mint,
            "not Discord's"
        );
    }
}

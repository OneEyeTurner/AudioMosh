//! Friend invites: a host, or a member of its room, asks a Discord friend whose app is open in.
//!
//! The host sends an [`Invite`] over the friend link ([`crate::friend`]) and notes the friend in
//! [`Invited`], which lets that friend in with no link and no knock. [`crate::friend::hear_invite`]
//! decides whether the friend believes it. What it believes goes into the friend's [`Inbox`], and
//! the friend joins by dialing the device the invite came from, taking the host's name from their
//! own friends list.
//!
//! A member's invite is [`crate::friend::MemberInvite`] and goes into the same [`Inbox`] with its
//! [`Via`]. It lets nobody in: the friend fetches the host's code from the member and knocks. The
//! member notes whom it invited in [`Sent`].
//!
//! A lifetime ends at its `expires_at_ms`: the thing counts while `now_ms < expires_at_ms`.

use thiserror::Error;

use crate::friend::{HostTag, Invite};
use crate::ids::PeerId;
use crate::pass::{DiscordId, VerifiedPass};

/// How long an invite stands, on both sides.
pub const INVITE_TTL_MS: u64 = 5 * 60 * 1000;
/// Invites a lobby takes from one friend in any [`INVITE_WINDOW_MS`].
pub const MAX_INVITES_PER_WINDOW: usize = 3;
/// The window of [`MAX_INVITES_PER_WINDOW`].
pub const INVITE_WINDOW_MS: u64 = 10 * 60 * 1000;
/// Friends a lobby tracks at once. One more pushes out the one heard from longest ago.
pub const MAX_SENDERS: usize = 256;
/// Friends a room, or a member, has invited at once. One more pushes out the oldest invite.
pub const MAX_INVITED: usize = 64;

/// Why a lobby ignored an invite. The sender is told nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the sender has sent too many invites")]
pub struct TooOften;

/// Whether an invite came from its room's host or from a member of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Host,
    /// `tag` names the room's host to the receiver.
    Member {
        tag: HostTag,
    },
}

/// An invite a lobby shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub from: DiscordId,
    /// The device the invite came from: a host's is the one to dial, a member's the one to fetch
    /// the code from.
    pub host: PeerId,
    pub invite: Invite,
    pub via: Via,
    pub expires_at_ms: u64,
}

/// What a lobby remembers of one friend.
#[derive(Debug, Clone)]
struct Sender {
    from: DiscordId,
    /// When each invite that still counts against the rate arrived, oldest first.
    heard: Vec<u64>,
    pending: Option<Pending>,
}

/// The invites a lobby holds, at most one from each friend.
#[derive(Debug, Clone, Default)]
pub struct Inbox {
    /// Ordered by last invite taken, the longest ago first.
    senders: Vec<Sender>,
}

impl Inbox {
    /// Takes an invite that [`crate::friend::hear_invite`] or
    /// [`crate::friend::hear_member_invite`] believed. A friend's new invite replaces their old
    /// one, of either kind, and both count against one rate. A refused one does not count.
    pub fn receive(
        &mut self,
        from: &VerifiedPass,
        invite: Invite,
        via: Via,
        now_ms: u64,
    ) -> Result<(), TooOften> {
        self.prune(now_ms);
        let (who, host) = (from.discord(), from.device());
        let mut sender = match self.senders.iter().position(|s| s.from == who) {
            Some(at) if self.senders[at].heard.len() >= MAX_INVITES_PER_WINDOW => {
                return Err(TooOften);
            }
            Some(at) => self.senders.remove(at),
            None => Sender {
                from: who,
                heard: Vec::new(),
                pending: None,
            },
        };
        sender.heard.push(now_ms);
        sender.pending = Some(Pending {
            from: who,
            host,
            invite,
            via,
            expires_at_ms: now_ms.saturating_add(INVITE_TTL_MS),
        });
        if self.senders.len() >= MAX_SENDERS {
            self.senders.remove(0);
        }
        self.senders.push(sender);
        Ok(())
    }

    /// The invites that stand at `now_ms`, the one received longest ago first.
    pub fn pending(&self, now_ms: u64) -> Vec<Pending> {
        self.senders
            .iter()
            .filter_map(|s| s.pending)
            .filter(|pending| now_ms < pending.expires_at_ms)
            .collect()
    }

    /// Removes and returns `from`'s invite, to join it.
    pub fn take(&mut self, from: DiscordId, now_ms: u64) -> Option<Pending> {
        self.prune(now_ms);
        self.senders
            .iter_mut()
            .find(|s| s.from == from)
            .and_then(|s| s.pending.take())
    }

    /// Removes `from`'s invite. Their messages still count against the rate.
    pub fn dismiss(&mut self, from: DiscordId) {
        if let Some(sender) = self.senders.iter_mut().find(|s| s.from == from) {
            sender.pending = None;
        }
    }

    /// Forgets everyone `is_friend` refuses: their invite and their rate history.
    pub fn retain(&mut self, is_friend: impl Fn(DiscordId) -> bool) {
        self.senders.retain(|s| is_friend(s.from));
    }

    /// What one answer or Now from `device` does to the invites, of either kind. `room` is the
    /// tag it named, if it is in a room, and `own` is [`HostTag::of`] `device` and this app, the
    /// tag it names when it is the host.
    pub fn heard(&mut self, device: &PeerId, room: Option<HostTag>, own: HostTag) {
        if room != Some(own) {
            self.withdraw(device);
        }
        self.withdraw_member(device, room);
    }

    /// Removes the invite `host` sent into its own room, for when that room has closed.
    pub fn withdraw(&mut self, host: &PeerId) {
        self.remove_if(|pending| pending.host == *host && pending.via == Via::Host);
    }

    /// Removes the invite the member `device` sent, unless `room`, the tag of the room it is in
    /// now, is the one it invited into.
    pub fn withdraw_member(&mut self, device: &PeerId, room: Option<HostTag>) {
        self.remove_if(|pending| {
            pending.host == *device
                && matches!(pending.via, Via::Member { tag } if room != Some(tag))
        });
    }

    fn remove_if(&mut self, gone: impl Fn(&Pending) -> bool) {
        for sender in &mut self.senders {
            sender.pending.take_if(|pending| gone(pending));
        }
    }

    fn prune(&mut self, now_ms: u64) {
        self.senders.retain_mut(|sender| {
            sender
                .heard
                .retain(|at| now_ms < at.saturating_add(INVITE_WINDOW_MS));
            sender
                .pending
                .take_if(|pending| now_ms >= pending.expires_at_ms);
            !sender.heard.is_empty() || sender.pending.is_some()
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Guest {
    friend: DiscordId,
    expires_at_ms: u64,
}

/// The friends a room has invited. It lives and dies with the room.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Invited {
    /// Ordered by last invite, the longest ago first.
    guests: Vec<Guest>,
}

impl Invited {
    /// Invites `friend`, or renews their invite.
    pub fn invite(&mut self, friend: DiscordId, now_ms: u64) {
        self.guests
            .retain(|g| g.friend != friend && now_ms < g.expires_at_ms);
        if self.guests.len() >= MAX_INVITED {
            self.guests.remove(0);
        }
        self.guests.push(Guest {
            friend,
            expires_at_ms: now_ms.saturating_add(INVITE_TTL_MS),
        });
    }

    /// Whether the gate lets `friend` in with no link and no knock.
    pub fn admits(&self, friend: DiscordId, now_ms: u64) -> bool {
        self.since(friend, now_ms).is_some()
    }

    /// When the host sent `friend` the invite that stands at `now_ms`.
    pub fn since(&self, friend: DiscordId, now_ms: u64) -> Option<u64> {
        self.guests
            .iter()
            .find(|g| g.friend == friend && now_ms < g.expires_at_ms)
            .map(|g| g.expires_at_ms - INVITE_TTL_MS)
    }

    /// Forgets the invites of everyone `keep` refuses: they are in, the host turned them away
    /// since, or the invite never reached them.
    pub fn retain(&mut self, keep: impl Fn(DiscordId) -> bool) {
        self.guests.retain(|g| keep(g.friend));
    }

    /// The friends invited and not yet in, the one invited longest ago first.
    pub fn pending(&self, now_ms: u64) -> Vec<DiscordId> {
        self.guests
            .iter()
            .filter(|g| now_ms < g.expires_at_ms)
            .map(|g| g.friend)
            .collect()
    }
}

/// The friends a member has invited, to show it whom it asked. It admits nobody: the host's gate
/// does not know of a member's invite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sent(Invited);

impl Sent {
    /// Notes an invite to `friend`, or restarts its time.
    pub fn note(&mut self, friend: DiscordId, now_ms: u64) {
        self.0.invite(friend, now_ms);
    }

    /// The friends whose invite stands, the one invited longest ago first.
    pub fn standing(&self, now_ms: u64) -> Vec<DiscordId> {
        self.0.pending(now_ms)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;
    use crate::pass::{KeyId, PASS_LIFETIME_MS, Pass, ServiceKey};

    const NOW: u64 = 1_800_000_000_000;
    const INVITE: Invite = Invite {
        headcount: 2,
        capacity: 8,
    };

    fn device(seed: u8) -> PeerId {
        PeerId(
            SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
        )
    }

    /// A checked pass, signed and verified as a real one is.
    fn verified(discord: u64, device: PeerId) -> VerifiedPass {
        let service = SigningKey::from_bytes(&[7; 32]);
        let pass = Pass::sign_with(
            KeyId(1),
            discord,
            device,
            NOW,
            NOW + PASS_LIFETIME_MS,
            |m| service.sign(m).to_bytes(),
        )
        .unwrap();
        let pinned = ServiceKey {
            id: KeyId(1),
            public: service.verifying_key().to_bytes(),
        };
        pass.verify(&[pinned], &device, NOW).unwrap()
    }

    /// The pass of friend number `n`, on device number `n`.
    fn friend(n: u8) -> VerifiedPass {
        verified(u64::from(n), device(n))
    }

    fn id(n: u64) -> DiscordId {
        verified(n, device(1)).discord()
    }

    fn senders(inbox: &Inbox, now: u64) -> Vec<DiscordId> {
        inbox.pending(now).iter().map(|p| p.from).collect()
    }

    #[test]
    fn a_friends_invite_is_pending() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        inbox.receive(&pass, INVITE, Via::Host, NOW).unwrap();
        assert_eq!(
            inbox.pending(NOW),
            [Pending {
                from: pass.discord(),
                host: device(1),
                invite: INVITE,
                via: Via::Host,
                expires_at_ms: NOW + INVITE_TTL_MS,
            }]
        );
    }

    #[test]
    fn a_new_invite_replaces_the_old_one_and_goes_last() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        inbox.receive(&one, INVITE, Via::Host, NOW).unwrap();
        inbox.receive(&two, INVITE, Via::Host, NOW + 1).unwrap();
        assert_eq!(senders(&inbox, NOW + 1), [one.discord(), two.discord()]);

        let fuller = Invite {
            headcount: 3,
            ..INVITE
        };
        inbox.receive(&one, fuller, Via::Host, NOW + 2).unwrap();
        assert_eq!(senders(&inbox, NOW + 2), [two.discord(), one.discord()]);
        let renewed = inbox.pending(NOW + 2)[1];
        assert_eq!(renewed.invite, fuller);
        assert_eq!(renewed.expires_at_ms, NOW + 2 + INVITE_TTL_MS);
    }

    #[test]
    fn an_invite_ends_at_its_expiry() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        inbox.receive(&pass, INVITE, Via::Host, NOW).unwrap();
        let end = NOW + INVITE_TTL_MS;
        assert_eq!(inbox.pending(end - 1).len(), 1);
        assert_eq!(inbox.pending(end), []);
        assert_eq!(inbox.take(pass.discord(), end), None);
    }

    #[test]
    fn take_gives_the_invite_once() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        inbox.receive(&pass, INVITE, Via::Host, NOW).unwrap();
        let end = NOW + INVITE_TTL_MS;
        let taken = inbox.take(pass.discord(), end - 1).unwrap();
        assert_eq!(taken.host, device(1));
        assert_eq!(inbox.take(pass.discord(), end - 1), None);
        assert_eq!(inbox.pending(NOW), []);
    }

    #[test]
    fn dismiss_removes_one_invite_and_keeps_the_rate() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        inbox.receive(&two, INVITE, Via::Host, NOW).unwrap();
        for _ in 0..MAX_INVITES_PER_WINDOW {
            inbox.receive(&one, INVITE, Via::Host, NOW).unwrap();
            inbox.dismiss(one.discord());
        }
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
        assert_eq!(inbox.receive(&one, INVITE, Via::Host, NOW), Err(TooOften));
    }

    #[test]
    fn retain_drops_the_invite_and_the_history_of_an_unfriended_sender() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        for _ in 0..MAX_INVITES_PER_WINDOW {
            inbox.receive(&one, INVITE, Via::Host, NOW).unwrap();
        }
        inbox.receive(&two, INVITE, Via::Host, NOW).unwrap();

        inbox.retain(|who| who != one.discord());
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
        assert_eq!(inbox.take(one.discord(), NOW), None);
        // Friends again, they start with a clean slate.
        assert_eq!(inbox.receive(&one, INVITE, Via::Host, NOW), Ok(()));
    }

    #[test]
    fn withdraw_removes_the_invites_into_one_room() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        inbox.receive(&one, INVITE, Via::Host, NOW).unwrap();
        inbox.receive(&two, INVITE, Via::Host, NOW).unwrap();
        inbox.withdraw(&device(1));
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
    }

    const TAG: HostTag = HostTag([2; 32]);
    const MEMBER: Via = Via::Member { tag: TAG };

    #[test]
    fn a_friend_holds_one_invite_of_either_kind_and_both_share_the_rate() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        for via in [Via::Host, MEMBER, Via::Host] {
            inbox.receive(&pass, INVITE, via, NOW).unwrap();
            let held: Vec<_> = inbox.pending(NOW).iter().map(|p| p.via).collect();
            assert_eq!(held, [via]);
        }
        assert_eq!(inbox.receive(&pass, INVITE, MEMBER, NOW), Err(TooOften));
        assert_eq!(inbox.pending(NOW)[0].via, Via::Host);
    }

    #[test]
    fn an_answer_ends_an_invite_unless_it_names_the_room_invited_into() {
        let own = HostTag([1; 32]);
        for (via, room, stands) in [
            (Via::Host, Some(own), true),
            (Via::Host, Some(TAG), false),
            (Via::Host, None, false),
            (MEMBER, Some(TAG), true),
            (MEMBER, Some(own), false),
            (MEMBER, None, false),
        ] {
            let mut inbox = Inbox::default();
            let (one, two) = (friend(1), friend(2));
            inbox.receive(&one, INVITE, via, NOW).unwrap();
            inbox.receive(&two, INVITE, via, NOW).unwrap();
            inbox.heard(&device(1), room, own);
            let left = match stands {
                true => vec![one.discord(), two.discord()],
                false => vec![two.discord()],
            };
            assert_eq!(senders(&inbox, NOW), left, "{via:?} {room:?}");
        }
    }

    #[test]
    fn each_withdraw_leaves_the_other_kind_alone() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        inbox.receive(&one, INVITE, MEMBER, NOW).unwrap();
        inbox.receive(&two, INVITE, Via::Host, NOW).unwrap();
        inbox.withdraw(&device(1));
        inbox.withdraw_member(&device(2), None);
        inbox.withdraw_member(&device(1), Some(TAG));
        assert_eq!(senders(&inbox, NOW), [one.discord(), two.discord()]);
        inbox.withdraw_member(&device(1), None);
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
    }

    #[test]
    fn a_sent_invite_stands_until_its_expiry_and_sending_again_restarts_it() {
        let mut sent = Sent::default();
        sent.note(id(1), NOW);
        sent.note(id(2), NOW + 1);
        assert_eq!(sent.standing(NOW + INVITE_TTL_MS - 1), [id(1), id(2)]);
        assert_eq!(sent.standing(NOW + INVITE_TTL_MS), [id(2)]);

        sent.note(id(1), NOW + 10);
        assert_eq!(sent.standing(NOW + 10), [id(2), id(1)]);
        assert_eq!(sent.standing(NOW + INVITE_TTL_MS + 9), [id(1)]);
        assert_eq!(sent.standing(NOW + INVITE_TTL_MS + 10), []);

        sent.clear();
        assert_eq!(sent.standing(NOW + 10), []);
    }

    #[test]
    fn a_full_sent_list_forgets_the_oldest_invite() {
        let mut sent = Sent::default();
        for n in 0..=MAX_INVITED as u64 {
            sent.note(id(n), NOW);
        }
        let kept: Vec<_> = (1..=MAX_INVITED as u64).map(id).collect();
        assert_eq!(sent.standing(NOW), kept);
    }

    #[test]
    fn drops_the_fourth_invite_until_the_window_has_passed() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        for at in [0, 1, 2] {
            inbox.receive(&pass, INVITE, Via::Host, NOW + at).unwrap();
        }
        let end = NOW + INVITE_WINDOW_MS;
        for at in [NOW + 3, end - 1] {
            assert_eq!(inbox.receive(&pass, INVITE, Via::Host, at), Err(TooOften));
        }
        assert_eq!(
            inbox.receive(&friend(2), INVITE, Via::Host, end - 1),
            Ok(())
        );
        // The first invite has left the window, and the refused ones never entered it.
        assert_eq!(inbox.receive(&pass, INVITE, Via::Host, end), Ok(()));
        assert_eq!(inbox.receive(&pass, INVITE, Via::Host, end), Err(TooOften));
    }

    #[test]
    fn a_full_inbox_forgets_the_friend_heard_longest_ago() {
        let mut inbox = Inbox::default();
        let passes: Vec<_> = (0..=MAX_SENDERS as u64)
            .map(|n| verified(n, device(1)))
            .collect();
        for (at, pass) in passes.iter().enumerate() {
            inbox
                .receive(pass, INVITE, Via::Host, NOW + at as u64)
                .unwrap();
        }
        let expected: Vec<_> = passes[1..].iter().map(VerifiedPass::discord).collect();
        assert_eq!(senders(&inbox, NOW + MAX_SENDERS as u64), expected);
    }

    #[test]
    fn admits_only_the_invited_friend_until_expiry() {
        let mut invited = Invited::default();
        invited.invite(id(1), NOW);
        let end = NOW + INVITE_TTL_MS;
        assert!(invited.admits(id(1), end - 1));
        assert!(!invited.admits(id(2), NOW));
        assert!(!invited.admits(id(1), end));
        assert_eq!(invited.pending(end - 1), [id(1)]);
        assert_eq!(invited.pending(end), []);
    }

    #[test]
    fn inviting_again_renews_without_a_second_entry() {
        let mut invited = Invited::default();
        invited.invite(id(1), NOW);
        invited.invite(id(1), NOW);
        assert_eq!(invited.pending(NOW), [id(1)]);

        invited.invite(id(1), NOW + 10);
        assert_eq!(invited.pending(NOW + 10), [id(1)]);
        assert!(invited.admits(id(1), NOW + INVITE_TTL_MS + 9));
    }

    #[test]
    fn a_forgotten_friend_is_no_longer_admitted() {
        let mut invited = Invited::default();
        invited.invite(id(1), NOW);
        invited.invite(id(2), NOW);
        invited.retain(|friend| friend != id(1));
        assert!(!invited.admits(id(1), NOW));
        assert_eq!(invited.pending(NOW), [id(2)]);
    }

    #[test]
    fn a_full_room_list_forgets_the_oldest_invite() {
        let mut invited = Invited::default();
        let last = MAX_INVITED as u64;
        for n in 0..last {
            invited.invite(id(n), NOW);
        }
        // Renewed, so friend 1 is now the oldest.
        invited.invite(id(0), NOW);
        invited.invite(id(last), NOW);
        assert_eq!(invited.pending(NOW).len(), MAX_INVITED);
        assert!(invited.admits(id(0), NOW));
        assert!(!invited.admits(id(1), NOW));
        assert!(invited.admits(id(last), NOW));
    }
}

//! Friend invites: a host asks a Discord friend whose app is open into the room.
//!
//! The host sends a [`FriendInvite`] to the friend's lobby and notes the friend in [`Invited`],
//! which lets that friend in with no link and no knock. The friend's [`Inbox`] believes an invite
//! only from a friend whose [`VerifiedPass`] names the connection's own device key, and the friend
//! joins by dialing that key.
//!
//! An invite is [`MSG_LEN`] bytes, `[version, count, cap]`: the members in the room and the most
//! it takes. It carries no host id, name or secret. The friend dials the connection's device key
//! and takes the name from their own friends list.
//!
//! A lifetime ends at its `expires_at_ms`: the thing counts while `now_ms < expires_at_ms`.

use thiserror::Error;

use crate::ids::PeerId;
use crate::pass::{DiscordId, VerifiedPass};
use crate::wire::MAX_MEMBERS;

/// The exact length of an encoded invite.
pub const MSG_LEN: usize = 3;
const VERSION: u8 = 1;

/// How long an invite stands, on both sides.
pub const INVITE_TTL_MS: u64 = 5 * 60 * 1000;
/// Messages a lobby reads from one friend in any [`INVITE_WINDOW_MS`], well formed or not.
pub const MAX_INVITES_PER_WINDOW: usize = 3;
/// The window of [`MAX_INVITES_PER_WINDOW`].
pub const INVITE_WINDOW_MS: u64 = 10 * 60 * 1000;
/// Friends a lobby tracks at once. One more pushes out the one heard from longest ago.
pub const MAX_SENDERS: usize = 256;
/// Friends a room has invited at once. One more pushes out the oldest invite.
pub const MAX_INVITED: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InviteMsgError {
    #[error("an invite is {MSG_LEN} bytes, got {0}")]
    Length(usize),
    #[error("unknown invite version {0}")]
    Version(u8),
    #[error("a room takes 1 to {MAX_MEMBERS} members, not {0}")]
    Cap(u8),
    #[error("a room for {cap} cannot hold {count} members")]
    Count { count: u8, cap: u8 },
}

/// The whole message a host sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FriendInvite {
    /// Members in the room, the host among them.
    pub count: u8,
    /// The most members the room takes.
    pub cap: u8,
}

impl FriendInvite {
    pub fn parse(bytes: &[u8]) -> Result<Self, InviteMsgError> {
        let &[version, count, cap] = bytes else {
            return Err(InviteMsgError::Length(bytes.len()));
        };
        if version != VERSION {
            return Err(InviteMsgError::Version(version));
        }
        if cap == 0 || usize::from(cap) > MAX_MEMBERS {
            return Err(InviteMsgError::Cap(cap));
        }
        if count == 0 || count > cap {
            return Err(InviteMsgError::Count { count, cap });
        }
        Ok(Self { count, cap })
    }

    pub fn to_bytes(self) -> [u8; MSG_LEN] {
        [VERSION, self.count, self.cap]
    }
}

/// Why a lobby ignored a message. The sender is told nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Dropped {
    #[error("the sender showed no pass")]
    NoPass,
    #[error("the sender's pass belongs to another device")]
    WrongDevice,
    #[error("the sender is not a friend")]
    NotFriend,
    #[error("the sender has sent too many invites")]
    TooOften,
    #[error("the message is not an invite")]
    Malformed,
}

/// An invite a lobby shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub from: DiscordId,
    /// The device to dial.
    pub host: PeerId,
    pub count: u8,
    pub cap: u8,
    pub expires_at_ms: u64,
}

/// What a lobby remembers of one friend.
#[derive(Debug, Clone)]
struct Sender {
    from: DiscordId,
    /// When each message that still counts against the rate arrived, oldest first.
    heard: Vec<u64>,
    invite: Option<Pending>,
}

/// The invites a lobby holds, at most one from each friend.
#[derive(Debug, Clone, Default)]
pub struct Inbox {
    /// Ordered by last message, the longest ago first.
    senders: Vec<Sender>,
}

impl Inbox {
    /// Takes a message from the device `device`, the connection's own key. A friend's new invite
    /// replaces their old one. A message refused as [`Dropped::TooOften`] does not count against
    /// the rate, and a [`Dropped::Malformed`] one does.
    pub fn receive(
        &mut self,
        pass: Option<&VerifiedPass>,
        device: PeerId,
        is_friend: impl Fn(DiscordId) -> bool,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<(), Dropped> {
        self.prune(now_ms);
        let pass = pass.ok_or(Dropped::NoPass)?;
        if pass.device() != device {
            return Err(Dropped::WrongDevice);
        }
        let from = pass.discord();
        if !is_friend(from) {
            return Err(Dropped::NotFriend);
        }
        let mut sender = match self.senders.iter().position(|s| s.from == from) {
            Some(at) if self.senders[at].heard.len() >= MAX_INVITES_PER_WINDOW => {
                return Err(Dropped::TooOften);
            }
            Some(at) => self.senders.remove(at),
            None => Sender {
                from,
                heard: Vec::new(),
                invite: None,
            },
        };
        sender.heard.push(now_ms);
        let parsed = FriendInvite::parse(bytes);
        if let Ok(FriendInvite { count, cap }) = parsed {
            sender.invite = Some(Pending {
                from,
                host: device,
                count,
                cap,
                expires_at_ms: now_ms.saturating_add(INVITE_TTL_MS),
            });
        }
        if self.senders.len() >= MAX_SENDERS {
            self.senders.remove(0);
        }
        self.senders.push(sender);
        parsed.map(drop).map_err(|_| Dropped::Malformed)
    }

    /// The invites that stand at `now_ms`, the one received longest ago first.
    pub fn pending(&self, now_ms: u64) -> Vec<Pending> {
        let mut pending: Vec<_> = self
            .senders
            .iter()
            .filter_map(|s| s.invite)
            .filter(|invite| now_ms < invite.expires_at_ms)
            .collect();
        // A malformed message moves its sender back without renewing the invite.
        pending.sort_by_key(|invite| invite.expires_at_ms);
        pending
    }

    /// Removes and returns `from`'s invite, to join it.
    pub fn take(&mut self, from: DiscordId, now_ms: u64) -> Option<Pending> {
        self.prune(now_ms);
        self.senders
            .iter_mut()
            .find(|s| s.from == from)
            .and_then(|s| s.invite.take())
    }

    /// Removes `from`'s invite. Their messages still count against the rate.
    pub fn dismiss(&mut self, from: DiscordId) {
        if let Some(sender) = self.senders.iter_mut().find(|s| s.from == from) {
            sender.invite = None;
        }
    }

    /// Removes the invites into `host`'s room, for when that room has closed.
    pub fn withdraw(&mut self, host: &PeerId) {
        for sender in &mut self.senders {
            sender.invite.take_if(|invite| invite.host == *host);
        }
    }

    fn prune(&mut self, now_ms: u64) {
        self.senders.retain_mut(|sender| {
            sender
                .heard
                .retain(|at| now_ms < at.saturating_add(INVITE_WINDOW_MS));
            sender
                .invite
                .take_if(|invite| now_ms >= invite.expires_at_ms);
            !sender.heard.is_empty() || sender.invite.is_some()
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct Guest {
    friend: DiscordId,
    expires_at_ms: u64,
}

/// The friends a room has invited. It lives and dies with the room.
#[derive(Debug, Clone, Default)]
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
        self.guests
            .iter()
            .any(|g| g.friend == friend && now_ms < g.expires_at_ms)
    }

    /// Forgets `friend`'s invite, now that they are in.
    pub fn joined(&mut self, friend: DiscordId) {
        self.guests.retain(|g| g.friend != friend);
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

#[cfg(test)]
mod tests {
    use ed25519_dalek::SigningKey;

    use super::*;
    use crate::pass::test_pass;

    const NOW: u64 = 1_800_000_000_000;
    const INVITE: [u8; MSG_LEN] = [1, 2, 8];

    fn device(seed: u8) -> PeerId {
        PeerId(
            SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
        )
    }

    /// The pass of friend number `n`, on device number `n`.
    fn friend(n: u8) -> VerifiedPass {
        test_pass(u64::from(n), device(n))
    }

    fn id(n: u64) -> DiscordId {
        test_pass(n, device(1)).discord()
    }

    fn send(inbox: &mut Inbox, from: &VerifiedPass, bytes: &[u8], now: u64) -> Result<(), Dropped> {
        inbox.receive(Some(from), from.device(), |_| true, bytes, now)
    }

    fn senders(inbox: &Inbox, now: u64) -> Vec<DiscordId> {
        inbox.pending(now).iter().map(|p| p.from).collect()
    }

    #[test]
    fn an_invite_reads_back_from_its_bytes() {
        let full = MAX_MEMBERS as u8;
        for (count, cap) in [(1, 1), (2, 8), (full, full)] {
            let invite = FriendInvite { count, cap };
            assert_eq!(invite.to_bytes(), [1, count, cap]);
            assert_eq!(FriendInvite::parse(&invite.to_bytes()), Ok(invite));
        }
    }

    #[test]
    fn refuses_another_length() {
        for bytes in [&[][..], &[1, 2], &[1, 2, 8, 0]] {
            assert_eq!(
                FriendInvite::parse(bytes),
                Err(InviteMsgError::Length(bytes.len()))
            );
        }
    }

    #[test]
    fn refuses_another_version() {
        for version in [0, 2] {
            assert_eq!(
                FriendInvite::parse(&[version, 2, 8]),
                Err(InviteMsgError::Version(version))
            );
        }
    }

    #[test]
    fn refuses_a_cap_no_room_has() {
        for cap in [0, MAX_MEMBERS as u8 + 1] {
            assert_eq!(
                FriendInvite::parse(&[1, 1, cap]),
                Err(InviteMsgError::Cap(cap))
            );
        }
    }

    #[test]
    fn refuses_a_count_the_room_cannot_hold() {
        for count in [0, 9] {
            assert_eq!(
                FriendInvite::parse(&[1, count, 8]),
                Err(InviteMsgError::Count { count, cap: 8 })
            );
        }
    }

    #[test]
    fn a_friends_invite_is_pending() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        send(&mut inbox, &pass, &INVITE, NOW).unwrap();
        assert_eq!(
            inbox.pending(NOW),
            [Pending {
                from: pass.discord(),
                host: device(1),
                count: 2,
                cap: 8,
                expires_at_ms: NOW + INVITE_TTL_MS,
            }]
        );
    }

    #[test]
    fn a_new_invite_replaces_the_old_one_and_goes_last() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        send(&mut inbox, &one, &INVITE, NOW).unwrap();
        send(&mut inbox, &two, &INVITE, NOW + 1).unwrap();
        assert_eq!(senders(&inbox, NOW + 1), [one.discord(), two.discord()]);

        send(&mut inbox, &one, &[1, 3, 8], NOW + 2).unwrap();
        assert_eq!(senders(&inbox, NOW + 2), [two.discord(), one.discord()]);
        let renewed = inbox.pending(NOW + 2)[1];
        assert_eq!(renewed.count, 3);
        assert_eq!(renewed.expires_at_ms, NOW + 2 + INVITE_TTL_MS);
    }

    #[test]
    fn a_malformed_message_leaves_the_invite_and_the_order() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        send(&mut inbox, &one, &INVITE, NOW).unwrap();
        send(&mut inbox, &two, &INVITE, NOW + 1).unwrap();
        let before = inbox.pending(NOW + 2);
        assert_eq!(
            send(&mut inbox, &one, b"junk", NOW + 2),
            Err(Dropped::Malformed)
        );
        assert_eq!(inbox.pending(NOW + 2), before);
    }

    #[test]
    fn an_invite_ends_at_its_expiry() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        send(&mut inbox, &pass, &INVITE, NOW).unwrap();
        let end = NOW + INVITE_TTL_MS;
        assert_eq!(inbox.pending(end - 1).len(), 1);
        assert_eq!(inbox.pending(end), []);
        assert_eq!(inbox.take(pass.discord(), end), None);
    }

    #[test]
    fn take_gives_the_invite_once() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        send(&mut inbox, &pass, &INVITE, NOW).unwrap();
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
        send(&mut inbox, &two, &INVITE, NOW).unwrap();
        for _ in 0..MAX_INVITES_PER_WINDOW {
            send(&mut inbox, &one, &INVITE, NOW).unwrap();
            inbox.dismiss(one.discord());
        }
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
        assert_eq!(send(&mut inbox, &one, &INVITE, NOW), Err(Dropped::TooOften));
    }

    #[test]
    fn withdraw_removes_the_invites_into_one_room() {
        let mut inbox = Inbox::default();
        let (one, two) = (friend(1), friend(2));
        send(&mut inbox, &one, &INVITE, NOW).unwrap();
        send(&mut inbox, &two, &INVITE, NOW).unwrap();
        inbox.withdraw(&device(1));
        assert_eq!(senders(&inbox, NOW), [two.discord()]);
    }

    #[test]
    fn drops_a_sender_with_no_pass() {
        let mut inbox = Inbox::default();
        assert_eq!(
            inbox.receive(None, device(1), |_| true, &INVITE, NOW),
            Err(Dropped::NoPass)
        );
        assert_eq!(inbox.pending(NOW), []);
    }

    #[test]
    fn drops_a_pass_for_another_device() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        assert_eq!(
            inbox.receive(Some(&pass), device(2), |_| true, &INVITE, NOW),
            Err(Dropped::WrongDevice)
        );
        assert_eq!(inbox.pending(NOW), []);
    }

    #[test]
    fn drops_a_stranger() {
        let mut inbox = Inbox::default();
        let (known, stranger) = (friend(1), friend(2));
        let is_friend = |who| who == known.discord();
        assert_eq!(
            inbox.receive(Some(&stranger), device(2), is_friend, &INVITE, NOW),
            Err(Dropped::NotFriend)
        );
        assert_eq!(inbox.pending(NOW), []);
    }

    #[test]
    fn drops_the_fourth_message_until_the_window_has_passed() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        for at in [0, 1, 2] {
            send(&mut inbox, &pass, &INVITE, NOW + at).unwrap();
        }
        let end = NOW + INVITE_WINDOW_MS;
        for at in [NOW + 3, end - 1] {
            assert_eq!(send(&mut inbox, &pass, &INVITE, at), Err(Dropped::TooOften));
        }
        assert_eq!(send(&mut inbox, &friend(2), &INVITE, end - 1), Ok(()));
        // The first message has left the window, and the refused ones never entered it.
        assert_eq!(send(&mut inbox, &pass, &INVITE, end), Ok(()));
        assert_eq!(
            send(&mut inbox, &pass, &INVITE, end),
            Err(Dropped::TooOften)
        );
    }

    #[test]
    fn garbage_counts_against_the_sender() {
        let mut inbox = Inbox::default();
        let pass = friend(1);
        for _ in 0..MAX_INVITES_PER_WINDOW {
            assert_eq!(send(&mut inbox, &pass, &[9], NOW), Err(Dropped::Malformed));
        }
        assert_eq!(
            send(&mut inbox, &pass, &INVITE, NOW),
            Err(Dropped::TooOften)
        );
        assert_eq!(send(&mut inbox, &pass, &[9], NOW), Err(Dropped::TooOften));
    }

    #[test]
    fn a_full_inbox_forgets_the_friend_heard_longest_ago() {
        let mut inbox = Inbox::default();
        let passes: Vec<_> = (0..=MAX_SENDERS as u64)
            .map(|n| test_pass(n, device(1)))
            .collect();
        for (at, pass) in passes.iter().enumerate() {
            send(&mut inbox, pass, &INVITE, NOW + at as u64).unwrap();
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
    fn a_friend_who_joined_is_forgotten() {
        let mut invited = Invited::default();
        invited.invite(id(1), NOW);
        invited.invite(id(2), NOW);
        invited.joined(id(1));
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

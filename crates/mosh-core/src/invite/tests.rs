use super::*;
use crate::friend_invite::INVITE_TTL_MS;
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, contextualize_config};

const T0: u64 = 1_800_000_000_000;
const HOUR: u64 = 3_600_000;

/// "Friends can walk in" on with this list, and the door shut without one.
fn walk_in(friends: Option<Vec<u64>>) -> FriendsDoor {
    friends.map_or(FriendsDoor::Shut, FriendsDoor::WalkIn)
}

fn tok(n: u8) -> InviteToken {
    InviteToken([n; 16])
}
fn peer(n: u8) -> PeerId {
    PeerId([n; 32])
}
fn policy(ttl_ms: Option<u64>, max_uses: Option<u16>, approval: bool) -> InvitePolicy {
    InvitePolicy {
        ttl_ms,
        max_uses,
        approval,
        always_ask: false,
        shared_knocks: false,
    }
}
fn open_for(ttl: u64) -> InvitePolicy {
    policy(Some(ttl), None, false)
}
const ASK: InvitePolicy = InvitePolicy {
    ttl_ms: None,
    max_uses: None,
    approval: true,
    always_ask: false,
    shared_knocks: false,
};
fn make(g: &mut Gate, t: u8, p: InvitePolicy) -> InviteId {
    g.create(tok(t), p, None, T0).unwrap()
}
fn status(g: &Gate, id: InviteId, now: u64) -> InviteStatus {
    g.invites(now).iter().find(|i| i.id == id).unwrap().status
}
fn ids(knocks: &[Knock]) -> Vec<KnockId> {
    knocks.iter().map(|k| k.id).collect()
}

#[test]
fn a_token_compares_in_full_and_never_prints() {
    assert!(tok(7).ct_eq(&InviteToken([7; 16])));
    for i in 0..16 {
        let mut other = [7; 16];
        other[i] ^= 1;
        assert!(!tok(7).ct_eq(&InviteToken(other)));
    }
    assert_eq!(format!("{:?}", tok(7)), "InviteToken(..)");
}

#[test]
fn a_fingerprint_is_the_keys_first_64_bits() {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&[0x3f, 0xa2, 0xc1, 0xd0, 0x9b, 0x7e, 0x44, 0xa1]);
    assert_eq!(fingerprint(&PeerId(key)), "3fa2 c1d0 9b7e 44a1");
}

#[test]
fn an_invite_admits_until_its_expiry_and_not_at_it() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, open_for(HOUR));
    assert_eq!(g.enter(&tok(1), peer(1), None, &[], T0), Ok(Door::Join(id)));
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + HOUR - 1),
        Ok(Door::Join(id))
    );
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + HOUR),
        Err(Refusal::Expired)
    );
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + 30 * HOUR),
        Err(Refusal::Expired)
    );
    assert_eq!(status(&g, id, T0 + HOUR), InviteStatus::Expired);
    assert_eq!(g.invites(T0)[0].expires_ms, Some(T0 + HOUR));
}

#[test]
fn a_clock_stepped_back_does_not_revive_an_invite() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, open_for(HOUR));
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + HOUR),
        Err(Refusal::Expired)
    );
    // An NTP correction or a manual change puts the clock back two hours.
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 - HOUR),
        Err(Refusal::Expired)
    );
    assert_eq!(status(&g, id, T0), InviteStatus::Expired);
    // An invite made after the step starts at the highest time seen.
    let later = g.create(tok(2), open_for(HOUR), None, T0 - HOUR).unwrap();
    assert_eq!(g.invites(0)[1].created_ms, T0 + HOUR);
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], T0),
        Ok(Door::Join(later))
    );
}

#[test]
fn a_clock_stepped_back_does_not_shorten_a_denial_or_lengthen_a_knock() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    let (k, _) = g.knock(peer(1), "eve".into(), id, T0).unwrap();
    g.deny(k, T0).unwrap();
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 - HOUR),
        Err(Refusal::NotAdmitted)
    );
    let (k2, _) = g.knock(peer(2), "bo".into(), id, T0 + 1000).unwrap();
    assert!(
        g.tick(T0 + 1000 + KNOCK_TIMEOUT_MS)
            .iter()
            .any(|k| k.id == k2)
    );
    let (k3, _) = g.knock(peer(3), "cy".into(), id, T0).unwrap();
    assert_eq!(
        g.knocks()[0].deadline_ms,
        T0 + 1000 + 2 * KNOCK_TIMEOUT_MS,
        "a knock's deadline counts from the highest time seen"
    );
    assert_eq!(g.knocks()[0].id, k3);
}

#[test]
fn an_invite_without_expiry_lasts_as_long_as_the_room() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, InvitePolicy::OPEN);
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], u64::MAX),
        Ok(Door::Join(id))
    );
    assert_eq!(g.invites(T0)[0].expires_ms, None);
}

#[test]
fn an_unknown_or_tampered_token_gets_nothing() {
    let mut g = Gate::default();
    make(&mut g, 1, InvitePolicy::OPEN);
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], T0),
        Err(Refusal::Unknown)
    );
    for byte in 0..16 {
        for bit in 0..8 {
            let mut t = tok(1);
            t.0[byte] ^= 1 << bit;
            assert_eq!(g.enter(&t, peer(1), None, &[], T0), Err(Refusal::Unknown));
            assert_eq!(
                g.door_list(&[]).check(&t, &peer(1), None, T0),
                Err(Refusal::Unknown)
            );
        }
    }
    assert_eq!(
        Gate::default().enter(&tok(1), peer(1), None, &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn revoking_one_invite_leaves_the_others() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, InvitePolicy::OPEN);
    let b = make(&mut g, 2, InvitePolicy::OPEN);
    assert!(g.revoke(a, &[]).is_empty());
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Err(Refusal::Revoked)
    );
    assert_eq!(g.enter(&tok(2), peer(1), None, &[], T0), Ok(Door::Join(b)));
    assert_eq!(status(&g, a, T0), InviteStatus::Revoked);
    // Revoking again, or an id that never existed, changes nothing.
    assert!(g.revoke(a, &[]).is_empty());
    assert!(g.revoke(InviteId(99), &[]).is_empty());
    assert_eq!(g.enter(&tok(2), peer(1), None, &[], T0), Ok(Door::Join(b)));
}

#[test]
fn revoking_all_stops_every_invite_and_drops_every_knock() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, ASK);
    let b = make(&mut g, 2, ASK);
    g.knock(peer(1), "ann".into(), a, T0).unwrap();
    g.knock(peer(2), "bo".into(), b, T0).unwrap();
    assert_eq!(g.revoke_all(&[]).len(), 2);
    assert!(g.knocks().is_empty());
    for t in [tok(1), tok(2)] {
        assert_eq!(g.enter(&t, peer(3), None, &[], T0), Err(Refusal::Revoked));
    }
}

#[test]
fn revoking_drops_only_that_invites_knocks() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, ASK);
    let b = make(&mut g, 2, ASK);
    let (ka, _) = g.knock(peer(1), "ann".into(), a, T0).unwrap();
    let (kb, _) = g.knock(peer(2), "bo".into(), b, T0).unwrap();
    assert_eq!(ids(&g.revoke(a, &[])), [ka]);
    assert_eq!(ids(g.knocks()), [kb]);
}

#[test]
fn revoking_forgets_the_devices_it_admitted_that_are_not_in_the_room() {
    let mut g = Gate::default();
    let leaked = make(&mut g, 1, InvitePolicy::OPEN);
    let other = make(&mut g, 2, InvitePolicy::OPEN);
    // A friend in the room, a stranger who joined and left, and a device from another link.
    g.joined(peer(1), Some(leaked), None);
    g.joined(peer(2), Some(leaked), None);
    g.joined(peer(3), Some(other), None);
    g.revoke(leaked, &[peer(1), peer(3)]);
    assert!(g.is_admitted(&peer(1)), "a member stays admitted");
    assert!(!g.is_admitted(&peer(2)), "a device that left is forgotten");
    assert!(g.is_admitted(&peer(3)), "another invite's device stays");
    let members = [peer(1), peer(3)];
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &members, T0),
        Ok(Door::Rejoin)
    );
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &members, T0),
        Err(Refusal::Revoked)
    );
    assert_eq!(
        g.enter(&tok(9), peer(2), None, &members, T0),
        Err(Refusal::Unknown)
    );
    // The friend came in without the host's say, so once it leaves, its turned-off link is
    // the end of it.
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Err(Refusal::Revoked)
    );
    assert_eq!(
        g.door_list(&members).check(&tok(9), &peer(2), None, T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_retired_invite_admits_no_one_new_but_keeps_its_vouched_devices_and_knocks() {
    let mut g = Gate::default();
    let old = make(&mut g, 1, policy(Some(HOUR), None, true));
    // A friend the host let in, who has left, and a stranger still waiting.
    let (k, _) = g.knock(peer(1), "ann".into(), old, T0).unwrap();
    g.admit(k).unwrap();
    g.joined(peer(1), Some(old), None);
    let (waiting, _) = g.knock(peer(2), "bo".into(), old, T0).unwrap();
    let now = T0 + 60_000;
    assert!(g.retire(old, now));
    assert!(!g.retire(InviteId(99), now));
    assert_eq!(status(&g, old, now), InviteStatus::Expired);
    assert_eq!(g.invites(now)[0].expires_ms, Some(now));
    assert_eq!(
        g.enter(&tok(1), peer(3), None, &[], now),
        Err(Refusal::Expired)
    );
    assert_eq!(
        g.knock(peer(3), "cy".into(), old, now),
        Err(Refusal::Expired)
    );
    // The friend gets back in on its key, with any token.
    assert_eq!(g.enter(&tok(9), peer(1), None, &[], now), Ok(Door::Rejoin));
    assert_eq!(g.door_list(&[]).check(&tok(9), &peer(1), None, now), Ok(()));
    // The stranger's knock still waits, and the host can still let it in.
    assert_eq!(ids(g.knocks()), [waiting]);
    assert_eq!(g.admit(waiting).map(|k| k.peer), Some(peer(2)));
    // Retiring never makes an invite last longer.
    assert!(g.retire(old, now + HOUR));
    assert_eq!(g.invites(now)[0].expires_ms, Some(now));
}

#[test]
fn revoking_all_forgets_every_device_not_in_the_room() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, InvitePolicy::OPEN);
    let b = make(&mut g, 2, InvitePolicy::OPEN);
    g.joined(peer(1), Some(a), None);
    g.joined(peer(2), Some(b), None);
    g.revoke_all(&[peer(2)]);
    assert!(!g.is_admitted(&peer(1)));
    assert!(g.is_admitted(&peer(2)));
}

#[test]
fn an_invite_with_approval_makes_guests_knock() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, policy(Some(HOUR), None, true));
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Ok(Door::Knock(id))
    );
    let (k, replaced) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
    assert_eq!(replaced, None);
    let knock = &g.knocks()[0];
    assert_eq!(
        (knock.id, knock.peer, knock.name.as_str()),
        (k, peer(1), "ann")
    );
    assert_eq!(
        (knock.via, knock.since_ms, knock.deadline_ms),
        (Via::Invite(id), T0, T0 + KNOCK_TIMEOUT_MS)
    );
    assert!(!knock.kicked_before);
    assert_eq!(g.admit(k).unwrap().peer, peer(1));
    assert!(g.knocks().is_empty());
    assert!(g.joined(peer(1), Some(id), None).is_empty());
    assert!(g.is_admitted(&peer(1)));
    assert_eq!(g.invites(T0)[0].uses, 1);
    assert_eq!(g.admit(k), None, "a knock is admitted once");
}

#[test]
fn a_device_the_host_admitted_is_known_and_skips_the_knock_through_a_live_invite() {
    let mut g = Gate::default();
    let first = make(&mut g, 1, ASK);
    let (k, _) = g.knock(peer(1), "ann".into(), first, T0).unwrap();
    g.admit(k).unwrap();
    assert_eq!(g.known(), [peer(1)]);

    // The next room loads the known devices from the host's app.
    let mut next = Gate::default();
    next.set_known(g.known());
    let ask = next
        .create(tok(5), policy(Some(HOUR), None, true), None, T0)
        .unwrap();
    assert_eq!(
        next.enter(&tok(5), peer(1), None, &[], T0),
        Ok(Door::Join(ask))
    );
    assert_eq!(
        next.enter(&tok(5), peer(2), None, &[], T0),
        Ok(Door::Knock(ask))
    );
    // A known device still needs a live invite the room issued.
    assert_eq!(
        next.enter(&tok(6), peer(1), None, &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        next.enter(&tok(5), peer(1), None, &[], T0 + HOUR),
        Err(Refusal::Expired)
    );
    // Joining through an invite counts a use for a known device too.
    let one = next
        .create(tok(7), policy(None, Some(1), true), None, T0)
        .unwrap();
    assert_eq!(
        next.enter(&tok(7), peer(1), None, &[], T0),
        Ok(Door::Join(one))
    );
    next.joined(peer(1), Some(one), None);
    assert_eq!(status(&next, one, T0), InviteStatus::UsedUp);
}

#[test]
fn an_always_ask_invite_makes_known_devices_knock_too() {
    let mut g = Gate::default();
    g.set_known([peer(1)]);
    let strict = InvitePolicy {
        always_ask: true,
        ..ASK
    };
    let id = make(&mut g, 1, strict);
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Ok(Door::Knock(id))
    );
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &[], T0),
        Ok(Door::Knock(id))
    );
    // A device the host admitted in this room gets back in on its key, as through any invite.
    let (k, _) = g.knock(peer(2), "bo".into(), id, T0).unwrap();
    g.admit(k).unwrap();
    g.joined(peer(2), Some(id), None);
    assert_eq!(g.enter(&tok(1), peer(2), None, &[], T0), Ok(Door::Rejoin));
    // Without approval it means nothing.
    let open = make(
        &mut g,
        2,
        InvitePolicy {
            always_ask: true,
            ..InvitePolicy::OPEN
        },
    );
    assert_eq!(
        g.enter(&tok(2), peer(3), None, &[], T0),
        Ok(Door::Join(open))
    );
}

#[test]
fn a_device_that_joined_without_approval_is_not_known() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, InvitePolicy::OPEN);
    g.joined(peer(1), Some(id), None);
    assert!(g.known().is_empty());
}

#[test]
fn a_kick_forgets_a_known_device() {
    let mut g = Gate::default();
    g.set_known([peer(1), peer(2)]);
    let id = make(&mut g, 1, ASK);
    g.joined(peer(1), Some(id), None);
    g.kicked(peer(1));
    assert_eq!(g.known(), [peer(2)]);
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Ok(Door::Knock(id))
    );
}

#[test]
fn a_denied_device_is_turned_away_for_ten_minutes() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let open = make(&mut g, 2, InvitePolicy::OPEN);
    let (k, _) = g.knock(peer(1), "eve".into(), ask, T0).unwrap();
    assert_eq!(g.deny(k, T0).map(|k| k.peer), Some(peer(1)));
    let soon = T0 + DENY_COOLDOWN_MS - 1;
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], soon),
        Err(Refusal::NotAdmitted)
    );
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], soon),
        Err(Refusal::NotAdmitted),
        "an open invite does not get round a denial"
    );
    assert_eq!(
        g.knock(peer(1), "eve".into(), ask, soon),
        Err(Refusal::NotAdmitted)
    );
    // A dead invite gives its own reason first.
    let dead = make(&mut g, 3, InvitePolicy::OPEN);
    g.revoke(dead, &[]);
    assert_eq!(
        g.enter(&tok(3), peer(1), None, &[], soon),
        Err(Refusal::Revoked)
    );
    // Ten minutes on, it may knock again, and the tick forgets the denial.
    let later = T0 + DENY_COOLDOWN_MS;
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], later),
        Ok(Door::Knock(ask))
    );
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], later),
        Ok(Door::Join(open))
    );
    g.tick(later);
    assert!(g.denied.0.is_empty());
}

#[test]
fn a_denied_or_cancelled_knock_uses_nothing() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, policy(None, Some(1), true));
    let (k1, _) = g.knock(peer(1), "eve".into(), id, T0).unwrap();
    assert_eq!(g.deny(k1, T0).map(|k| k.peer), Some(peer(1)));
    let (k2, _) = g.knock(peer(2), "ann".into(), id, T0).unwrap();
    assert_eq!(g.cancel(k2).map(|k| k.peer), Some(peer(2)));
    assert_eq!(g.deny(k1, T0), None);
    assert_eq!(g.invites(T0)[0].uses, 0);
    assert!(!g.is_admitted(&peer(1)));
    assert!(g.known().is_empty(), "only Admit makes a device known");
    assert_eq!(
        g.enter(&tok(1), peer(3), None, &[], T0),
        Ok(Door::Knock(id))
    );
}

#[test]
fn a_single_use_invite_admits_one_new_device() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, policy(None, Some(1), false));
    assert_eq!(g.enter(&tok(1), peer(1), None, &[], T0), Ok(Door::Join(id)));
    assert!(g.joined(peer(1), Some(id), None).is_empty());
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &[], T0),
        Err(Refusal::UsedUp)
    );
    assert_eq!(status(&g, id, T0), InviteStatus::UsedUp);
    // The device it admitted comes back without using it again.
    assert_eq!(g.enter(&tok(1), peer(1), None, &[], T0), Ok(Door::Rejoin));
    assert!(g.joined(peer(1), None, None).is_empty());
    assert_eq!(g.invites(T0)[0].uses, 1);
}

#[test]
fn the_last_use_drops_the_other_knocks_of_that_invite() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, policy(None, Some(1), true));
    let b = make(&mut g, 2, ASK);
    let (k1, _) = g.knock(peer(1), "ann".into(), a, T0).unwrap();
    let (k2, _) = g.knock(peer(2), "eve".into(), a, T0).unwrap();
    let (k3, _) = g.knock(peer(3), "bo".into(), b, T0).unwrap();
    g.admit(k1).unwrap();
    assert_eq!(ids(&g.joined(peer(1), Some(a), None)), [k2]);
    assert_eq!(ids(g.knocks()), [k3]);
    assert_eq!(g.invites(T0)[0].uses, 1);
}

#[test]
fn a_device_that_joins_twice_uses_an_invite_once() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, policy(None, Some(2), false));
    g.joined(peer(1), Some(id), None);
    g.joined(peer(1), Some(id), None);
    assert_eq!(g.invites(T0)[0].uses, 1);
}

#[test]
fn an_unvouched_device_rejoins_on_its_key_until_its_link_expires() {
    let mut g = Gate::default();
    // A one-person link without approval, used up the moment its friend joins.
    let id = make(&mut g, 1, policy(Some(HOUR), Some(1), false));
    g.joined(peer(1), Some(id), None);
    assert_eq!(status(&g, id, T0), InviteStatus::UsedUp);
    // Its friend drops out and comes back, with that token or any other.
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + 1),
        Ok(Door::Rejoin)
    );
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &[], T0 + 1),
        Ok(Door::Rejoin)
    );
    assert_eq!(
        g.door_list(&[]).check(&tok(9), &peer(1), None, T0 + 1),
        Ok(())
    );
    assert!(g.joined(peer(1), None, None).is_empty());
    assert_eq!(g.invites(T0)[0].uses, 1, "rejoining uses nothing");
    // Another device with the same token gets the reason.
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &[], T0 + 1),
        Err(Refusal::UsedUp)
    );
    // Once the link expires, the key alone is not enough, unless it is in the room.
    let later = T0 + HOUR;
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], later),
        Err(Refusal::UsedUp)
    );
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &[], later),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &[peer(1)], later),
        Ok(Door::Rejoin)
    );
    assert_eq!(
        g.door_list(&[]).check(&tok(9), &peer(1), None, later),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.door_list(&[peer(1)])
            .check(&tok(9), &peer(1), None, later),
        Ok(())
    );
}

#[test]
fn an_unvouched_device_with_a_new_link_uses_it() {
    let mut g = Gate::default();
    let old = make(&mut g, 1, open_for(HOUR));
    g.joined(peer(1), Some(old), None);
    let new = g
        .create(tok(2), policy(None, Some(2), false), None, T0 + HOUR)
        .unwrap();
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], T0 + HOUR),
        Ok(Door::Join(new))
    );
    g.joined(peer(1), Some(new), None);
    assert_eq!(g.invites(T0)[1].uses, 1);
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &[], T0 + HOUR),
        Ok(Door::Rejoin),
        "the new link lets it back in on its key"
    );
}

#[test]
fn a_vouched_device_rejoins_on_its_key_for_good() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, policy(Some(HOUR), None, true));
    let (k, _) = g.knock(peer(1), "ann".into(), ask, T0).unwrap();
    g.admit(k).unwrap();
    g.joined(peer(1), Some(ask), None);
    // A known device that joins through an open link is vouched for too.
    g.set_known([peer(1), peer(2)]);
    let open = make(&mut g, 2, open_for(HOUR));
    g.joined(peer(2), Some(open), None);
    let later = T0 + 5 * HOUR;
    for p in [peer(1), peer(2)] {
        assert_eq!(g.enter(&tok(9), p, None, &[], later), Ok(Door::Rejoin));
        assert_eq!(g.door_list(&[]).check(&tok(9), &p, None, later), Ok(()));
    }
    // While it is in the room, revoking its invite keeps it admitted; once it left, not.
    g.revoke(ask, &[peer(1)]);
    assert_eq!(
        g.enter(&tok(9), peer(1), None, &[], later),
        Ok(Door::Rejoin)
    );
    g.revoke(open, &[]);
    assert_eq!(
        g.enter(&tok(9), peer(2), None, &[], later),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_pruned_record_ends_an_unvouched_rejoin_but_not_a_vouched_one() {
    let mut g = Gate::default();
    g.set_known([peer(2)]);
    let first = make(&mut g, 0, InvitePolicy::OPEN);
    g.joined(peer(1), Some(first), None);
    g.joined(peer(2), Some(first), None);
    g.revoke(first, &[peer(1), peer(2)]);
    for i in 1..=MAX_INVITE_RECORDS as u8 {
        let id = make(&mut g, i, InvitePolicy::OPEN);
        g.revoke(id, &[]);
    }
    assert!(g.invites(T0).iter().all(|i| i.id != first));
    assert_eq!(
        g.enter(&tok(0), peer(1), None, &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(0), peer(1), None, &[peer(1)], T0),
        Ok(Door::Rejoin)
    );
    assert_eq!(g.enter(&tok(0), peer(2), None, &[], T0), Ok(Door::Rejoin));
}

#[test]
fn turning_approval_on_makes_that_links_unvouched_devices_knock() {
    let mut g = Gate::default();
    let leaked = make(&mut g, 1, open_for(HOUR));
    let other = make(&mut g, 2, open_for(HOUR));
    g.set_known([peer(4)]);
    g.joined(peer(1), Some(leaked), None); // in the room
    g.joined(peer(2), Some(leaked), None); // left
    g.joined(peer(3), Some(other), None); // left, through another link
    g.joined(peer(4), Some(leaked), None); // left, but known
    assert!(g.set_approval(leaked, true, &[peer(1)]));
    assert!(g.is_admitted(&peer(1)));
    assert!(!g.is_admitted(&peer(2)));
    assert!(g.is_admitted(&peer(3)));
    assert!(g.is_admitted(&peer(4)));
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &[peer(1)], T0),
        Ok(Door::Knock(leaked))
    );
    assert!(!g.set_approval(InviteId(99), true, &[]));
}

#[test]
fn turning_approval_off_leaves_waiting_knocks_for_the_host() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    let (k, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
    assert!(g.set_approval(id, false, &[]));
    assert_eq!(ids(g.knocks()), [k]);
    assert!(!g.is_admitted(&peer(1)));
    assert_eq!(g.enter(&tok(1), peer(2), None, &[], T0), Ok(Door::Join(id)));
    assert!(!g.invites(T0)[0].approval);
}

#[test]
fn a_full_admitted_set_forgets_unvouched_devices_first() {
    let p = |i: usize| {
        let mut b = [0u8; 32];
        b[..8].copy_from_slice(&(i as u64).to_le_bytes());
        PeerId(b)
    };
    let mut g = Gate::default();
    let id = make(&mut g, 1, InvitePolicy::OPEN);
    g.set_known([p(0)]);
    for i in 0..=MAX_DEVICES {
        g.joined(p(i), Some(id), None);
    }
    assert!(
        g.is_admitted(&p(0)),
        "the friend the host vouched for stays"
    );
    assert!(!g.is_admitted(&p(1)), "the oldest throwaway key goes");
    assert!(g.is_admitted(&p(MAX_DEVICES)));
}

#[test]
fn a_full_admitted_set_forgets_devices_that_can_no_longer_rejoin_first() {
    let p = |i: usize| {
        let mut b = [0u8; 32];
        b[..8].copy_from_slice(&(i as u64).to_le_bytes());
        PeerId(b)
    };
    let mut g = Gate::default();
    let friend_link = make(&mut g, 1, policy(None, Some(1), false));
    let short = make(&mut g, 2, open_for(MIN_INVITE_TTL_MS));
    let open = make(&mut g, 3, InvitePolicy::OPEN);
    // The friend's one-person link is used up but still lets them back in.
    g.joined(p(0), Some(friend_link), None);
    g.joined(p(1), Some(short), None);
    g.tick(T0 + MIN_INVITE_TTL_MS);
    for i in 2..=MAX_DEVICES {
        g.joined(p(i), Some(open), None);
    }
    assert!(!g.is_admitted(&p(1)), "its link expired, so it goes first");
    assert!(g.is_admitted(&p(0)), "the friend can still rejoin");
    assert_eq!(
        g.enter(&tok(9), p(0), None, &[], T0 + MIN_INVITE_TTL_MS),
        Ok(Door::Rejoin)
    );
}

#[test]
fn only_members_vouched_devices_and_live_links_may_rejoin_on_a_key() {
    let mut g = Gate::default();
    g.vouch([peer(1)]);
    let link = make(&mut g, 2, open_for(HOUR));
    g.joined(peer(2), Some(link), None);
    let list = g.door_list(&[peer(3)]);
    assert!(list.may_rejoin(&peer(1), T0), "vouched for");
    assert!(list.may_rejoin(&peer(2), T0), "its link is live");
    assert!(!list.may_rejoin(&peer(2), T0 + HOUR), "its link expired");
    assert!(list.may_rejoin(&peer(3), T0 + 9 * HOUR), "a member");
    assert!(!list.may_rejoin(&peer(4), T0), "a stranger");
}

#[test]
fn a_vouched_list_rejoins_on_its_keys_and_everyone_else_needs_a_live_invite() {
    let mut g = Gate::default();
    g.kicked(peer(3));
    g.vouch([peer(1), peer(2), peer(3)]);
    let list = g.door_list(&[]);
    for p in [peer(1), peer(2)] {
        assert_eq!(g.enter(&tok(9), p, None, &[], T0), Ok(Door::Rejoin));
        assert_eq!(list.check(&tok(9), &p, None, T0), Ok(()));
    }
    assert_eq!(
        g.enter(&tok(9), peer(3), None, &[], T0),
        Err(Refusal::Unknown),
        "a kicked device is not vouched for"
    );
    assert_eq!(
        g.enter(&tok(9), peer(4), None, &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        list.check(&tok(9), &peer(4), None, T0),
        Err(Refusal::Unknown)
    );
    let ask = make(&mut g, 1, ASK);
    assert_eq!(
        g.enter(&tok(1), peer(4), None, &[], T0),
        Ok(Door::Knock(ask))
    );
    assert!(g.known().is_empty(), "the app does not save them");
    // Vouching for a device a link let in moves it off that link.
    let link = make(&mut g, 3, InvitePolicy::OPEN);
    g.joined(peer(5), Some(link), None);
    g.vouch([peer(5)]);
    g.revoke(link, &[]);
    assert_eq!(g.enter(&tok(9), peer(5), None, &[], T0), Ok(Door::Rejoin));
    // Bringing a link changes nothing: the device rejoins, uses nothing, and turning the
    // link off later does not forget it.
    let open = make(&mut g, 2, InvitePolicy::OPEN);
    assert_eq!(g.enter(&tok(2), peer(2), None, &[], T0), Ok(Door::Rejoin));
    assert!(g.joined(peer(2), None, None).is_empty());
    assert_eq!(g.invites(T0)[2].id, open);
    assert_eq!(g.invites(T0)[2].uses, 0);
    g.revoke(open, &[]);
    assert_eq!(
        g.enter(&tok(9), peer(2), None, &[], T0 + 7 * HOUR),
        Ok(Door::Rejoin)
    );
    g.revoke_all(&[peer(1)]);
    assert_eq!(g.enter(&tok(9), peer(1), None, &[], T0), Ok(Door::Rejoin));
    assert_eq!(
        g.enter(&tok(9), peer(2), None, &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn joining_another_way_takes_out_the_devices_own_knock() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let open = make(&mut g, 2, InvitePolicy::OPEN);
    let (k, _) = g.knock(peer(1), "ada".into(), ask, T0).unwrap();
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], T0),
        Ok(Door::Join(open))
    );
    assert_eq!(
        ids(&g.joined(peer(1), Some(open), None)),
        [k],
        "the caller closes it"
    );
    assert!(g.knocks().is_empty(), "the card goes and frees its slot");
    assert_eq!(g.admit(k), None, "an Admit aimed at it does nothing");
    let uses: Vec<_> = g.invites(T0).iter().map(|i| i.uses).collect();
    assert_eq!(uses, [0, 1], "one person, one use");
}

#[test]
fn the_own_knock_comes_before_the_knocks_a_last_use_drops() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let one = make(&mut g, 2, policy(None, Some(1), true));
    let (own, _) = g.knock(peer(1), "ada".into(), ask, T0).unwrap();
    let (other, _) = g.knock(peer(2), "bo".into(), one, T0).unwrap();
    g.set_known([peer(1)]);
    assert_eq!(
        g.enter(&tok(2), peer(1), None, &[], T0),
        Ok(Door::Join(one))
    );
    assert_eq!(ids(&g.joined(peer(1), Some(one), None)), [own, other]);
}

#[test]
fn an_admit_aimed_at_a_replaced_knock_does_nothing() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    let (old, _) = g.knock(peer(1), "ada".into(), id, T0).unwrap();
    let (new, _) = g.knock(peer(1), "ada".into(), id, T0 + 1).unwrap();
    assert_eq!(g.admit(old), None);
    assert_eq!(g.deny(old, T0), None);
    assert_eq!(g.admit(new).map(|k| k.id), Some(new));
}

#[test]
fn a_knock_with_a_bad_name_is_refused_after_the_invites_own_reason() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    for name in ["", "   ", "a\u{202e}b", &"x".repeat(33)] {
        assert_eq!(
            g.knock(peer(1), name.into(), id, T0),
            Err(Refusal::BadName),
            "{name:?}"
        );
    }
    assert!(g.knocks().is_empty(), "a bad name never reaches a card");
    g.knock(peer(3), "  ada \t".into(), id, T0).unwrap();
    assert_eq!(
        g.knocks()[0].name,
        "ada",
        "the card shows the name Admit will use"
    );
    // A name comes before a denial, and a dead invite before a name.
    let (k, _) = g.knock(peer(2), "bo".into(), id, T0).unwrap();
    g.deny(k, T0);
    assert_eq!(g.knock(peer(2), "".into(), id, T0), Err(Refusal::BadName));
    g.revoke(id, &[]);
    assert_eq!(g.knock(peer(1), "".into(), id, T0), Err(Refusal::Revoked));
}

#[test]
fn a_full_table_keeps_a_dead_record_that_a_guest_still_waits_on() {
    let mut g = Gate::default();
    let first = make(&mut g, 0, policy(Some(MIN_INVITE_TTL_MS), None, true));
    let (k, _) = g.knock(peer(1), "ada".into(), first, T0).unwrap();
    let later = T0 + MIN_INVITE_TTL_MS;
    for i in 1..MAX_INVITE_RECORDS as u8 {
        let id = g.create(tok(i), InvitePolicy::OPEN, None, later).unwrap();
        g.revoke(id, &[]);
    }
    g.create(tok(250), InvitePolicy::OPEN, None, later).unwrap();
    let ids: Vec<_> = g.invites(later).iter().map(|i| i.id).collect();
    assert!(
        ids.contains(&first),
        "the knock's card still names its invite"
    );
    assert_eq!(ids.len(), MAX_INVITE_RECORDS);
    assert_eq!(g.admit(k).and_then(|k| k.via.invite()), Some(first));
}

#[test]
fn a_kicked_device_must_knock_even_through_an_open_invite() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, InvitePolicy::OPEN);
    g.joined(peer(1), Some(id), None);
    g.kicked(peer(1));
    assert!(!g.is_admitted(&peer(1)));
    assert_eq!(
        g.door_list(&[]).check(&tok(9), &peer(1), None, T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Ok(Door::Knock(id))
    );
    let (k, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
    assert!(g.knocks()[0].kicked_before);
    g.admit(k).unwrap();
    g.joined(peer(1), Some(id), None);
    assert!(g.is_admitted(&peer(1)));
    assert_eq!(g.enter(&tok(1), peer(1), None, &[], T0), Ok(Door::Rejoin));
    // Kicked again, it knocks with the mark again.
    g.kicked(peer(1));
    g.knock(peer(1), "ann".into(), id, T0).unwrap();
    assert!(g.knocks()[0].kicked_before);
}

#[test]
fn a_kicked_device_with_a_dead_invite_gets_the_invites_reason() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, open_for(HOUR));
    g.joined(peer(1), Some(id), None);
    g.kicked(peer(1));
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0 + HOUR),
        Err(Refusal::Expired)
    );
}

#[test]
fn knocks_are_capped_in_all_and_per_invite() {
    let mut g = Gate::default();
    let full = MAX_KNOCKS / MAX_KNOCKS_PER_INVITE;
    let links: Vec<InviteId> = (0..=full as u8).map(|n| make(&mut g, 1 + n, ASK)).collect();
    for (n, link) in (0u8..).zip(&links[..full]) {
        for i in 0..MAX_KNOCKS_PER_INVITE as u8 {
            g.knock(peer(10 * n + i), format!("{n}{i}"), *link, T0)
                .unwrap();
        }
        assert_eq!(
            g.knock(peer(200), "more".into(), *link, T0),
            Err(Refusal::TooManyKnocks),
            "one invite holds at most 4"
        );
    }
    let (a, b) = (links[0], links[1]);
    assert_eq!(g.knocks().len(), MAX_KNOCKS);
    assert_eq!(
        g.knock(peer(201), "late".into(), links[full], T0),
        Err(Refusal::TooManyKnocks),
        "the room holds no more, through a link with nobody waiting too"
    );
    // The same device knocking again replaces its knock, even with every slot taken.
    let old = g.knocks()[3].id;
    let (new, replaced) = g.knock(peer(3), "a3 again".into(), a, T0 + 5).unwrap();
    assert_eq!(replaced.map(|k| k.id), Some(old));
    assert_ne!(new, old);
    assert_eq!(g.knocks().len(), MAX_KNOCKS);
    assert_eq!(g.knocks().iter().filter(|k| k.peer == peer(3)).count(), 1);
    // A device moving its knock to a full invite is refused and keeps the old one.
    assert_eq!(
        g.knock(peer(3), "a3".into(), b, T0),
        Err(Refusal::TooManyKnocks)
    );
    assert!(g.knocks().iter().any(|k| k.id == new));
}

/// A gate with one full link, and the link.
fn full_link() -> (Gate, InviteId) {
    let mut g = Gate::default();
    let link = make(&mut g, 1, ASK);
    for i in 0..MAX_KNOCKS_PER_INVITE as u8 {
        g.knock(peer(i), format!("w{i}"), link, T0).unwrap();
    }
    (g, link)
}
fn crowd_out(g: &mut Gate, device: PeerId, link: InviteId, now: u64) {
    assert_eq!(
        g.knock(device, "late".into(), link, now),
        Err(Refusal::TooManyKnocks)
    );
}

#[test]
fn the_host_counts_each_guest_a_full_door_kept_out_once() {
    let (mut g, link) = full_link();
    assert_eq!(g.crowded_out(), 0);
    crowd_out(&mut g, peer(100), link, T0);
    assert_eq!(g.crowded_out(), 1, "the first shows at once");
    crowd_out(&mut g, peer(100), link, T0 + 1);
    crowd_out(&mut g, peer(101), link, T0 + 2);
    assert_eq!(g.crowded_out(), 1, "the next waits its turn");
    g.tick(T0 + CROWDED_OUT_EVERY_MS - 1);
    assert_eq!(g.crowded_out(), 1);
    g.tick(T0 + CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 2, "a guest that tried twice counts once");
}

#[test]
fn a_guest_who_gets_a_place_on_a_later_try_is_counted_no_more() {
    let (mut g, link) = full_link();
    crowd_out(&mut g, peer(100), link, T0);
    crowd_out(&mut g, peer(101), link, T0 + 1);
    g.tick(T0 + CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 2);
    // A waiting guest gives up, and the first of the two gets its place.
    let gone = g.knocks()[0].id;
    g.cancel(gone).unwrap();
    g.knock(
        peer(100),
        "late".into(),
        link,
        T0 + CROWDED_OUT_EVERY_MS + 1,
    )
    .unwrap();
    g.tick(T0 + 2 * CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 1, "the host sees that guest's card");
}

#[test]
fn a_room_with_every_place_taken_counts_guests_at_every_door() {
    let mut g = Gate::default();
    for n in 0..(MAX_KNOCKS / MAX_KNOCKS_PER_INVITE) as u8 {
        let link = make(&mut g, 1 + n, ASK);
        for i in 0..MAX_KNOCKS_PER_INVITE as u8 {
            g.knock(peer(10 * n + i), "w".into(), link, T0).unwrap();
        }
    }
    let empty = make(&mut g, 50, ASK);
    crowd_out(&mut g, peer(100), empty, T0);
    assert_eq!(g.crowded_out(), 1);
}

#[test]
fn a_guest_the_host_sees_or_refused_for_another_reason_is_not_crowded_out() {
    let (mut g, full) = full_link();
    let other = make(&mut g, 2, ASK);
    // This device keeps its card at the other link.
    g.knock(peer(50), "bo".into(), other, T0).unwrap();
    crowd_out(&mut g, peer(50), full, T0);
    // This account has a card from its first device.
    let friend = Via::Friend(id(42));
    g.knock(peer(60), "ada".into(), friend, T0).unwrap();
    assert_eq!(
        g.knock(peer(61), "ada".into(), friend, T0),
        Err(Refusal::TooManyKnocks)
    );
    assert_eq!(
        g.knock(peer(70), "\n".into(), full, T0),
        Err(Refusal::BadName)
    );
    let (denied, _) = g.knock(peer(71), "cy".into(), other, T0).unwrap();
    g.deny(denied, T0);
    assert_eq!(
        g.knock(peer(71), "cy".into(), full, T0),
        Err(Refusal::NotAdmitted)
    );
    g.tick(T0 + CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 0);
}

/// 10,000 refused knocks in 100 seconds, each from a fresh key.
#[test]
fn a_flood_of_refused_knocks_costs_ten_keys_and_a_change_every_ten_seconds() {
    const FLOOD: u64 = 10_000;
    const STEP_MS: u64 = 10;
    let (mut g, link) = full_link();
    let (mut shown, mut changes) = (0, Vec::new());
    for n in 0..FLOOD {
        let mut key = [0xee; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        let now = T0 + n * STEP_MS;
        crowd_out(&mut g, PeerId(key), link, now);
        g.tick(now);
        if g.crowded_out() != shown {
            shown = g.crowded_out();
            changes.push((now - T0, shown));
        }
    }
    assert_eq!(
        changes,
        [(0, 1), (CROWDED_OUT_EVERY_MS, MAX_CROWDED_OUT as u8)]
    );
    assert_eq!(g.crowd.devices.len(), MAX_CROWDED_OUT);
    assert!(g.crowd.devices.capacity() <= 2 * MAX_CROWDED_OUT);
}

#[test]
fn the_count_clears_at_once_when_the_host_makes_room() {
    type Answer = fn(&mut Gate, InviteId);
    let answers: [(&str, Answer); 4] = [
        ("admit", |g, _| {
            let id = g.knocks()[0].id;
            g.admit(id).unwrap();
        }),
        ("deny", |g, _| {
            let id = g.knocks()[0].id;
            g.deny(id, T0 + 1).unwrap();
        }),
        ("turn off the link", |g, link| {
            assert!(!g.revoke(link, &[]).is_empty());
        }),
        ("turn off all links", |g, _| {
            assert!(!g.revoke_all(&[]).is_empty());
        }),
    ];
    for (what, answer) in answers {
        let (mut g, link) = full_link();
        crowd_out(&mut g, peer(100), link, T0);
        answer(&mut g, link);
        assert_eq!(g.crowded_out(), 0, "{what}");
    }

    let (mut g, link) = full_link();
    let idle = make(&mut g, 2, ASK);
    crowd_out(&mut g, peer(100), link, T0);
    g.revoke(idle, &[]);
    assert_eq!(g.crowded_out(), 1, "a link nobody waits on makes no room");

    // An answer does not let a flood bring the line back sooner.
    let id = g.knocks()[0].id;
    g.deny(id, T0 + 5);
    g.knock(peer(101), "next".into(), link, T0 + 6).unwrap();
    crowd_out(&mut g, peer(102), link, T0 + 7);
    assert_eq!(g.crowded_out(), 0);
    g.tick(T0 + 5 + CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 1);
}

#[test]
fn the_count_ends_two_quiet_minutes_after_the_last_guest_or_when_nobody_waits() {
    let (mut g, link) = full_link();
    let waiting = make(&mut g, 2, ASK);
    crowd_out(&mut g, peer(100), link, T0 + 1000);
    g.knock(peer(50), "bo".into(), waiting, T0 + 60_000)
        .unwrap();
    g.tick(T0 + 1000 + CROWDED_OUT_MS - 1);
    assert_eq!(g.crowded_out(), 1);
    g.tick(T0 + 1000 + CROWDED_OUT_MS);
    assert_eq!(g.crowded_out(), 0);
    assert!(!g.knocks().is_empty());

    let (mut g, link) = full_link();
    crowd_out(&mut g, peer(100), link, T0);
    for id in ids(g.knocks()) {
        g.cancel(id);
    }
    g.tick(T0 + CROWDED_OUT_EVERY_MS);
    assert_eq!(g.crowded_out(), 0);
}

#[test]
fn a_clock_that_runs_backwards_neither_clears_nor_brings_back_the_count() {
    let (mut g, link) = full_link();
    crowd_out(&mut g, peer(100), link, T0 + 1000);
    g.tick(0);
    crowd_out(&mut g, peer(101), link, 0);
    assert_eq!(g.crowded_out(), 1);
    let id = g.knocks()[0].id;
    g.deny(id, 0);
    g.tick(0);
    assert_eq!(g.crowded_out(), 0);
}

#[test]
fn invites_that_share_knocks_hold_one_invites_share_together() {
    let shared = InvitePolicy {
        always_ask: true,
        shared_knocks: true,
        ..ASK
    };
    let mut g = Gate::default();
    let old = make(&mut g, 1, shared);
    let new = make(&mut g, 2, shared);
    let link = make(&mut g, 3, ASK);
    for i in 0..2 {
        g.knock(peer(i), format!("old{i}"), old, T0).unwrap();
        g.knock(peer(10 + i), format!("new{i}"), new, T0).unwrap();
    }
    assert_eq!(
        g.knock(peer(20), "more".into(), new, T0),
        Err(Refusal::TooManyKnocks),
        "two shown codes hold 4 knocks together, not 8"
    );
    assert_eq!(
        g.knock(peer(21), "more".into(), old, T0),
        Err(Refusal::TooManyKnocks)
    );
    // The room's other links keep their slots.
    for i in 0..MAX_KNOCKS_PER_INVITE as u8 {
        g.knock(peer(30 + i), format!("link{i}"), link, T0).unwrap();
    }
    assert_eq!(g.knocks().len(), 2 * MAX_KNOCKS_PER_INVITE);
    // A device already knocking through one of them may move its knock to the other.
    g.knock(peer(0), "old0 again".into(), new, T0 + 1).unwrap();
}

#[test]
fn a_knock_times_out_at_its_deadline() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    let (k1, _) = g.knock(peer(1), "ann".into(), id, T0).unwrap();
    let (k2, _) = g.knock(peer(2), "bo".into(), id, T0 + 1000).unwrap();
    assert!(g.tick(T0 + KNOCK_TIMEOUT_MS - 1).is_empty());
    assert_eq!(ids(&g.tick(T0 + KNOCK_TIMEOUT_MS)), [k1]);
    assert_eq!(ids(g.knocks()), [k2]);
    assert_eq!(g.tick(T0 + KNOCK_TIMEOUT_MS + 1000).len(), 1);
    assert!(g.knocks().is_empty());
}

#[test]
fn an_expired_invite_takes_no_new_knocks_but_keeps_those_in_time() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, policy(Some(HOUR), None, true));
    let (k, _) = g.knock(peer(1), "ann".into(), id, T0 + HOUR - 1).unwrap();
    assert_eq!(
        g.enter(&tok(1), peer(2), None, &[], T0 + HOUR),
        Err(Refusal::Expired)
    );
    assert_eq!(
        g.knock(peer(2), "bo".into(), id, T0 + HOUR),
        Err(Refusal::Expired)
    );
    assert!(g.tick(T0 + HOUR).is_empty());
    assert_eq!(g.admit(k).map(|k| k.peer), Some(peer(1)));
    assert!(g.joined(peer(1), Some(id), None).is_empty());
}

#[test]
fn knocking_through_a_dead_or_unknown_invite_is_refused() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, ASK);
    assert_eq!(
        g.knock(peer(1), "ann".into(), InviteId(42), T0),
        Err(Refusal::Unknown)
    );
    g.revoke(id, &[]);
    assert_eq!(
        g.knock(peer(1), "ann".into(), id, T0),
        Err(Refusal::Revoked)
    );
}

#[test]
fn making_an_invite_checks_its_policy_and_label() {
    let mut g = Gate::default();
    for ttl in [0, MIN_INVITE_TTL_MS - 1, MAX_INVITE_TTL_MS + 1, u64::MAX] {
        assert_eq!(
            g.create(tok(1), open_for(ttl), None, T0),
            Err(InviteError::BadTtl)
        );
    }
    for uses in [0, MAX_INVITE_USES + 1] {
        assert_eq!(
            g.create(tok(1), policy(None, Some(uses), false), None, T0),
            Err(InviteError::BadUses)
        );
    }
    let long = "a".repeat(MAX_LABEL_CHARS + 1);
    for label in ["", "tab\there", "line\nbreak", long.as_str()] {
        assert_eq!(
            g.create(tok(1), InvitePolicy::OPEN, Some(label.into()), T0),
            Err(InviteError::BadLabel)
        );
    }
    assert!(
        g.create(tok(1), open_for(MIN_INVITE_TTL_MS), None, T0)
            .is_ok()
    );
    assert!(
        g.create(tok(2), open_for(MAX_INVITE_TTL_MS), None, T0)
            .is_ok()
    );
    let label = "Ä".repeat(MAX_LABEL_CHARS);
    let id = g
        .create(
            tok(3),
            policy(None, Some(MAX_INVITE_USES), true),
            Some(label.clone()),
            T0,
        )
        .unwrap();
    assert_eq!(
        g.create(tok(1), InvitePolicy::OPEN, None, T0),
        Err(InviteError::Duplicate)
    );
    let infos = g.invites(T0);
    assert_eq!(infos.len(), 3, "a refused invite leaves no record");
    assert_eq!(infos[2].id, id);
    assert_eq!(infos[2].label.as_deref(), Some(label.as_str()));
}

#[test]
fn at_most_32_invites_are_live_and_dead_ones_free_their_slot() {
    let mut g = Gate::default();
    let ids: Vec<_> = (0..MAX_LIVE_INVITES as u8)
        .map(|i| make(&mut g, i, open_for(HOUR)))
        .collect();
    assert_eq!(
        g.create(tok(200), InvitePolicy::OPEN, None, T0),
        Err(InviteError::TooMany)
    );
    g.revoke(ids[0], &[]);
    assert!(g.create(tok(200), InvitePolicy::OPEN, None, T0).is_ok());
    // Once the rest expire, their slots are free too.
    assert!(
        g.create(tok(201), InvitePolicy::OPEN, None, T0 + HOUR)
            .is_ok()
    );
}

#[test]
fn invites_that_share_knocks_count_apart_from_the_links_the_host_makes() {
    let shared = InvitePolicy {
        shared_knocks: true,
        ..open_for(HOUR)
    };
    let mut g = Gate::default();
    for i in 0..MAX_LIVE_SHARED as u8 {
        make(&mut g, 100 + i, shared);
    }
    assert_eq!(
        g.create(tok(150), shared, None, T0),
        Err(InviteError::TooMany)
    );
    // The host's own links still have every one of their slots.
    for i in 0..MAX_LIVE_INVITES as u8 {
        make(&mut g, i, open_for(HOUR));
    }
    assert_eq!(
        g.create(tok(200), InvitePolicy::OPEN, None, T0),
        Err(InviteError::TooMany)
    );
    // A shared one that dies frees its slot, whatever the host's own links hold.
    let first = g.invites(T0)[0].id;
    g.revoke(first, &[]);
    assert!(g.create(tok(151), shared, None, T0).is_ok());
}

#[test]
fn the_oldest_dead_record_goes_when_the_table_is_full() {
    let mut g = Gate::default();
    let first = make(&mut g, 0, InvitePolicy::OPEN);
    g.revoke(first, &[]);
    for i in 1..MAX_INVITE_RECORDS as u8 {
        let id = make(&mut g, i, InvitePolicy::OPEN);
        g.revoke(id, &[]);
    }
    assert_eq!(g.invites(T0).len(), MAX_INVITE_RECORDS);
    let newest = make(&mut g, 250, InvitePolicy::OPEN);
    let ids: Vec<_> = g.invites(T0).iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), MAX_INVITE_RECORDS);
    assert!(!ids.contains(&first));
    assert_eq!(ids.last(), Some(&newest));
    assert_eq!(
        g.enter(&tok(0), peer(1), None, &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(1), peer(1), None, &[], T0),
        Err(Refusal::Revoked)
    );
}

#[test]
fn every_device_set_is_bounded() {
    let p = |i: usize| {
        let mut b = [0u8; 32];
        b[..8].copy_from_slice(&(i as u64).to_le_bytes());
        PeerId(b)
    };
    let mut g = Gate::default();
    let id = make(&mut g, 1, InvitePolicy::OPEN);
    for i in 0..=MAX_DEVICES {
        g.joined(p(i), Some(id), None);
        g.kicked(p(10_000 + i));
    }
    assert!(!g.is_admitted(&p(0)), "the oldest is forgotten");
    assert!(g.is_admitted(&p(1)));
    assert!(g.is_admitted(&p(MAX_DEVICES)));
    assert_eq!(g.admitted.0.len(), MAX_DEVICES);
    assert_eq!(g.kicked.0.len(), MAX_DEVICES);
    g.set_known((0..MAX_DEVICES + 10).map(p));
    assert_eq!(g.known().len(), MAX_DEVICES);
    assert_eq!(g.known()[0], p(10), "the last ones are kept");
}

#[test]
fn the_door_list_checks_in_the_gates_order() {
    let mut g = Gate::default();
    let a = make(&mut g, 1, InvitePolicy::OPEN);
    let b = make(&mut g, 2, open_for(HOUR));
    let ask = make(&mut g, 3, ASK);
    let one = make(&mut g, 4, policy(None, Some(1), false));
    g.revoke(a, &[]);
    g.joined(peer(7), Some(b), None);
    g.joined(peer(8), Some(one), None);
    let (k, _) = g.knock(peer(9), "eve".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    let list = g.door_list(&[peer(6)]);
    // 1. A member, or a device that may rejoin now, passes whatever its token.
    assert_eq!(list.check(&tok(99), &peer(6), None, T0), Ok(()));
    assert_eq!(list.check(&tok(99), &peer(7), None, T0), Ok(()));
    assert_eq!(list.check(&tok(99), &peer(8), None, T0), Ok(()));
    assert_eq!(
        list.check(&tok(99), &peer(7), None, T0 + HOUR),
        Err(Refusal::Unknown),
        "an unvouched device only until its link expires"
    );
    // 2. A token that matches nothing is closed, even from a denied device.
    assert_eq!(
        list.check(&tok(99), &peer(9), None, T0),
        Err(Refusal::Unknown)
    );
    // 3. A dead invite gives its reason.
    assert_eq!(
        list.check(&tok(1), &peer(1), None, T0),
        Err(Refusal::Revoked)
    );
    assert_eq!(
        list.check(&tok(4), &peer(1), None, T0),
        Err(Refusal::UsedUp)
    );
    assert_eq!(
        list.check(&tok(2), &peer(1), None, T0 + HOUR),
        Err(Refusal::Expired)
    );
    // 4. A denied device is turned away until its cooldown ends.
    assert_eq!(
        list.check(&tok(3), &peer(9), None, T0),
        Err(Refusal::NotAdmitted)
    );
    assert_eq!(
        list.check(&tok(3), &peer(9), None, T0 + DENY_COOLDOWN_MS),
        Ok(())
    );
    // 5. Everyone else goes to the actor.
    assert_eq!(list.check(&tok(3), &peer(1), None, T0), Ok(()));
    assert_eq!(
        Gate::default()
            .door_list(&[])
            .check(&tok(1), &peer(1), None, T0),
        Err(Refusal::Unknown)
    );
    // The list keeps the gate's clock, so a clock stepped back revives nothing.
    g.tick(T0 + HOUR);
    assert_eq!(
        g.door_list(&[]).check(&tok(2), &peer(1), None, T0),
        Err(Refusal::Expired)
    );
}

#[test]
fn a_live_invites_token_can_be_copied_again() {
    let mut g = Gate::default();
    let id = make(&mut g, 1, open_for(HOUR));
    assert_eq!(g.token(id, T0), Some(tok(1)));
    assert_eq!(g.token(id, T0 + HOUR), None, "not once it expired");
    let gone = make(&mut g, 2, InvitePolicy::OPEN);
    g.revoke(gone, &[]);
    assert_eq!(g.token(gone, T0), None);
    assert_eq!(g.token(InviteId(99), T0), None);
}

#[test]
fn copy_reuses_a_live_link_with_the_same_settings_and_time_left() {
    let mut g = Gate::default();
    let p = open_for(HOUR);
    let a = make(&mut g, 1, p);
    let b = make(&mut g, 2, p);
    assert_eq!(g.reusable(p, None, T0), Some(b), "the newest");
    assert_eq!(g.reusable(policy(Some(HOUR), None, true), None, T0), None);
    assert_eq!(g.reusable(p, Some("Ada"), T0), None, "the label must match");
    // With less than a quarter of its hour left, it is not handed out again.
    assert_eq!(g.reusable(p, None, T0 + 3 * HOUR / 4), Some(b));
    assert_eq!(g.reusable(p, None, T0 + 3 * HOUR / 4 + 1), None);
    g.revoke(b, &[]);
    assert_eq!(g.reusable(p, None, T0), Some(a));
    // A one-person link is always new.
    let one = policy(None, Some(1), true);
    make(&mut g, 3, one);
    assert_eq!(g.reusable(one, None, T0), None);
    // A link whose approval changed no longer matches the old settings.
    let open = make(&mut g, 4, InvitePolicy::OPEN);
    assert_eq!(g.reusable(InvitePolicy::OPEN, None, T0), Some(open));
    g.set_approval(open, true, &[]);
    assert_eq!(g.reusable(InvitePolicy::OPEN, None, T0), None);
}

/// A plain model of the gate: the same rules written as directly as possible.
#[derive(Default)]
struct Model {
    invites: Vec<MInvite>,
    knocks: Vec<(KnockId, PeerId, InviteId, u64)>,
    /// Device, the invite that let it in, whether the host vouched for it.
    admitted: Vec<(PeerId, InviteId, bool)>,
    kicked: Vec<PeerId>,
    known: Vec<PeerId>,
    denied: Vec<(PeerId, u64)>,
    members: Vec<PeerId>,
    clock: u64,
}

struct MInvite {
    id: InviteId,
    token: InviteToken,
    policy: InvitePolicy,
    created: u64,
    uses: u16,
    revoked: bool,
}

impl Model {
    fn status(&self, i: usize) -> InviteStatus {
        let r = &self.invites[i];
        if r.revoked {
            InviteStatus::Revoked
        } else if r.policy.max_uses.is_some_and(|m| r.uses >= m) {
            InviteStatus::UsedUp
        } else if r.policy.ttl_ms.is_some_and(|t| self.clock >= r.created + t) {
            InviteStatus::Expired
        } else {
            InviteStatus::Live
        }
    }
    fn index(&self, id: InviteId) -> usize {
        self.invites.iter().position(|r| r.id == id).unwrap()
    }
    /// The checks `create` makes for a valid policy, and the record it prunes to make room.
    fn create(&mut self, token: &InviteToken, shared: bool) -> Result<(), InviteError> {
        if self.invites.iter().any(|r| r.token == *token) {
            return Err(InviteError::Duplicate);
        }
        let live = (0..self.invites.len())
            .filter(|&i| {
                self.invites[i].policy.shared_knocks == shared
                    && self.status(i) == InviteStatus::Live
            })
            .count();
        let cap = if shared {
            MAX_LIVE_SHARED
        } else {
            MAX_LIVE_INVITES
        };
        if live >= cap {
            return Err(InviteError::TooMany);
        }
        if self.invites.len() >= MAX_INVITE_RECORDS {
            let prune = (0..self.invites.len())
                .find(|&i| {
                    let id = self.invites[i].id;
                    self.status(i) != InviteStatus::Live && !self.knocks.iter().any(|k| k.2 == id)
                })
                .unwrap();
            self.invites.remove(prune);
        }
        Ok(())
    }
    fn denied(&self, p: PeerId) -> bool {
        self.denied
            .iter()
            .any(|&(d, until)| d == p && self.clock < until)
    }
    fn rejoins(&self, p: PeerId) -> bool {
        self.members.contains(&p)
            || self.admitted.iter().any(|&(a, via, vouched)| {
                // A pruned record lets no one back in on it.
                let r = self.invites.iter().find(|r| r.id == via);
                a == p
                    && (vouched
                        || r.is_some_and(|r| {
                            !r.revoked && r.policy.ttl_ms.is_none_or(|t| self.clock < r.created + t)
                        }))
            })
    }
    fn door(&self, token: &InviteToken, p: PeerId) -> Result<Door, Refusal> {
        if self.rejoins(p) {
            return Ok(Door::Rejoin);
        }
        let Some(i) = self.invites.iter().position(|r| r.token == *token) else {
            return Err(Refusal::Unknown);
        };
        if let Some(r) = Refusal::of(self.status(i)) {
            return Err(r);
        }
        if self.denied(p) {
            return Err(Refusal::NotAdmitted);
        }
        let r = &self.invites[i];
        if self.kicked.contains(&p) || (r.policy.approval && !self.known.contains(&p)) {
            Ok(Door::Knock(r.id))
        } else {
            Ok(Door::Join(r.id))
        }
    }
    fn knock(&self, p: PeerId, id: InviteId, bad_name: bool) -> Result<(), Refusal> {
        if let Some(r) = Refusal::of(self.status(self.index(id))) {
            return Err(r);
        }
        if bad_name {
            return Err(Refusal::BadName);
        }
        if self.denied(p) {
            return Err(Refusal::NotAdmitted);
        }
        // Invites that share knocks are one door: their knocks count together.
        let shares = |id| self.invites[self.index(id)].policy.shared_knocks;
        let same_door = |via| via == id || (shares(id) && shares(via));
        let others: Vec<_> = self.knocks.iter().filter(|k| k.1 != p).collect();
        if others.len() >= MAX_KNOCKS
            || others.iter().filter(|k| same_door(k.2)).count() >= MAX_KNOCKS_PER_INVITE
        {
            return Err(Refusal::TooManyKnocks);
        }
        Ok(())
    }
    /// Returns the device's own knock, then the knocks it dropped because the invite's last
    /// use went.
    fn joined(&mut self, p: PeerId, via: Option<InviteId>) -> Vec<KnockId> {
        let mut gone = self.drop_knocks(|k| k.1 == p);
        self.kicked.retain(|k| *k != p);
        if !self.members.contains(&p) {
            self.members.push(p);
        }
        let vouched = self.known.contains(&p);
        let before = self.admitted.iter().position(|a| a.0 == p);
        let id = match (before, via) {
            (Some(b), Some(id)) if self.admitted[b].1 != id => id,
            (None, Some(id)) => id,
            _ => {
                if let Some(b) = before {
                    self.admitted[b].2 |= vouched;
                }
                return gone;
            }
        };
        let was_vouched = before.is_some_and(|b| self.admitted[b].2);
        self.admitted.retain(|a| a.0 != p);
        self.admitted.push((p, id, was_vouched || vouched));
        let i = self.index(id);
        self.invites[i].uses += 1;
        if self.status(i) == InviteStatus::UsedUp {
            gone.extend(self.drop_knocks(|k| k.2 == id));
        }
        gone
    }
    fn drop_knocks(
        &mut self,
        pred: impl Fn(&(KnockId, PeerId, InviteId, u64)) -> bool,
    ) -> Vec<KnockId> {
        let gone = self
            .knocks
            .iter()
            .filter(|k| pred(k))
            .map(|k| k.0)
            .collect();
        self.knocks.retain(|k| !pred(k));
        gone
    }
}

#[derive(Debug, Clone)]
enum Op {
    /// A token, expiry, use limit, approval, and whether it shares knocks (a Discord invite).
    Create(u8, Option<u64>, Option<u16>, bool, bool),
    /// Many invites at once, each with a token no other op uses, so the caps and pruning run.
    /// The flag makes them share knocks, so the cap on Discord invites runs too.
    Flood(u8, Option<u64>, bool),
    Revoke(u8),
    Retire(u8),
    RevokeAll,
    Enter(u8, u8),
    Knock(u8, u8, bool),
    /// Fresh invites that ask the host, then many devices that knock through them in turn, so
    /// the cap on all knocks runs too. The first token, the first device and how many.
    Crowd(u8, u8, u8),
    Admit(u8),
    Deny(u8),
    Cancel(u8),
    Tick,
    Kick(u8),
    Leave(u8),
    SetKnown(u32),
    SetApproval(u8, bool),
}

/// Devices the operations pick from: enough that a device finds every place taken by others,
/// with some of them members or known, who do not knock.
const DEVICES: u8 = 2 * MAX_KNOCKS as u8;
// `SetKnown` picks devices by the bits of a `u32`.
const _: () = assert!(DEVICES <= 32);

/// Invites a crowd knocks through: one more than it takes to fill every place.
const CROWD_DOORS: u8 = (MAX_KNOCKS / MAX_KNOCKS_PER_INVITE) as u8 + 1;

/// A crowd as the invites and knocks it stands for, so the gate is checked after each one. Any
/// other step as it is.
fn steps((dt, op): (i64, Op)) -> Vec<(i64, Op)> {
    let Op::Crowd(t, p, n) = op else {
        return vec![(dt, op)];
    };
    let doors = (0..CROWD_DOORS).map(|i| Op::Create(t + i, None, None, true, false));
    let knocks = (0..n).map(|i| Op::Knock(t + i % CROWD_DOORS, (p + i) % DEVICES, false));
    std::iter::once(dt)
        .chain(std::iter::repeat(0))
        .zip(doors.chain(knocks))
        .collect()
}

fn arb_op() -> impl Strategy<Value = (i64, Op)> {
    let ttl = prop_oneof![Just(None), Just(Some(MIN_INVITE_TTL_MS)), Just(Some(HOUR))];
    let uses = prop_oneof![Just(None), Just(Some(1u16)), Just(Some(2u16))];
    let flood_ttl = prop_oneof![Just(None), Just(Some(MIN_INVITE_TTL_MS))];
    let op = prop_oneof![
        2 => (0u8..8, ttl, uses, any::<bool>(), any::<bool>())
            .prop_map(|(t, ttl, u, a, sh)| Op::Create(t, ttl, u, a, sh)),
        1 => (1u8..40, flood_ttl, any::<bool>()).prop_map(|(n, ttl, sh)| Op::Flood(n, ttl, sh)),
        1 => (0u8..12).prop_map(Op::Revoke),
        1 => (0u8..12).prop_map(Op::Retire),
        1 => Just(Op::RevokeAll),
        3 => (0u8..10, 0..DEVICES).prop_map(|(t, p)| Op::Enter(t, p)),
        3 => (0u8..10, 0..DEVICES, prop::bool::weighted(0.1))
            .prop_map(|(t, p, b)| Op::Knock(t, p, b)),
        1 => (10u8..240, 0..DEVICES, 1..=DEVICES).prop_map(|(t, p, n)| Op::Crowd(t, p, n)),
        1 => (0u8..10).prop_map(Op::Admit),
        2 => (0u8..10).prop_map(Op::Deny),
        1 => (0u8..10).prop_map(Op::Cancel),
        1 => Just(Op::Tick),
        1 => (0..DEVICES).prop_map(Op::Kick),
        1 => (0..DEVICES).prop_map(Op::Leave),
        1 => any::<u32>().prop_map(Op::SetKnown),
        1 => (0u8..12, any::<bool>()).prop_map(|(i, on)| Op::SetApproval(i, on)),
    ];
    let dt = prop_oneof![
        Just(0i64),
        0i64..90_000,
        Just(HOUR as i64),
        Just(DENY_COOLDOWN_MS as i64),
        Just(-(HOUR as i64)),
    ];
    (dt, op)
}

/// The seed of the gate's two properties. It is fixed, so a commit runs the same cases every
/// time and a rare find never fails a change that did not cause it. `PROPTEST_RNG_SEED` runs
/// others, as `.github/workflows/gate-fuzz.yml` does each night.
const GATE_SEED: u64 = 1;

/// `cases` cases from [`GATE_SEED`], unless proptest's own variables say otherwise. Prints what
/// replays the run, which the test harness shows when the property fails.
fn gate_config(cases: u32) -> ProptestConfig {
    let config = contextualize_config(ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(GATE_SEED),
        ..ProptestConfig::default()
    });
    eprintln!(
        "replay with PROPTEST_RNG_SEED={} PROPTEST_CASES={}",
        config.rng_seed, config.cases
    );
    config
}

proptest! {
    #![proptest_config(gate_config(512))]
    /// Drives random operations at random times, with the clock sometimes stepping back. Every
    /// answer must match the model, and the gate's knocks, uses and admitted devices must stay
    /// equal to the model's after every step.
    #[test]
    fn the_gate_matches_its_model(ops in proptest::collection::vec(arb_op(), 1..200)) {
        let mut g = Gate::default();
        let mut m = Model::default();
        let mut now = T0;
        let mut flood = 0u32;
        for (dt, op) in ops.into_iter().flat_map(steps) {
            now = now.saturating_add_signed(dt);
            let creates = match &op {
                Op::Create(t, ttl, uses, approval, shared) => {
                    let p = InvitePolicy { shared_knocks: *shared, ..policy(*ttl, *uses, *approval) };
                    vec![(tok(*t), p)]
                }
                Op::Flood(n, ttl, shared) => (0..*n)
                    .map(|_| {
                        flood += 1;
                        // Bytes that differ, so no flood token equals a `tok`.
                        let mut b = [0xee; 16];
                        b[..4].copy_from_slice(&flood.to_le_bytes());
                        let p = InvitePolicy { shared_knocks: *shared, ..policy(*ttl, None, false) };
                        (InviteToken(b), p)
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for (token, p) in creates {
                m.clock = m.clock.max(now);
                let expected = m.create(&token, p.shared_knocks);
                let made = g.create(token, p, None, now);
                prop_assert_eq!(made.map(|_| ()), expected);
                if let Ok(id) = made {
                    m.invites.push(MInvite {
                        id, token, policy: p, created: m.clock, uses: 0, revoked: false,
                    });
                }
            }
            match op {
                Op::Create(..) | Op::Flood(..) => {}
                Op::Crowd(..) => unreachable!("steps takes it apart"),
                Op::Revoke(i) => {
                    if let Some(r) = m.invites.get_mut(i as usize) {
                        r.revoked = true;
                        let id = r.id;
                        let gone = g.revoke(id, &m.members);
                        prop_assert_eq!(ids(&gone), m.drop_knocks(|k| k.2 == id));
                        let members = m.members.clone();
                        m.admitted.retain(|(p, via, _)| *via != id || members.contains(p));
                    }
                }
                Op::Retire(i) => {
                    if (i as usize) < m.invites.len() {
                        m.clock = m.clock.max(now);
                    }
                    let clock = m.clock;
                    if let Some(r) = m.invites.get_mut(i as usize) {
                        let left = clock.saturating_sub(r.created);
                        r.policy.ttl_ms = Some(r.policy.ttl_ms.map_or(left, |t| t.min(left)));
                        prop_assert!(g.retire(r.id, now));
                    }
                }
                Op::RevokeAll => {
                    let gone = g.revoke_all(&m.members);
                    prop_assert_eq!(ids(&gone), m.drop_knocks(|_| true));
                    m.invites.iter_mut().for_each(|r| r.revoked = true);
                    let members = m.members.clone();
                    m.admitted.retain(|(p, _, _)| members.contains(p));
                }
                Op::Enter(t, p) => {
                    m.clock = m.clock.max(now);
                    let list = g.door_list(&m.members);
                    let door = g.enter(&tok(t), peer(p), None, &m.members, now);
                    prop_assert_eq!(door, m.door(&tok(t), peer(p)));
                    // From the same state at the same time, the door list turns away exactly
                    // those the gate turns away, for the same reason.
                    prop_assert_eq!(list.check(&tok(t), &peer(p), None, now), door.map(|_| ()));
                    // Only a live invite lets anyone in or knock.
                    if let Ok(Door::Join(id) | Door::Knock(id)) = door {
                        prop_assert_eq!(status(&g, id, now), InviteStatus::Live);
                    }
                    let via = match door {
                        Ok(Door::Join(id)) => Some(Some(id)),
                        Ok(Door::Rejoin) => Some(None),
                        _ => None,
                    };
                    if let Some(via) = via {
                        prop_assert_eq!(ids(&g.joined(peer(p), via, None)), m.joined(peer(p), via));
                    }
                }
                Op::Knock(t, p, bad_name) => {
                    // As the host does: ask the gate, then knock if it says so.
                    m.clock = m.clock.max(now);
                    let door = g.enter(&tok(t), peer(p), None, &m.members, now);
                    prop_assert_eq!(door, m.door(&tok(t), peer(p)));
                    if let Ok(Door::Knock(id)) = door {
                        prop_assert_eq!(status(&g, id, now), InviteStatus::Live);
                        let expected = m.knock(peer(p), id, bad_name);
                        let name = if bad_name { "" } else { "x" };
                        match g.knock(peer(p), name.into(), id, now) {
                            Ok((k, replaced)) => {
                                prop_assert_eq!(expected, Ok(()));
                                let old = m.knocks.iter().find(|k| k.1 == peer(p)).map(|k| k.0);
                                prop_assert_eq!(replaced.map(|r| r.id), old);
                                m.knocks.retain(|k| k.1 != peer(p));
                                m.knocks.push((k, peer(p), id, m.clock + KNOCK_TIMEOUT_MS));
                            }
                            Err(e) => prop_assert_eq!(expected, Err(e)),
                        }
                    }
                }
                Op::Admit(i) => {
                    if let Some(&(k, p, via, _)) = m.knocks.get(i as usize) {
                        prop_assert_eq!(g.admit(k).map(|k| k.peer), Some(p));
                        m.knocks.remove(i as usize);
                        if !m.known.contains(&p) {
                            m.known.push(p);
                        }
                        prop_assert_eq!(ids(&g.joined(p, Some(via), None)), m.joined(p, Some(via)));
                    }
                }
                Op::Deny(i) => {
                    if let Some(&(k, p, _, _)) = m.knocks.get(i as usize) {
                        m.clock = m.clock.max(now);
                        prop_assert_eq!(g.deny(k, now).map(|k| k.peer), Some(p));
                        m.knocks.remove(i as usize);
                        m.denied.retain(|d| d.0 != p);
                        m.denied.push((p, m.clock + DENY_COOLDOWN_MS));
                    }
                }
                Op::Cancel(i) => {
                    if let Some(&(k, p, _, _)) = m.knocks.get(i as usize) {
                        prop_assert_eq!(g.cancel(k).map(|k| k.peer), Some(p));
                        m.knocks.remove(i as usize);
                    }
                }
                Op::Tick => {
                    m.clock = m.clock.max(now);
                    let clock = m.clock;
                    prop_assert_eq!(ids(&g.tick(now)), m.drop_knocks(|k| clock >= k.3));
                }
                Op::Kick(p) => {
                    g.kicked(peer(p));
                    m.admitted.retain(|a| a.0 != peer(p));
                    m.known.retain(|k| *k != peer(p));
                    m.members.retain(|k| *k != peer(p));
                    if !m.kicked.contains(&peer(p)) {
                        m.kicked.push(peer(p));
                    }
                }
                Op::Leave(p) => m.members.retain(|k| *k != peer(p)),
                Op::SetApproval(i, on) => {
                    if let Some(r) = m.invites.get_mut(i as usize) {
                        r.policy.approval = on;
                        let id = r.id;
                        prop_assert!(g.set_approval(id, on, &m.members));
                        if on {
                            let members = m.members.clone();
                            m.admitted.retain(|&(p, via, vouched)| {
                                via != id || vouched || members.contains(&p)
                            });
                        }
                    }
                }
                Op::SetKnown(mask) => {
                    let known: Vec<_> = (0..DEVICES).filter(|b| mask & (1 << b) != 0).map(peer).collect();
                    g.set_known(known.clone());
                    m.known = known;
                }
            }
            // Uses stay within their limit and equal the model's.
            for info in g.invites(now) {
                prop_assert!(info.max_uses.is_none_or(|max| info.uses <= max));
                prop_assert_eq!(info.uses, m.invites[m.index(info.id)].uses);
            }
            // The knocks are the model's, within both caps, one per device, none through a
            // revoked invite.
            // The model has no friends door, so every knock is through an invite.
            let ks: Vec<_> = g.knocks().iter().map(|k| (k.id, k.peer, k.via.invite().unwrap(), k.deadline_ms)).collect();
            prop_assert_eq!(&ks, &m.knocks);
            prop_assert!(ks.len() <= MAX_KNOCKS);
            let infos = g.invites(now);
            for (i, k) in ks.iter().enumerate() {
                prop_assert!(ks[i + 1..].iter().all(|o| o.1 != k.1));
                prop_assert!(ks.iter().filter(|o| o.2 == k.2).count() <= MAX_KNOCKS_PER_INVITE);
                // Invites that share knocks are one door, with one cap for all of them.
                let shares = |id| m.invites[m.index(id)].policy.shared_knocks;
                prop_assert!(!shares(k.2) || ks.iter().filter(|o| shares(o.2)).count() <= MAX_KNOCKS_PER_INVITE);
                // Its invite is still in the table, and not revoked.
                let info = infos.iter().find(|i| i.id == k.2);
                prop_assert!(info.is_some_and(|i| i.status != InviteStatus::Revoked));
                // A member is never waiting at the door.
                prop_assert!(!m.members.contains(&k.1));
            }
            // The table stays within its caps.
            prop_assert!(infos.len() <= MAX_INVITE_RECORDS);
            prop_assert!(infos.iter().filter(|i| i.status == InviteStatus::Live).count() <= MAX_LIVE_INVITES + MAX_LIVE_SHARED);
            // The same devices are admitted and known.
            for p in 0..DEVICES {
                let admitted = m.admitted.iter().any(|a| a.0 == peer(p));
                prop_assert_eq!(g.is_admitted(&peer(p)), admitted);
            }
            let mut known = g.known();
            known.sort();
            let mut expected = m.known.clone();
            expected.sort();
            prop_assert_eq!(known, expected);
        }
    }
}

/// The input CI shrank on 2026-12-08 (#135), by value: its seed in `proptest-regressions` stands
/// for it only while `arb_op` stays as it is. Three invites share knocks and four devices wait
/// through them. The gate refused the fifth, and the model, which counted each invite alone, let
/// it in. The input's four `Enter` steps changed nothing, so they are left out.
#[test]
fn the_gate_and_its_model_refuse_a_fifth_knock_through_invites_that_share_knocks() {
    let mut g = Gate::default();
    let mut m = Model::default();
    let shared = |ttl_ms| InvitePolicy {
        shared_knocks: true,
        ..policy(ttl_ms, None, true)
    };
    // The clock steps back an hour, then on by ten minutes.
    let (back, later) = (T0 - HOUR, T0 - HOUR + 600_000);
    for (now, t, p, want) in [
        (T0, 0xee, InvitePolicy::OPEN, Ok(())),
        (T0, 0, shared(None), Ok(())),
        (back, 6, shared(Some(HOUR)), Ok(())),
        (later, 2, shared(Some(HOUR)), Ok(())),
        (later, 0, InvitePolicy::OPEN, Err(InviteError::Duplicate)),
    ] {
        m.clock = m.clock.max(now);
        assert_eq!(m.create(&tok(t), p.shared_knocks), want, "model, token {t}");
        let made = g.create(tok(t), p, None, now);
        assert_eq!(made.map(|_| ()), want, "gate, token {t}");
        if let Ok(id) = made {
            m.invites.push(MInvite {
                id,
                token: tok(t),
                policy: p,
                created: m.clock,
                uses: 0,
                revoked: false,
            });
        }
    }
    for (t, p, want) in [
        (0, 1, Ok(())),
        (6, 4, Ok(())),
        (2, 2, Ok(())),
        (0, 3, Ok(())),
        (0, 0, Err(Refusal::TooManyKnocks)),
    ] {
        let door = g.enter(&tok(t), peer(p), None, &[], later);
        assert_eq!(door, m.door(&tok(t), peer(p)));
        let Ok(Door::Knock(id)) = door else {
            panic!("device {p} must knock, not {door:?}");
        };
        assert_eq!(m.knock(peer(p), id, false), want, "model, device {p}");
        let knock = g.knock(peer(p), "x".into(), id, later);
        if let Ok((k, _)) = &knock {
            m.knocks.push((*k, peer(p), id, T0 + KNOCK_TIMEOUT_MS));
        }
        assert_eq!(knock.map(|_| ()), want, "gate, device {p}");
    }
    assert_eq!(g.knocks().len(), MAX_KNOCKS_PER_INVITE);
}

// Friends walk in (`docs/design/discord-friends.md`, Part 2).

const BIX: u64 = 4_200;
const WEEK: u64 = 7 * 24 * HOUR;

/// A checked pass that says the Discord account `discord` holds device `peer(n)`.
fn pass(discord: u64, n: u8) -> VerifiedPass {
    VerifiedPass::for_test(discord, peer(n), T0 + WEEK)
}

/// A gate whose host has "Friends can walk in" on, with these Discord friends.
fn gate_with_friends(friends: &[u64]) -> Gate {
    let mut g = Gate::default();
    g.set_friends(walk_in(Some(friends.to_vec())));
    g
}

fn room_of(n: usize) -> Vec<PeerId> {
    (0..n).map(|i| peer(100 + i as u8)).collect()
}

#[test]
fn a_friend_walks_in_with_no_link_and_uses_nothing() {
    let mut g = gate_with_friends(&[BIX]);
    let link = make(&mut g, 1, policy(None, Some(1), false));
    let p = pass(BIX, 7);
    // No link at all: the token matches nothing.
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Ok(Door::Friend)
    );
    // A dead link changes nothing for a friend.
    g.revoke(link, &[]);
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Ok(Door::Friend)
    );
    assert!(g.joined(peer(7), None, None).is_empty());
    assert_eq!(g.invites(T0)[0].uses, 0);
    assert!(!g.is_admitted(&peer(7)), "it comes back through its pass");
    assert!(g.known().is_empty(), "a friend is not a known device");
}

#[test]
fn a_friend_is_known_on_every_device_it_signs_in_on() {
    let mut g = gate_with_friends(&[BIX]);
    for n in [7, 8] {
        assert_eq!(
            g.enter(&tok(99), peer(n), Some(&pass(BIX, n)), &[], T0),
            Ok(Door::Friend)
        );
    }
}

#[test]
fn a_friend_skips_the_knock_of_an_always_ask_invite_and_anyone_else_knocks() {
    let mut g = gate_with_friends(&[BIX]);
    let discord = InvitePolicy {
        always_ask: true,
        shared_knocks: true,
        ..ASK
    };
    let id = make(&mut g, 1, discord);
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Friend)
    );
    // Signed in, but not a friend of this host.
    assert_eq!(
        g.enter(&tok(1), peer(8), Some(&pass(BIX + 1, 8)), &[], T0),
        Ok(Door::Knock(id))
    );
    assert_eq!(
        g.enter(&tok(1), peer(9), None, &[], T0),
        Ok(Door::Knock(id))
    );
}

#[test]
fn a_full_room_refuses_a_friend_at_once_and_tells_no_one_else() {
    let mut g = gate_with_friends(&[BIX]);
    let id = make(&mut g, 1, ASK);
    let full = room_of(MAX_MEMBERS);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &full, T0),
        Err(Refusal::Full)
    );
    assert_eq!(Refusal::Full.reject(), Some(Reject::RoomFull));
    assert_eq!(
        g.enter(
            &tok(99),
            peer(7),
            Some(&pass(BIX, 7)),
            &room_of(MAX_MEMBERS - 1),
            T0
        ),
        Ok(Door::Friend)
    );
    // A stranger learns nothing: no word without a link, and a knock with one.
    assert_eq!(
        g.enter(&tok(99), peer(8), None, &full, T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(1), peer(8), None, &full, T0),
        Ok(Door::Knock(id))
    );
    // A friend who is a member already takes its own seat back.
    let mut with_bix = room_of(MAX_MEMBERS - 1);
    with_bix.push(peer(7));
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &with_bix, T0),
        Ok(Door::Rejoin)
    );
}

#[test]
fn a_kicked_friend_knocks_through_a_link_and_gets_nothing_without_one() {
    let mut g = gate_with_friends(&[BIX]);
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    g.kicked(peer(7));
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Ok(Door::Knock(open))
    );
    // The kick binds the account at the friend door: the friend's other computer does not
    // walk in either. Through a link it is one more device, with or without its pass.
    let other = pass(BIX, 8);
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&other), &[], T0),
        Err(Refusal::Unknown)
    );
    for p in [Some(&other), None] {
        assert_eq!(g.enter(&tok(1), peer(8), p, &[], T0), Ok(Door::Join(open)));
    }
    // Another friend is not touched.
    g.set_friends(walk_in(Some(vec![BIX, BIX + 1])));
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&pass(BIX + 1, 9)), &[], T0),
        Ok(Door::Friend)
    );
    // The host admits the knock, and the mark clears for the account.
    let (k, _) = g.knock(peer(7), "bix".into(), open, T0).unwrap();
    g.admit(k).unwrap();
    g.joined(peer(7), Some(open), None);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Ok(Door::Rejoin)
    );
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&other), &[], T0),
        Ok(Door::Friend)
    );
}

#[test]
fn nothing_a_member_sends_takes_back_the_account_it_is_kicked_as() {
    let mut g = gate_with_friends(&[BIX, BIX + 1]);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    // It reconnects signed out, then as another account, while it is a member.
    assert_eq!(
        g.enter(&tok(99), peer(7), None, &[peer(7)], T0),
        Ok(Door::Rejoin)
    );
    let second = pass(BIX + 1, 7);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&second), &[peer(7)], T0),
        Ok(Door::Rejoin)
    );
    g.joined(peer(7), None, None);
    g.kicked(peer(7));
    // Both accounts the device proved are shut out of the friend door, on any device.
    for (account, device) in [(BIX, 8), (BIX + 1, 9)] {
        assert_eq!(
            g.enter(
                &tok(99),
                peer(device),
                Some(&pass(account, device)),
                &[],
                T0
            ),
            Err(Refusal::Unknown)
        );
    }
}

#[test]
fn only_the_hosts_admit_lets_a_kicked_account_walk_in_again() {
    let mut g = gate_with_friends(&[BIX]);
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    // The friend's phone and laptop are both in the room, and the host kicks the phone.
    for n in [7, 8] {
        assert_eq!(
            g.enter(&tok(99), peer(n), Some(&pass(BIX, n)), &[], T0),
            Ok(Door::Friend)
        );
        g.joined(peer(n), None, None);
    }
    g.kicked(peer(7));
    // The laptop's connection drops and comes back, and it joins again through a link.
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[peer(8)], T0),
        Ok(Door::Rejoin)
    );
    g.joined(peer(8), None, None);
    g.joined(peer(8), Some(open), None);
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&pass(BIX, 9)), &[], T0),
        Err(Refusal::Unknown),
        "no join clears the kick"
    );
    // A knock the host admits does, even from a device that knocked signed out.
    let (k, _) = g.knock(peer(7), "bix".into(), open, T0).unwrap();
    g.admit(k).unwrap();
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&pass(BIX, 9)), &[], T0),
        Ok(Door::Friend)
    );
}

#[test]
fn admitting_someone_elses_knock_does_not_forgive_a_kicked_account() {
    let mut g = gate_with_friends(&[BIX]);
    let ask = make(&mut g, 1, ASK);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    g.kicked(peer(7));
    // Cy's device is waiting. Then the kicked friend signs in on it and dials once.
    let (cy, _) = g.knock(peer(8), "cy".into(), ask, T0).unwrap();
    assert!(!g.knocks()[0].kicked_before);
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
    g.admit(cy).unwrap();
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&pass(BIX, 9)), &[], T0),
        Err(Refusal::Unknown)
    );
    // A knock from a device that had proved the kicked account says so on its card, and
    // admitting that one forgives the account.
    let (bix, _) = g.knock(peer(8), "bix".into(), ask, T0).unwrap();
    assert!(g.knocks()[0].kicked_before);
    g.admit(bix).unwrap();
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&pass(BIX, 9)), &[], T0),
        Ok(Door::Friend)
    );
}

#[test]
fn an_account_first_shown_after_the_kick_or_the_denial_is_bound_too() {
    let mut g = gate_with_friends(&[BIX, BIX + 1]);
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    let ask = make(&mut g, 2, ASK);
    // Device 7 joined through a link, signed out, and was kicked. Then it shows its pass.
    g.joined(peer(7), Some(open), None);
    g.kicked(peer(7));
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
    // Device 5 knocked signed out and was denied. Its account waits out the same cooldown.
    let (k, _) = g.knock(peer(5), "cy".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    let late = T0 + DENY_COOLDOWN_MS - 1;
    assert_eq!(
        g.enter(&tok(99), peer(5), Some(&pass(BIX + 1, 5)), &[], late),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(99), peer(6), Some(&pass(BIX + 1, 6)), &[], late),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(99), peer(6), Some(&pass(BIX + 1, 6)), &[], late + 1),
        Ok(Door::Friend)
    );
}

#[test]
fn an_older_denial_never_shortens_a_newer_one_of_the_same_account() {
    let mut g = gate_with_friends(&[BIX]);
    let ask = make(&mut g, 1, ASK);
    let later = T0 + 9 * 60_000;
    // Two devices knock signed out and are denied, nine minutes apart.
    let (k, _) = g.knock(peer(5), "a".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    let (k, _) = g.knock(peer(6), "b".into(), ask, later).unwrap();
    g.deny(k, later).unwrap();
    // The later one shows the account first, then the earlier one.
    for n in [6, 5] {
        assert_eq!(
            g.enter(&tok(99), peer(n), Some(&pass(BIX, n)), &[], later),
            Err(Refusal::Unknown)
        );
    }
    let p = pass(BIX, 8);
    assert_eq!(
        g.enter(
            &tok(99),
            peer(8),
            Some(&p),
            &[],
            later + DENY_COOLDOWN_MS - 1
        ),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&p), &[], later + DENY_COOLDOWN_MS),
        Ok(Door::Friend)
    );
}

#[test]
fn a_kicked_device_cannot_flush_its_kick_by_proving_more_accounts() {
    let mut g = gate_with_friends(&[BIX]);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    g.kicked(peer(7));
    for n in 0..2 * MAX_DEVICES as u64 {
        let other = VerifiedPass::for_test(9_000 + n, peer(7), T0 + WEEK);
        let _ = g.enter(&tok(99), peer(7), Some(&other), &[], T0);
    }
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_denied_device_cannot_flush_its_denial_by_proving_more_accounts() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    g.set_friends(walk_in(Some(vec![BIX])));
    for n in 0..2 * MAX_DEVICES as u64 {
        let other = VerifiedPass::for_test(9_000 + n, peer(7), T0 + WEEK);
        let _ = g.enter(&tok(99), peer(7), Some(&other), &[], T0);
    }
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_waiting_guest_cannot_take_back_its_account_before_the_host_denies_it() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    assert_eq!(
        g.enter(&tok(1), peer(7), None, &[], T0),
        Ok(Door::Knock(ask))
    );
    g.deny(k, T0).unwrap();
    g.set_friends(walk_in(Some(vec![BIX])));
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_flood_of_passes_does_not_make_the_gate_forget_whose_device_it_kicks() {
    let mut g = gate_with_friends(&[BIX]);
    make(&mut g, 1, InvitePolicy::OPEN);
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    // Other signed-in devices arrive, far more than the gate remembers, while 7 is a member.
    let flood = |n: u16| {
        PeerId(
            [[200; 30].as_slice(), &n.to_be_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        )
    };
    for n in 0..2 * MAX_DEVICES as u16 {
        let stranger = VerifiedPass::for_test(9_000 + u64::from(n), flood(n), T0 + WEEK);
        let _ = g.enter(&tok(1), flood(n), Some(&stranger), &[peer(7)], T0);
    }
    g.kicked(peer(7));
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&pass(BIX, 8)), &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_friend_with_a_link_that_lets_it_join_uses_the_link() {
    let mut g = gate_with_friends(&[BIX]);
    let one = make(&mut g, 1, policy(None, Some(1), false));
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Ok(Door::Join(one))
    );
    g.joined(peer(7), Some(one), None);
    // The one-person link is used up, so whoever else holds it gets nothing.
    assert_eq!(
        g.enter(&tok(1), peer(8), None, &[], T0),
        Err(Refusal::UsedUp)
    );
    // A known friend through a link with approval is vouched, as with no pass, and so keeps
    // its way back when friends stop walking in.
    let ask = make(&mut g, 2, ASK);
    g.set_known([peer(9)]);
    let known = pass(BIX, 9);
    assert_eq!(
        g.enter(&tok(2), peer(9), Some(&known), &[], T0),
        Ok(Door::Join(ask))
    );
    g.joined(peer(9), Some(ask), None);
    g.set_friends(walk_in(None));
    assert!(g.retire(ask, T0));
    assert_eq!(
        g.enter(&tok(99), peer(9), Some(&known), &[], T0),
        Ok(Door::Rejoin)
    );
}

#[test]
fn a_denied_friend_is_turned_away_until_the_cooldown_ends() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let p = pass(BIX, 7);
    // The host denied this device before its friends list arrived.
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    g.set_friends(walk_in(Some(vec![BIX])));
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(1), peer(7), Some(&p), &[], T0),
        Err(Refusal::NotAdmitted)
    );
    // The denial binds the account for as long: another of its devices does not walk in.
    let other = pass(BIX, 8);
    assert_eq!(
        g.enter(
            &tok(99),
            peer(8),
            Some(&other),
            &[],
            T0 + DENY_COOLDOWN_MS - 1
        ),
        Err(Refusal::Unknown)
    );
    g.tick(T0 + DENY_COOLDOWN_MS);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0 + DENY_COOLDOWN_MS),
        Ok(Door::Friend)
    );
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&other), &[], T0 + DENY_COOLDOWN_MS),
        Ok(Door::Friend)
    );
}

#[test]
fn with_the_setting_off_a_pass_changes_nothing() {
    let p = pass(BIX, 7);
    let mut off = gate_with_friends(&[BIX]);
    off.set_friends(walk_in(None));
    for mut g in [Gate::default(), off] {
        let ask = make(&mut g, 1, ASK);
        assert_eq!(
            g.enter(&tok(99), peer(7), Some(&p), &[], T0),
            Err(Refusal::Unknown)
        );
        assert_eq!(
            g.enter(&tok(1), peer(7), Some(&p), &[], T0),
            Ok(Door::Knock(ask))
        );
        let list = g.door_list(&[]);
        assert_eq!(
            list.check(&tok(99), &peer(7), Some(&p), T0),
            Err(Refusal::Unknown)
        );
    }
}

#[test]
fn turning_the_setting_off_stops_a_friend_who_left_from_coming_back() {
    let mut g = gate_with_friends(&[BIX]);
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(7), None, None);
    g.set_friends(walk_in(None));
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Err(Refusal::Unknown)
    );
    // Still in the room, it keeps its seat: a member rejoins on its key.
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[peer(7)], T0),
        Ok(Door::Rejoin)
    );
}

#[test]
fn a_guest_with_no_pass_or_a_pass_of_a_stranger_gets_in_as_today() {
    let mut g = gate_with_friends(&[BIX]);
    let ask = make(&mut g, 1, ASK);
    let open = make(&mut g, 2, InvitePolicy::OPEN);
    let stranger = pass(BIX + 1, 7);
    for p in [None, Some(&stranger)] {
        assert_eq!(
            g.enter(&tok(99), peer(7), p, &[], T0),
            Err(Refusal::Unknown)
        );
        assert_eq!(g.enter(&tok(1), peer(7), p, &[], T0), Ok(Door::Knock(ask)));
        assert_eq!(g.enter(&tok(2), peer(7), p, &[], T0), Ok(Door::Join(open)));
    }
    assert_eq!(
        gate_with_friends(&[]).enter(&tok(99), peer(7), Some(&pass(BIX, 7)), &[], T0),
        Err(Refusal::Unknown),
        "signed in with no friends: nobody walks in"
    );
}

#[test]
fn an_expired_pass_does_not_walk_in() {
    let mut g = gate_with_friends(&[BIX]);
    let p = pass(BIX, 7);
    let end = p.expires_at_ms() + CLOCK_SKEW_MS;
    assert_eq!(
        g.door_list(&[]).check(&tok(99), &peer(7), Some(&p), end),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], end - 1),
        Ok(Door::Friend),
        "the same allowance as `Pass::verify`"
    );
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], end),
        Err(Refusal::Unknown)
    );
    // The gate's clock never runs backwards, so an earlier time revives nothing.
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&p), &[], T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn a_friends_pass_for_another_device_does_not_walk_in() {
    let mut g = gate_with_friends(&[BIX]);
    let p = pass(BIX, 7);
    assert_eq!(
        g.enter(&tok(99), peer(8), Some(&p), &[], T0),
        Err(Refusal::Unknown)
    );
    assert_eq!(
        g.door_list(&[]).check(&tok(99), &peer(8), Some(&p), T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn the_door_list_passes_a_friend_to_the_actor_whatever_its_token() {
    let mut g = gate_with_friends(&[BIX]);
    let a = make(&mut g, 1, InvitePolicy::OPEN);
    g.revoke(a, &[]);
    let p = pass(BIX, 7);
    let list = g.door_list(&[]);
    assert_eq!(list.check(&tok(99), &peer(7), Some(&p), T0), Ok(()));
    assert_eq!(list.check(&tok(1), &peer(7), Some(&p), T0), Ok(()));
    assert_eq!(
        list.check(&tok(1), &peer(8), Some(&pass(BIX + 1, 8)), T0),
        Err(Refusal::Revoked)
    );
    assert_eq!(
        list.check(&tok(99), &peer(8), None, T0),
        Err(Refusal::Unknown)
    );
}

#[test]
fn the_friends_list_is_bounded() {
    let mut g = Gate::default();
    g.set_friends(walk_in(Some((0..MAX_FRIENDS as u64 + 1).collect())));
    let last = MAX_FRIENDS as u64;
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(last - 1, 7)), &[], T0),
        Ok(Door::Friend)
    );
    assert_eq!(
        g.enter(&tok(99), peer(7), Some(&pass(last, 7)), &[], T0),
        Err(Refusal::Unknown)
    );
}

// The host invites a friend (`crate::friend_invite`).

fn id(discord: u64) -> DiscordId {
    pass(discord, 1).discord()
}

/// Asks the handshake's list, then the gate, as the host does. The list may turn away only
/// those the gate turns away, for the same reason.
fn arrive(
    g: &mut Gate,
    t: u8,
    n: u8,
    pass: Option<&VerifiedPass>,
    members: &[PeerId],
    now: u64,
) -> Result<Door, Refusal> {
    let checked = g.door_list(members).check(&tok(t), &peer(n), pass, now);
    let door = g.enter(&tok(t), peer(n), pass, members, now);
    if checked.is_err() {
        assert_eq!(checked, door.map(|_| ()));
    }
    door
}

/// BIX arrives on device `n` with a pass for it and no link.
fn bix_dials(g: &mut Gate, n: u8, now: u64) -> Result<Door, Refusal> {
    arrive(g, 99, n, Some(&pass(BIX, n)), &[], now)
}

#[test]
fn an_invited_friend_walks_in_whatever_the_setting_and_the_list_say() {
    for friends in [None, Some(vec![]), Some(vec![BIX])] {
        let mut g = Gate::default();
        let ask = make(&mut g, 1, ASK);
        g.set_friends(walk_in(friends));
        g.invite_friend(id(BIX), &[], T0);
        assert_eq!(g.invited(T0), [id(BIX)]);
        assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
        // Through a link that asks first, too.
        assert_eq!(
            arrive(&mut g, 1, 7, Some(&pass(BIX, 7)), &[], T0),
            Ok(Door::Friend)
        );
        // Signed in, and not invited.
        let cy = pass(BIX + 1, 8);
        assert_eq!(
            arrive(&mut g, 99, 8, Some(&cy), &[], T0),
            Err(Refusal::Unknown)
        );
        assert_eq!(
            arrive(&mut g, 1, 8, Some(&cy), &[], T0),
            Ok(Door::Knock(ask))
        );
    }
}

#[test]
fn an_invite_needs_the_friends_own_pass_in_date() {
    let mut g = Gate::default();
    let p = VerifiedPass::for_test(BIX, peer(7), T0);
    let end = T0 + CLOCK_SKEW_MS;
    g.invite_friend(id(BIX), &[], T0 + 1);
    // No pass, then the friend's own pass replayed from another device.
    for (n, p) in [(7, None), (8, Some(&p))] {
        assert_eq!(arrive(&mut g, 99, n, p, &[], T0 + 1), Err(Refusal::Unknown));
    }
    assert_eq!(
        arrive(&mut g, 99, 7, Some(&p), &[], end - 1),
        Ok(Door::Friend)
    );
    assert_eq!(
        arrive(&mut g, 99, 7, Some(&p), &[], end),
        Err(Refusal::Unknown),
        "the invite stands and the pass has expired"
    );
    assert_eq!(g.invited(end), [id(BIX)]);
}

#[test]
fn an_invite_ends_at_its_expiry_even_between_the_door_and_the_gate() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    let end = T0 + INVITE_TTL_MS;
    let p = pass(BIX, 7);
    let list = g.door_list(&[]);
    assert_eq!(list.check(&tok(99), &peer(7), Some(&p), end - 1), Ok(()));
    assert_eq!(
        list.check(&tok(99), &peer(7), Some(&p), end),
        Err(Refusal::Unknown),
        "a list published while the invite stood"
    );
    assert_eq!(bix_dials(&mut g, 7, end - 1), Ok(Door::Friend));
    assert_eq!(bix_dials(&mut g, 7, end), Err(Refusal::Unknown));
    assert_eq!(g.invited(end), []);
    // The gate's clock never runs backwards.
    assert_eq!(bix_dials(&mut g, 7, T0), Err(Refusal::Unknown));
    assert_eq!(g.invited(T0), []);
}

#[test]
fn a_full_room_refuses_an_invited_friend_and_keeps_the_invite() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    let p = pass(BIX, 7);
    let full = room_of(MAX_MEMBERS);
    assert_eq!(
        arrive(&mut g, 99, 7, Some(&p), &full, T0),
        Err(Refusal::Full)
    );
    // A seat is free.
    assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
}

#[test]
fn an_invited_friend_with_a_link_that_lets_it_join_uses_the_link_and_the_invite() {
    let mut g = Gate::default();
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    g.invite_friend(id(BIX), &[], T0);
    assert_eq!(
        arrive(&mut g, 1, 7, Some(&pass(BIX, 7)), &[], T0),
        Ok(Door::Join(open))
    );
    g.joined(peer(7), Some(open), Some(&pass(BIX, 7)));
    assert_eq!(g.invites(T0)[0].uses, 1);
    assert_eq!(g.invited(T0), []);
    assert_eq!(bix_dials(&mut g, 8, T0), Err(Refusal::Unknown));
}

#[test]
fn the_invite_is_used_up_when_one_device_joins() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    g.invite_friend(id(BIX + 1), &[], T0);
    // Until one is in, any device of the friend's may take it.
    assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
    assert_eq!(bix_dials(&mut g, 8, T0), Ok(Door::Friend));
    g.joined(peer(7), None, Some(&pass(BIX, 7)));
    assert_eq!(g.invited(T0), [id(BIX + 1)], "only their own invite");
    // While the first device is in the room, and after it left.
    let second = pass(BIX, 8);
    for members in [vec![peer(7)], vec![]] {
        assert_eq!(
            arrive(&mut g, 99, 8, Some(&second), &members, T0),
            Err(Refusal::Unknown)
        );
    }
    assert_eq!(bix_dials(&mut g, 7, T0), Err(Refusal::Unknown));
    assert_eq!(
        arrive(&mut g, 99, 7, Some(&pass(BIX, 7)), &[peer(7)], T0),
        Ok(Door::Rejoin),
        "a member takes its own seat back"
    );
}

#[test]
fn an_admitted_knock_uses_up_the_friends_invite() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let p = pass(BIX, 7);
    assert_eq!(
        arrive(&mut g, 1, 7, Some(&p), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    g.invite_friend(id(BIX), &[], T0);
    g.admit(k).unwrap();
    g.joined(peer(7), Some(ask), Some(&pass(BIX, 7)));
    assert_eq!(g.invited(T0), []);
    assert_eq!(bix_dials(&mut g, 8, T0), Err(Refusal::Unknown));
}

/// A gate where friends walk in, and the host kicked BIX on device 7 at `T0`.
fn gate_that_kicked_bix() -> Gate {
    let mut g = gate_with_friends(&[BIX]);
    assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
    g.joined(peer(7), None, Some(&pass(BIX, 7)));
    g.kicked(peer(7));
    assert_eq!(bix_dials(&mut g, 7, T0), Err(Refusal::Unknown));
    g
}

/// The same with a denied knock.
fn gate_that_denied_bix() -> Gate {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let p = pass(BIX, 7);
    assert_eq!(
        arrive(&mut g, 1, 7, Some(&p), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    g.deny(k, T0).unwrap();
    g.set_friends(walk_in(Some(vec![BIX])));
    assert_eq!(bix_dials(&mut g, 7, T0), Err(Refusal::Unknown));
    g
}

#[test]
fn an_invite_forgives_an_earlier_kick_or_denial_for_good() {
    for before in [gate_that_kicked_bix(), gate_that_denied_bix()] {
        // On the device the host turned away, and on another of the friend's.
        for n in [7, 8] {
            let mut g = before.clone();
            let invited = T0 + 1000;
            assert_eq!(bix_dials(&mut g, n, invited), Err(Refusal::Unknown));
            g.invite_friend(id(BIX), &[], invited);
            assert_eq!(bix_dials(&mut g, n, invited), Ok(Door::Friend));
            g.joined(peer(n), None, Some(&pass(BIX, n)));
            // The invite is gone, the denial's 10 minutes are not over, and friends walk in.
            let later = invited + INVITE_TTL_MS;
            assert!(later < T0 + DENY_COOLDOWN_MS);
            assert_eq!(bix_dials(&mut g, n, later), Ok(Door::Friend));
            assert_eq!(bix_dials(&mut g, 9, later), Ok(Door::Friend));
        }
    }
}

#[test]
fn an_invite_forgives_a_device_turned_away_before_it_showed_its_account() {
    let mut kicked = gate_with_friends(&[BIX]);
    let open = make(&mut kicked, 1, InvitePolicy::OPEN);
    kicked.joined(peer(7), Some(open), None);
    kicked.kicked(peer(7));
    let mut denied = gate_with_friends(&[BIX]);
    let ask = make(&mut denied, 1, ASK);
    let (k, _) = denied.knock(peer(7), "bix".into(), ask, T0).unwrap();
    denied.deny(k, T0).unwrap();
    for mut g in [kicked, denied] {
        g.invite_friend(id(BIX), &[], T0 + 1);
        assert_eq!(bix_dials(&mut g, 7, T0 + 1), Ok(Door::Friend));
        g.joined(peer(7), None, Some(&pass(BIX, 7)));
        let later = T0 + 1 + INVITE_TTL_MS;
        assert_eq!(bix_dials(&mut g, 7, later), Ok(Door::Friend));
        assert_eq!(bix_dials(&mut g, 8, later), Ok(Door::Friend));
    }
}

#[test]
fn a_kick_after_the_invite_shuts_the_door_again() {
    let mut g = gate_that_kicked_bix();
    g.invite_friend(id(BIX), &[], T0 + 1);
    assert_eq!(bix_dials(&mut g, 7, T0 + 1), Ok(Door::Friend));
    g.joined(peer(7), None, Some(&pass(BIX, 7)));
    // Invited once more for their laptop, then kicked.
    g.invite_friend(id(BIX), &[], T0 + 2);
    g.kicked(peer(7));
    assert_eq!(g.invited(T0 + 2), []);
    for n in [7, 8] {
        assert_eq!(bix_dials(&mut g, n, T0 + 2), Err(Refusal::Unknown));
    }
    // The host may change its mind again.
    g.invite_friend(id(BIX), &[], T0 + 3);
    assert_eq!(bix_dials(&mut g, 7, T0 + 3), Ok(Door::Friend));
}

#[test]
fn a_denial_after_the_invite_drops_it() {
    let mut g = Gate::default();
    let ask = make(&mut g, 1, ASK);
    let p = pass(BIX, 7);
    assert_eq!(
        arrive(&mut g, 1, 7, Some(&p), &[], T0),
        Ok(Door::Knock(ask))
    );
    let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
    g.invite_friend(id(BIX), &[], T0);
    g.deny(k, T0 + 1).unwrap();
    assert_eq!(g.invited(T0 + 1), []);
    for n in [7, 8] {
        assert_eq!(bix_dials(&mut g, n, T0 + 1), Err(Refusal::Unknown));
    }
}

/// The friend hides who they are, is turned away, and only then shows the invited account.
#[test]
fn a_device_turned_away_since_the_invite_cannot_take_it_up() {
    let mut kicked = Gate::default();
    let open = make(&mut kicked, 1, InvitePolicy::OPEN);
    kicked.invite_friend(id(BIX), &[], T0);
    assert_eq!(
        arrive(&mut kicked, 1, 7, None, &[], T0),
        Ok(Door::Join(open))
    );
    kicked.joined(peer(7), Some(open), None);
    kicked.kicked(peer(7));
    let mut denied = Gate::default();
    let ask = make(&mut denied, 1, ASK);
    denied.invite_friend(id(BIX), &[], T0);
    let (k, _) = denied.knock(peer(7), "x".into(), ask, T0).unwrap();
    denied.deny(k, T0).unwrap();
    for mut g in [kicked, denied] {
        assert_eq!(bix_dials(&mut g, 7, T0 + 1), Err(Refusal::Unknown));
        // Now the host's word is known to be about this account.
        assert_eq!(g.invited(T0 + 1), []);
        assert_eq!(bix_dials(&mut g, 8, T0 + 1), Err(Refusal::Unknown));
    }
}

#[test]
fn an_invite_forgives_no_one_else() {
    let mut g = gate_that_kicked_bix();
    // Cy was kicked too, and only BIX is invited.
    let cy = |n| pass(BIX + 1, n);
    g.set_friends(walk_in(Some(vec![BIX, BIX + 1])));
    assert_eq!(
        arrive(&mut g, 99, 5, Some(&cy(5)), &[], T0),
        Ok(Door::Friend)
    );
    g.joined(peer(5), None, Some(&cy(5)));
    g.kicked(peer(5));
    g.invite_friend(id(BIX), &[], T0 + 1);
    assert_eq!(bix_dials(&mut g, 7, T0 + 1), Ok(Door::Friend));
    // On Cy's own device, on a new one, and signed in on the device BIX was let in on.
    for n in [5, 6, 7] {
        assert_eq!(
            arrive(&mut g, 99, n, Some(&cy(n)), &[], T0 + 1),
            Err(Refusal::Unknown)
        );
    }
}

/// A device BIX signed in on once is not BIX. Whoever else takes a seat on it, signed in as
/// someone else or signed out, uses the invite up and lifts neither BIX's kick nor denial.
#[test]
fn someone_elses_seat_on_the_friends_device_forgives_the_friend_nothing() {
    let cy = pass(BIX + 1, 8);
    for before in [gate_that_kicked_bix(), gate_that_denied_bix()] {
        for who in [Some(&cy), None] {
            let mut g = before.clone();
            let open = make(&mut g, 2, InvitePolicy::OPEN);
            assert_eq!(bix_dials(&mut g, 8, T0), Err(Refusal::Unknown));
            g.invite_friend(id(BIX), &[], T0 + 1);
            assert_eq!(arrive(&mut g, 2, 8, who, &[], T0 + 1), Ok(Door::Join(open)));
            g.joined(peer(8), Some(open), who);
            assert_eq!(g.invited(T0 + 1), []);
            for n in [7, 9] {
                assert_eq!(bix_dials(&mut g, n, T0 + 1), Err(Refusal::Unknown));
            }
        }
    }
}

#[test]
fn an_invited_friend_admitted_through_a_knock_is_forgiven() {
    for mut g in [gate_that_kicked_bix(), gate_that_denied_bix()] {
        let ask = make(&mut g, 2, ASK);
        let p = pass(BIX, 8);
        assert_eq!(
            arrive(&mut g, 2, 8, Some(&p), &[], T0),
            Ok(Door::Knock(ask))
        );
        let (k, _) = g.knock(peer(8), "bix".into(), ask, T0).unwrap();
        g.invite_friend(id(BIX), &[], T0 + 1);
        g.admit(k).unwrap();
        g.joined(peer(8), Some(ask), Some(&p));
        assert_eq!(g.invited(T0 + 1), []);
        assert_eq!(bix_dials(&mut g, 9, T0 + 1), Ok(Door::Friend));
    }
}

#[test]
fn an_invite_taken_back_or_never_used_forgives_nothing() {
    let mut g = gate_that_kicked_bix();
    g.invite_friend(id(BIX), &[], T0 + 1);
    g.uninvite_friend(id(BIX));
    assert_eq!(g.invited(T0 + 1), []);
    assert_eq!(bix_dials(&mut g, 7, T0 + 1), Err(Refusal::Unknown));
    g.invite_friend(id(BIX), &[], T0 + 2);
    assert_eq!(
        bix_dials(&mut g, 7, T0 + 2 + INVITE_TTL_MS),
        Err(Refusal::Unknown)
    );
}

#[test]
fn turning_off_every_link_ends_the_friend_invites() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
    g.revoke_all(&[]);
    assert_eq!(g.invited(T0), []);
    assert_eq!(bix_dials(&mut g, 7, T0), Err(Refusal::Unknown));
}

/// The invited friend is let through, or meets a full room, and never gets a seat.
#[test]
fn an_invited_friend_who_never_got_a_seat_is_forgiven_nothing() {
    let mut unseen = gate_with_friends(&[BIX]);
    let open = make(&mut unseen, 1, InvitePolicy::OPEN);
    unseen.joined(peer(7), Some(open), None);
    unseen.kicked(peer(7));
    let turned_away = [gate_that_kicked_bix(), gate_that_denied_bix(), unseen];
    for (before, seats) in turned_away.iter().flat_map(|g| [(g, 0), (g, MAX_MEMBERS)]) {
        let mut g = before.clone();
        g.invite_friend(id(BIX), &[], T0 + 1);
        let want = if seats == 0 {
            Ok(Door::Friend)
        } else {
            Err(Refusal::Full)
        };
        // The marks change nothing while the invite stands, however often the friend tries.
        for _ in 0..2 {
            let p = pass(BIX, 7);
            let door = arrive(&mut g, 99, 7, Some(&p), &room_of(seats), T0 + 1);
            assert_eq!(door, want);
        }
        let later = T0 + 1 + INVITE_TTL_MS;
        for n in [7, 8] {
            assert_eq!(bix_dials(&mut g, n, later), Err(Refusal::Unknown));
        }
    }
}

#[test]
fn an_invited_friend_who_never_got_a_seat_lifts_no_one_elses_kick() {
    let cy = pass(BIX + 1, 7);
    let mut g = gate_with_friends(&[BIX + 1]);
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    // Cy was kicked on the computer they share with BIX.
    assert_eq!(arrive(&mut g, 99, 7, Some(&cy), &[], T0), Ok(Door::Friend));
    g.joined(peer(7), None, Some(&cy));
    g.kicked(peer(7));
    g.invite_friend(id(BIX), &[], T0 + 1);
    assert_eq!(bix_dials(&mut g, 7, T0 + 1), Ok(Door::Friend));
    assert_eq!(
        arrive(&mut g, 1, 7, Some(&cy), &[], T0 + 1),
        Ok(Door::Knock(open))
    );
}

/// A gate that turned device 8 away at `T0` while it was signed out: by a kick, and by a denial.
fn gates_that_turned_device_8_away() -> [Gate; 2] {
    let mut kicked = gate_with_friends(&[BIX]);
    let open = make(&mut kicked, 1, InvitePolicy::OPEN);
    kicked.joined(peer(8), Some(open), None);
    kicked.kicked(peer(8));
    let mut denied = gate_with_friends(&[BIX]);
    let ask = make(&mut denied, 1, ASK);
    let (k, _) = denied.knock(peer(8), "x".into(), ask, T0).unwrap();
    denied.deny(k, T0).unwrap();
    [kicked, denied]
}

#[test]
fn a_mark_from_before_the_invite_never_reaches_the_forgiven_account() {
    for mut g in gates_that_turned_device_8_away() {
        g.invite_friend(id(BIX), &[], T0 + 1);
        assert_eq!(bix_dials(&mut g, 7, T0 + 1), Ok(Door::Friend));
        g.joined(peer(7), None, Some(&pass(BIX, 7)));
        // BIX signs in on the device that was turned away. Its own mark holds.
        assert_eq!(bix_dials(&mut g, 8, T0 + 2), Err(Refusal::Unknown));
        assert_eq!(bix_dials(&mut g, 7, T0 + 2), Ok(Door::Friend));
    }
}

#[test]
fn a_mark_from_after_the_invite_still_reaches_the_forgiven_account() {
    // The host invited BIX before it turned the signed-out device away. BIX was seated before
    // that, or after.
    for seated_first in [true, false] {
        for kick in [true, false] {
            let mut g = gate_with_friends(&[BIX]);
            let ask = make(&mut g, 1, ASK);
            g.invite_friend(id(BIX), &[], T0);
            assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
            if seated_first {
                g.joined(peer(7), None, Some(&pass(BIX, 7)));
            }
            g.tick(T0 + 1);
            let (k, _) = g.knock(peer(8), "x".into(), ask, T0 + 1).unwrap();
            if kick {
                g.admit(k).unwrap();
                g.joined(peer(8), Some(ask), None);
                g.kicked(peer(8));
            } else {
                g.deny(k, T0 + 1).unwrap();
            }
            g.tick(T0 + 2);
            if !seated_first {
                g.joined(peer(7), None, Some(&pass(BIX, 7)));
            }
            assert_eq!(bix_dials(&mut g, 8, T0 + 3), Err(Refusal::Unknown));
            assert_eq!(bix_dials(&mut g, 7, T0 + 3), Err(Refusal::Unknown));
        }
    }
}

#[test]
fn a_friend_in_the_room_cannot_be_invited() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    assert_eq!(bix_dials(&mut g, 7, T0), Ok(Door::Friend));
    g.joined(peer(7), None, Some(&pass(BIX, 7)));
    let members = [peer(7)];
    assert_eq!(g.invite_friend(id(BIX), &members, T0), FriendInvite::InRoom);
    assert_eq!(g.invited(T0), []);
    let second = pass(BIX, 8);
    assert_eq!(
        arrive(&mut g, 99, 8, Some(&second), &members, T0),
        Err(Refusal::Unknown)
    );
    // Someone else can be, and so can BIX once they have left.
    let cy = g.invite_friend(id(BIX + 1), &members, T0);
    assert_eq!(cy, FriendInvite::New);
    assert_eq!(g.invite_friend(id(BIX), &[], T0), FriendInvite::New);
}

#[test]
fn inviting_again_says_the_invite_stood_and_restarts_its_time() {
    let mut g = Gate::default();
    let end = T0 + INVITE_TTL_MS;
    assert_eq!(g.invite_friend(id(BIX), &[], T0), FriendInvite::New);
    let again = g.invite_friend(id(BIX), &[], end - 1);
    assert_eq!(again, FriendInvite::Renewed);
    let renewed_end = end - 1 + INVITE_TTL_MS;
    assert_eq!(bix_dials(&mut g, 7, renewed_end - 1), Ok(Door::Friend));
    let anew = g.invite_friend(id(BIX), &[], renewed_end);
    assert_eq!(anew, FriendInvite::New, "the old one had ended");
}

#[test]
fn a_door_list_never_prints_an_invited_id() {
    let mut g = Gate::default();
    g.invite_friend(id(BIX), &[], T0);
    let printed = format!("{:?} {g:?}", g.door_list(&[]));
    assert!(!printed.contains(&BIX.to_string()), "{printed}");
}

proptest! {
    #![proptest_config(gate_config(256))]
    /// Whatever a guest brings, it walks in only on the pass's own device, in date, with a free
    /// seat, and only when no link lets it join anyway. It is a friend the gate was told about,
    /// with the setting on and no device of its account kicked or just denied, or a friend the
    /// host invited in the last 5 minutes, since any kick or denial. Every other answer is the
    /// one the same guest gets with no pass.
    #[test]
    fn only_a_listed_or_invited_friend_walks_in_and_a_pass_never_changes_another_answer(
        setting in any::<bool>(),
        listed in any::<bool>(),
        own_device in any::<bool>(),
        kicked in any::<bool>(),
        denied in any::<bool>(),
        account_kicked in any::<bool>(),
        account_denied in any::<bool>(),
        // Invited before the host turned anyone away, or after, or not at all.
        invited in prop_oneof![Just(None), Just(Some(T0)), Just(Some(T0 + 1))],
        token in prop_oneof![Just(1u8), Just(2), Just(99)],
        seats in 0usize..=MAX_MEMBERS,
        late in prop_oneof![1..2 * INVITE_TTL_MS, 1..2 * WEEK],
    ) {
        let build = || {
            let mut g = Gate::default();
            let ask = make(&mut g, 1, ASK);
            let open = make(&mut g, 2, InvitePolicy::OPEN);
            if invited == Some(T0) {
                g.invite_friend(id(BIX), &[], T0);
            }
            if denied {
                let (k, _) = g.knock(peer(7), "bix".into(), ask, T0).unwrap();
                g.deny(k, T0).unwrap();
            }
            if kicked {
                g.kicked(peer(7));
            }
            // Another device of the same account, kicked or denied by the host.
            let other = pass(BIX, 9);
            if account_kicked {
                let _ = g.enter(&tok(2), peer(9), Some(&other), &[], T0);
                g.joined(peer(9), None, Some(&other));
                g.kicked(peer(9));
            }
            if account_denied {
                let _ = g.enter(&tok(1), peer(9), Some(&other), &[], T0);
                let (k, _) = g.knock(peer(9), "bix".into(), ask, T0).unwrap();
                g.deny(k, T0).unwrap();
            }
            let ids = if listed { vec![BIX] } else { vec![] };
            g.set_friends(walk_in(setting.then_some(ids)));
            if invited == Some(T0 + 1) {
                g.invite_friend(id(BIX), &[], T0 + 1);
            }
            (g, open)
        };
        let p = pass(BIX, if own_device { 7 } else { 8 });
        let now = T0 + late;
        let members = room_of(seats);
        let (mut g, open) = build();
        let with = g.enter(&tok(token), peer(7), Some(&p), &members, now);
        let without = build().0.enter(&tok(token), peer(7), None, &members, now);
        let listed = setting
            && listed
            && !kicked
            && !(denied && late < DENY_COOLDOWN_MS)
            && !account_kicked
            && !(account_denied && late < DENY_COOLDOWN_MS);
        let turned_away = kicked || denied || account_kicked || account_denied;
        let invited = invited.is_some_and(|at| {
            now < at + INVITE_TTL_MS && (at > T0 || !turned_away)
        });
        if own_device && now < p.expires_at_ms() + CLOCK_SKEW_MS && (listed || invited) {
            let want = if token == 2 {
                Ok(Door::Join(open))
            } else if seats >= MAX_MEMBERS {
                Err(Refusal::Full)
            } else {
                Ok(Door::Friend)
            };
            prop_assert_eq!(with, want);
        } else {
            prop_assert_eq!(with, without);
        }
        prop_assert!(!matches!(without, Ok(Door::Friend) | Err(Refusal::Full)));
        // The handshake's list never turns away someone the gate lets in.
        let (g, _) = build();
        if with.is_ok() {
            prop_assert_eq!(g.door_list(&members).check(&tok(token), &peer(7), Some(&p), now), Ok(()));
        }
    }
}

// Friends ask first: "Friends can walk in" is off, so a friend knocks through no invite.

/// A gate whose host is signed in with "Friends can walk in" off, with these Discord friends.
fn gate_where_friends_knock(friends: &[u64]) -> Gate {
    let mut g = Gate::default();
    g.set_friends(FriendsDoor::Knock(friends.to_vec()));
    g
}

/// Bix presses "Ask to join": his device `peer(n)` brings his pass and the asking token.
fn bix_asks(g: &mut Gate, n: u8, now: u64) -> Result<Door, Refusal> {
    asks(g, n, Some(&pass(BIX, n)), now)
}

/// [`arrive`] with the asking token.
fn asks(g: &mut Gate, n: u8, pass: Option<&VerifiedPass>, now: u64) -> Result<Door, Refusal> {
    let checked = g.door_list(&[]).check(&ASKING, &peer(n), pass, now);
    let door = g.enter(&ASKING, peer(n), pass, &[], now);
    if checked.is_err() {
        assert_eq!(checked, door.map(|_| ()));
    }
    door
}

#[test]
fn with_walk_in_off_a_friend_knocks_through_no_invite_and_nobody_else_reaches_the_host() {
    let mut g = gate_where_friends_knock(&[BIX]);
    assert_eq!(bix_asks(&mut g, 7, T0), Ok(Door::FriendKnock(id(BIX))));
    // No pass, a pass for an account off the list, and the friend's pass on another device.
    let silent = Err(Refusal::Unknown);
    assert_eq!(asks(&mut g, 8, None, T0), silent);
    assert_eq!(asks(&mut g, 8, Some(&pass(BIX + 1, 8)), T0), silent);
    assert_eq!(asks(&mut g, 8, Some(&pass(BIX, 7)), T0), silent);
    // The friend's device coming back on its key, as a rejoin or a search for the host dials:
    // nobody asked, so nobody waits at the host's door.
    assert_eq!(bix_dials(&mut g, 7, T0), silent);
    assert_eq!(arrive(&mut g, 0, 7, Some(&pass(BIX, 7)), &[], T0), silent);
    // A host that is not signed in holds no list, so a pass changes nothing.
    let mut shut = Gate::default();
    assert_eq!(bix_asks(&mut shut, 7, T0), silent);

    let (k, replaced) = g
        .knock(peer(7), "bix".into(), Via::Friend(id(BIX)), T0)
        .unwrap();
    assert!(replaced.is_none());
    assert_eq!(g.knocks()[0].via, Via::Friend(id(BIX)));
    assert!(!g.knocks()[0].kicked_before);
    // The friend asks again, as after a lost connection: the new knock replaces the old.
    assert_eq!(bix_asks(&mut g, 7, T0 + 1), Ok(Door::FriendKnock(id(BIX))));
    let (again, replaced) = g
        .knock(peer(7), "bix".into(), Via::Friend(id(BIX)), T0 + 1)
        .unwrap();
    assert_eq!(replaced.map(|old| old.id), Some(k));
    assert_eq!(ids(g.knocks()), [again]);
    // A pass past its date. Last, because the gate's clock never goes back.
    let late = T0 + WEEK + crate::pass::CLOCK_SKEW_MS;
    assert_eq!(bix_asks(&mut g, 8, late), silent);
}

#[test]
fn a_friend_the_host_admits_is_in_for_the_room_and_one_it_denies_waits_out_the_cooldown() {
    let mut g = gate_where_friends_knock(&[BIX]);
    assert_eq!(bix_asks(&mut g, 7, T0), Ok(Door::FriendKnock(id(BIX))));
    let (k, _) = g
        .knock(peer(7), "bix".into(), Via::Friend(id(BIX)), T0)
        .unwrap();
    assert_eq!(g.admit(k).map(|k| k.peer), Some(peer(7)));
    assert!(g.joined(peer(7), None, Some(&pass(BIX, 7))).is_empty());
    assert!(g.known().contains(&peer(7)));
    // Back on its key alone, with no pass and no knock, as a member that dropped comes back.
    assert_eq!(arrive(&mut g, 99, 7, None, &[], T0 + 1), Ok(Door::Rejoin));
    // Another device of the same friend asks like any friend, and a third waits its turn: one
    // card for an account.
    assert_eq!(bix_asks(&mut g, 8, T0 + 1), Ok(Door::FriendKnock(id(BIX))));
    let second = g.knock(peer(8), "bix".into(), Via::Friend(id(BIX)), T0 + 1);
    let third = g.knock(peer(9), "bix".into(), Via::Friend(id(BIX)), T0 + 1);
    assert_eq!(third, Err(Refusal::TooManyKnocks));
    g.cancel(second.unwrap().0).unwrap();

    let (k, _) = g
        .knock(peer(8), "bix".into(), Via::Friend(id(BIX)), T0 + 1)
        .unwrap();
    g.deny(k, T0 + 1).unwrap();
    // Denied: that device, and any other that proves the account, gets silence for 10 minutes.
    let silent = Err(Refusal::Unknown);
    assert_eq!(bix_asks(&mut g, 8, T0 + 2), silent);
    assert_eq!(bix_asks(&mut g, 9, T0 + 2), silent);
    let after = T0 + 1 + DENY_COOLDOWN_MS;
    assert_eq!(bix_asks(&mut g, 9, after), Ok(Door::FriendKnock(id(BIX))));

    // Kicked: the account no longer reaches the host with no invite.
    g.kicked(peer(7));
    assert_eq!(bix_asks(&mut g, 7, after), silent);
    assert_eq!(bix_asks(&mut g, 9, after), silent);
}

#[test]
fn friends_who_knock_through_no_invite_share_one_invites_places() {
    let friends: Vec<u64> = (0..6).map(|n| BIX + n).collect();
    let mut g = gate_where_friends_knock(&friends);
    let ask = make(&mut g, 1, ASK);
    let dial = |g: &mut Gate, n: u8| {
        let pass = pass(BIX + u64::from(n), n);
        let friend = pass.discord();
        assert_eq!(asks(g, n, Some(&pass), T0), Ok(Door::FriendKnock(friend)));
        g.knock(peer(n), "friend".into(), Via::Friend(friend), T0)
            .map(|_| ())
    };
    for n in 0..MAX_KNOCKS_PER_INVITE as u8 {
        assert_eq!(dial(&mut g, n), Ok(()));
    }
    assert_eq!(dial(&mut g, 5), Err(Refusal::TooManyKnocks));
    // A guest with the host's ask-first link still has a place.
    assert_eq!(arrive(&mut g, 1, 50, None, &[], T0), Ok(Door::Knock(ask)));
    assert!(g.knock(peer(50), "cy".into(), ask, T0).is_ok());
    // Turning a link off, or all of them, leaves the first kind waiting and takes the second.
    assert!(g.revoke(ask, &[]).iter().all(|k| k.via == Via::Invite(ask)));
    assert_eq!(g.knocks().len(), MAX_KNOCKS_PER_INVITE);
    assert_eq!(g.revoke_all(&[]).len(), MAX_KNOCKS_PER_INVITE);
}

/// The kinds of guest that can wait together, each with one share of the places.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Waits {
    /// A friend who asks with no link, each on an account of their own.
    Friend,
    /// Through one of two invites that share knocks, as Discord's and a member's do.
    Shared,
    /// Through a link the host made.
    Link,
    /// Through another link the host made.
    SecondLink,
}

/// A door that every kind of guest can knock at.
fn busy_door() -> Gate {
    let friends: Vec<u64> = (0..10).map(|n| BIX + n).collect();
    let mut g = gate_where_friends_knock(&friends);
    let shared = InvitePolicy {
        always_ask: true,
        shared_knocks: true,
        ..ASK
    };
    for (t, policy) in [(1, shared), (2, shared), (3, ASK), (4, ASK)] {
        make(&mut g, t, policy);
    }
    g
}

/// The `n`th guest of a kind arrives as it does over the wire, then knocks where it is told to.
fn waits(g: &mut Gate, who: Waits, n: u8) -> Result<(), Refusal> {
    let device = 10 * who as u8 + n;
    let door = match who {
        Waits::Friend => asks(g, device, Some(&pass(BIX + u64::from(n), device)), T0),
        Waits::Shared => arrive(g, 1 + n % 2, device, None, &[], T0),
        Waits::Link => arrive(g, 3, device, None, &[], T0),
        Waits::SecondLink => arrive(g, 4, device, None, &[], T0),
    };
    let via = match door {
        Ok(Door::FriendKnock(friend)) => Via::Friend(friend),
        Ok(Door::Knock(invite)) => Via::Invite(invite),
        other => panic!("{who:?} {n} must knock, not {other:?}"),
    };
    g.knock(peer(device), "guest".into(), via, T0).map(|_| ())
}

/// One kind of guest takes its whole share of the places, and no more.
fn fill(g: &mut Gate, who: Waits) {
    let share = MAX_KNOCKS_PER_INVITE as u8;
    for n in 0..share {
        assert_eq!(waits(g, who, n), Ok(()), "{who:?} {n}");
    }
    assert_eq!(waits(g, who, share), Err(Refusal::TooManyKnocks), "{who:?}");
}

#[test]
fn the_hosts_own_links_keep_a_share_of_places_whoever_else_waits() {
    let mut g = busy_door();
    fill(&mut g, Waits::Friend);
    fill(&mut g, Waits::Shared);
    fill(&mut g, Waits::Link);
    // The share is the links' together: here two of them split it.
    let mut g = busy_door();
    fill(&mut g, Waits::Shared);
    fill(&mut g, Waits::Friend);
    assert_eq!(waits(&mut g, Waits::Link, 0), Ok(()));
    for n in 1..MAX_KNOCKS_PER_INVITE as u8 {
        assert_eq!(waits(&mut g, Waits::SecondLink, n), Ok(()));
    }
    let more = waits(&mut g, Waits::Link, 1);
    assert_eq!(more, Err(Refusal::TooManyKnocks));
}

#[test]
fn friends_and_discord_guests_keep_their_places_while_one_link_of_the_hosts_is_full() {
    for (other, late) in [
        (Waits::Shared, Waits::Friend),
        (Waits::Friend, Waits::Shared),
    ] {
        let mut g = busy_door();
        fill(&mut g, other);
        fill(&mut g, Waits::Link);
        fill(&mut g, late);
    }
}

/// Three full shares are every place, so the fourth kind of guest is refused, a friend after two
/// full links of the host's included. Turning one link off makes room at once.
#[test]
fn three_full_shares_leave_no_place_for_anyone_until_the_host_answers() {
    use Waits::{Friend, Link, SecondLink, Shared};
    for (full, late) in [
        ([Friend, Shared, Link], SecondLink),
        ([Shared, Link, SecondLink], Friend),
        ([Link, SecondLink, Friend], Shared),
    ] {
        let mut g = busy_door();
        for who in full {
            fill(&mut g, who);
        }
        let waiting = ids(g.knocks());
        assert_eq!(waiting.len(), MAX_KNOCKS);
        assert_eq!(waits(&mut g, late, 0), Err(Refusal::TooManyKnocks));
        assert_eq!(ids(g.knocks()), waiting, "nobody who waits is pushed out");
        let link = g.invites(T0)[2].id;
        assert_eq!(g.revoke(link, &[]).len(), MAX_KNOCKS_PER_INVITE);
        fill(&mut g, late);
    }
}

#[test]
fn a_friend_with_a_link_goes_through_the_link_and_a_dead_link_says_why() {
    let mut g = gate_where_friends_knock(&[BIX]);
    let bix = pass(BIX, 7);
    let open = make(&mut g, 1, InvitePolicy::OPEN);
    let ask = make(&mut g, 2, ASK);
    let by_link = |g: &mut Gate, t: u8| arrive(g, t, 7, Some(&bix), &[], T0);
    assert_eq!(by_link(&mut g, 1), Ok(Door::Join(open)));
    assert_eq!(by_link(&mut g, 2), Ok(Door::Knock(ask)));
    g.revoke(open, &[]);
    assert_eq!(by_link(&mut g, 1), Err(Refusal::Revoked));
    // The asking token is no invite's: none can be made with it, so it never matches one.
    assert_eq!(
        g.create(ASKING, InvitePolicy::OPEN, None, T0),
        Err(InviteError::Duplicate)
    );
    assert_eq!(
        asks(&mut g, 7, Some(&bix), T0),
        Ok(Door::FriendKnock(id(BIX)))
    );
    assert_eq!(asks(&mut g, 7, None, T0), Err(Refusal::Unknown));
}

#[test]
fn turning_walk_in_on_lets_a_waiting_friend_in_at_its_next_try() {
    let mut g = gate_where_friends_knock(&[BIX]);
    assert_eq!(bix_asks(&mut g, 7, T0), Ok(Door::FriendKnock(id(BIX))));
    let (k, _) = g
        .knock(peer(7), "bix".into(), Via::Friend(id(BIX)), T0)
        .unwrap();
    g.set_friends(FriendsDoor::WalkIn(vec![BIX]));
    assert_eq!(ids(g.knocks()), [k], "a waiting knock stays for the host");
    assert_eq!(bix_asks(&mut g, 7, T0 + 1), Ok(Door::Friend));
    assert_eq!(ids(&g.joined(peer(7), None, Some(&pass(BIX, 7)))), [k]);
    // Signing out shuts the door to the next friend.
    g.set_friends(FriendsDoor::Shut);
    assert_eq!(bix_asks(&mut g, 8, T0 + 1), Err(Refusal::Unknown));
    // With walk-in on, a friend who asks walks in like one who dials on the key.
    g.set_friends(FriendsDoor::WalkIn(vec![BIX]));
    assert_eq!(bix_asks(&mut g, 8, T0 + 1), Ok(Door::Friend));
}

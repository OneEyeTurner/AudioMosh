//! Looks on real loopback endpoints: every member's temperament and tint reach every member on
//! `audiomosh/23`, an entry goes when its member leaves, a new host hears them all again, every
//! member's looks carry over a host change until it restates them, a peer on an older version is
//! never sent a table, and a mark this build does not know is relayed byte for byte.

mod common;

use std::time::Duration;

use common::*;
use iroh::Endpoint;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::looks::{Laser, Looks, MAX_LOOKS};
use mosh_core::mark::StageMark;
use mosh_core::room::{Intent, Member, join, leave};
use mosh_core::temper::{Finish, Step, Temperament, Tint, TintColor};
use mosh_core::wire::{ALPN_20, ALPN_22, FrameDecoder, GuestMsg, HostMsg, encode_frame};
use mosh_engine::{LooksTable, Room};

/// Looks that also wear a mark, the `chatty`th, so every table these tests compare carries the
/// stage mark too.
fn looks(chatty: u8, finish: Finish) -> Looks {
    let t = Temperament {
        chatty: Step::new(chatty).unwrap(),
        ..Temperament::default()
    };
    Looks::new(
        StageMark::ALL[usize::from(chatty)],
        None,
        t,
        Tint {
            finish,
            color: TintColor::Pink,
        },
        Laser::default(),
    )
}

async fn wait_looks(room: &Room, mut pred: impl FnMut(&LooksTable) -> bool) -> LooksTable {
    let mut rx = room.looks();
    tokio::time::timeout(WAIT, rx.wait_for(|t| pred(t)))
        .await
        .expect("the looks never matched")
        .unwrap()
        .clone()
}

#[tokio::test]
async fn every_members_looks_reach_every_member_and_leave_with_the_member() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    assert!(h.looks().borrow().is_empty(), "no one set looks yet");
    h.set_looks(looks(0, Finish::None));
    a.set_looks(looks(4, Finish::Glow));
    b.set_looks(looks(1, Finish::Shine));
    let want: LooksTable = [
        (h.me(), looks(0, Finish::None)),
        (a.me(), looks(4, Finish::Glow)),
        (b.me(), looks(1, Finish::Shine)),
    ]
    .into();
    for r in [&h, &a, &b] {
        assert_eq!(wait_looks(r, |t| *t == want).await, want);
    }
    // The table says what each member chose, as every app reads it.
    let seen = want[&a.me()].clone();
    assert_eq!(seen.temperament().chatty, Step::MAX);
    assert_eq!(seen.tint().finish, Finish::Glow);

    // A change follows, and a member that leaves takes its entry with it.
    a.set_looks(looks(3, Finish::Outline));
    wait_looks(&b, |t| t.get(&a.me()) == Some(&looks(3, Finish::Outline))).await;
    let gone = b.me();
    b.leave().await;
    for r in [&h, &a] {
        let t = wait_looks(r, |t| !t.contains_key(&gone)).await;
        assert_eq!(t.len(), 2);
    }
}

#[tokio::test]
async fn a_member_that_joins_later_is_sent_the_table_and_sends_its_own() {
    let (h, ticket) = host().await;
    h.set_looks(looks(2, Finish::Glow));
    let a = guest(&ticket, "ann").await;
    a.set_looks(looks(4, Finish::None));
    let late = guest(&ticket, "late").await;
    let t = wait_looks(&late, |t| t.len() == 2).await;
    assert_eq!(t[&h.me()], looks(2, Finish::Glow));
    assert_eq!(t[&a.me()], looks(4, Finish::None));
    assert!(!t.contains_key(&late.me()), "it has set none");
}

#[tokio::test]
async fn a_new_host_hears_every_members_looks_again() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let (hi, ai, bi) = (h.me(), a.me(), b.me());
    wait_state(&b, |s| s.members.len() == 3).await;
    h.set_looks(looks(0, Finish::Shine));
    a.set_looks(looks(4, Finish::Glow));
    b.set_looks(looks(1, Finish::Outline));
    wait_looks(&b, |t| t.len() == 3).await;
    h.leave().await;
    // Ann hosts now: the old host's entry goes, and the two members restate their own.
    let want: LooksTable = [
        (ai, looks(4, Finish::Glow)),
        (bi, looks(1, Finish::Outline)),
    ]
    .into();
    for r in [&a, &b] {
        let t = wait_looks(r, |t| *t == want && !t.contains_key(&hi)).await;
        assert_eq!(t, want);
    }
    // A change reaches the new host and the other member.
    b.set_looks(looks(2, Finish::None));
    wait_looks(&a, |t| t.get(&bi) == Some(&looks(2, Finish::None))).await;
}

/// A room of the host, ann, bo and a raw member that never follows a host change, so it never
/// restates its looks to a new host. Each member's looks show to all three rooms.
struct Silent {
    h: Room,
    a: Room,
    b: Room,
    raw: RawGuest,
    /// The raw member's key, which keeps its looks across a host change.
    raw_peer: PeerId,
    want: LooksTable,
}

async fn a_room_with_a_silent_member() -> Silent {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let mut raw = RawGuest::join(&ticket, "raw").await;
    wait_state(&b, |s| s.members.len() == 4).await;
    h.set_looks(looks(0, Finish::Shine));
    a.set_looks(looks(4, Finish::Glow));
    b.set_looks(looks(1, Finish::Outline));
    raw.send_msg(&GuestMsg::Looks(looks(2, Finish::None))).await;
    let want: LooksTable = [
        (h.me(), looks(0, Finish::Shine)),
        (a.me(), looks(4, Finish::Glow)),
        (b.me(), looks(1, Finish::Outline)),
        (raw.me, looks(2, Finish::None)),
    ]
    .into();
    for r in [&h, &a, &b] {
        wait_looks(r, |t| *t == want).await;
    }
    let raw_peer = h.state().borrow().members[&raw.me].peer;
    Silent {
        h,
        a,
        b,
        raw,
        raw_peer,
        want,
    }
}

/// The index `room`'s state gives `peer`.
fn index_of(room: &Room, peer: PeerId) -> MemberIdx {
    let state = room.state().borrow().clone();
    let found = state.members.iter().find(|(_, m)| m.peer == peer);
    *found.expect("the peer is a member").0
}

#[tokio::test]
async fn a_member_that_has_not_restated_keeps_its_looks_over_a_host_change() {
    let Silent {
        h,
        a,
        b,
        raw: _raw,
        raw_peer,
        want,
    } = a_room_with_a_silent_member().await;
    let ai = a.me();
    h.transfer(ai).await.unwrap();
    // The raw member never tells ann its looks, yet every room shows them under the index its
    // state gives the raw member's key.
    for r in [&a, &b, &h] {
        wait_state(r, |s| s.host == ai).await;
        let at = index_of(r, raw_peer);
        let t = wait_looks(r, |t| *t == want).await;
        assert_eq!(t[&at], looks(2, Finish::None));
    }
}

#[tokio::test]
async fn the_new_hosts_entry_wins_over_the_carried_one() {
    let Silent {
        h,
        a,
        b,
        raw: _raw,
        want,
        ..
    } = a_room_with_a_silent_member().await;
    let (ai, bi) = (a.me(), b.me());
    h.transfer(ai).await.unwrap();
    for r in [&a, &b, &h] {
        wait_state(r, |s| s.host == ai).await;
    }
    // Bo tells the new host other looks: they replace the ones carried over.
    b.set_looks(looks(3, Finish::None));
    let mut want = want;
    want.insert(bi, looks(3, Finish::None));
    for r in [&a, &b, &h] {
        assert_eq!(wait_looks(r, |t| *t == want).await, want);
    }
}

#[tokio::test]
async fn a_member_that_left_during_the_change_shows_nothing() {
    let Silent {
        h, a, b, raw, want, ..
    } = a_room_with_a_silent_member().await;
    let (hi, ai) = (h.me(), a.me());
    // The host leaves as it hands over: its looks do not carry over.
    h.leave().await;
    let mut want = want;
    want.remove(&hi);
    for r in [&a, &b] {
        wait_state(r, |s| s.host == ai && !s.members.contains_key(&hi)).await;
        assert_eq!(wait_looks(r, |t| *t == want).await, want);
    }
    // A carried entry goes with its member.
    a.kick(raw.me).unwrap();
    want.remove(&raw.me);
    for r in [&a, &b] {
        assert_eq!(wait_looks(r, |t| *t == want).await, want);
    }
}

#[tokio::test]
async fn a_new_member_at_a_reused_index_shows_nothing_until_it_sends_looks() {
    let Silent {
        h, a, b, raw, want, ..
    } = a_room_with_a_silent_member().await;
    let ai = a.me();
    h.transfer(ai).await.unwrap();
    for r in [&a, &b, &h] {
        wait_state(r, |s| s.host == ai).await;
        wait_looks(r, |t| *t == want).await;
    }
    let freed = raw.me;
    a.kick(freed).unwrap();
    let mut want = want;
    want.remove(&freed);
    for r in [&a, &b, &h] {
        wait_looks(r, |t| *t == want).await;
    }
    // A newcomer takes the freed index and inherits nothing.
    let (_, ticket) = a.invite(InvitePolicy::OPEN, None).await.unwrap();
    let mut new = RawGuest::join(&ticket, "new").await;
    assert_eq!(new.me, freed);
    for r in [&a, &b, &h] {
        wait_state(r, |s| s.members.contains_key(&freed)).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*r.looks().borrow(), want, "nothing for the newcomer yet");
    }
    new.send_msg(&GuestMsg::Looks(looks(3, Finish::Glow))).await;
    want.insert(freed, looks(3, Finish::Glow));
    for r in [&a, &b, &h] {
        assert_eq!(wait_looks(r, |t| *t == want).await, want);
    }
}

/// Takes the next dial on `ep` as a host does, up to the guest's `Hello`. The caller answers it.
async fn next_hello(ep: &Endpoint) -> (Connection, SendStream, RecvStream) {
    let conn = ep.accept().await.unwrap().accept().unwrap().await.unwrap();
    let (send, mut recv) = conn.accept_bi().await.unwrap();
    let mut dec = FrameDecoder::<GuestMsg>::new();
    let mut buf = [0u8; 4096];
    while !matches!(dec.next_msg(), Ok(Some(GuestMsg::Hello { .. }))) {
        let n = recv.read(&mut buf).await.unwrap().expect("no Hello");
        dec.push(&buf[..n]);
    }
    (conn, send, recv)
}

/// Under a new host that sends no table, as a host built before hosts seeded theirs may, a guest
/// drops a carried entry once the host's state drops its member, so a newcomer at the freed index
/// never shows the leaver's looks.
#[tokio::test]
async fn a_carried_entry_goes_when_a_host_that_does_not_seed_drops_its_member() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let mut cy = RawGuest::join(&ticket, "cy").await;
    let bo_ep = endpoint().await;
    let addr = PeerAddr {
        relay: None,
        direct: bo_ep.addr().ip_addrs().copied().collect(),
    };
    let bo = RawGuest::join_with(bo_ep.clone(), &ticket, "bo", addr).await;
    let (ai, left) = (a.me(), cy.me);
    a.set_looks(looks(4, Finish::Glow));
    cy.send_msg(&GuestMsg::Looks(looks(2, Finish::None))).await;
    let mut want: LooksTable =
        [(ai, looks(4, Finish::Glow)), (left, looks(2, Finish::None))].into();
    wait_looks(&a, |t| *t == want).await;

    // The host hands the room to bo, whose endpoint answers ann's dial with the room and never a
    // table. Cy does not follow, so bo holds its place while it is away.
    h.intent(Intent::SetHeir(Some(bo.me)));
    wait_state(&a, |s| s.heir == Some(bo.me)).await;
    let dial = tokio::spawn(async move { next_hello(&bo_ep).await });
    h.leave().await;
    let mut state = wait_state(&a, |s| s.host == bo.me).await;
    let (_conn, mut send, _recv) = tokio::time::timeout(WAIT, dial)
        .await
        .expect("ann never dialed bo")
        .unwrap();
    state.members.get_mut(&left).unwrap().away_until = Some(20_000);
    let welcome = HostMsg::Welcome {
        you: ai,
        state: state.clone(),
    };
    send.write_all(&encode_frame(&welcome)).await.unwrap();
    wait_state(&a, |s| s.members.get(&left).is_some_and(Member::is_away)).await;
    assert_eq!(*a.looks().borrow(), want, "the looks carried over show");

    // Cy's place lapses: its carried entry goes with it.
    leave(&mut state, left);
    send.write_all(&encode_frame(&HostMsg::State(state.clone())))
        .await
        .unwrap();
    want.remove(&left);
    assert_eq!(wait_looks(&a, |t| *t == want).await, want);

    // The old host's index is the lowest free, so a second newcomer takes cy's.
    let none = PeerAddr::default();
    join(&mut state, PeerId([0x70; 32]), "dee".into(), none.clone()).unwrap();
    let new = PeerId([0x71; 32]);
    assert_eq!(join(&mut state, new, "eve".into(), none), Ok(left));
    send.write_all(&encode_frame(&HostMsg::State(state)))
        .await
        .unwrap();
    wait_state(&a, |s| s.members.get(&left).is_some_and(|m| m.peer == new)).await;
    assert_eq!(*a.looks().borrow(), want, "the newcomer shows nothing");
}

#[tokio::test]
async fn older_members_are_never_sent_looks_and_stay() {
    let (h, ticket) = host().await;
    let mut old = RawGuest::join_speaking(&ticket, "v20", ALPN_20).await;
    let mut v22 = RawGuest::join_speaking(&ticket, "v22", ALPN_22).await;
    let mut new = RawGuest::join(&ticket, "v23").await;
    h.set_looks(looks(4, Finish::Glow));
    // A /23 member is sent the table.
    let table = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(HostMsg::Looks(t)) = new.next_msg().await {
                return t;
            }
        }
    })
    .await
    .expect("no table");
    assert_eq!(table, [(h.me(), looks(4, Finish::Glow))]);
    // The older ones read everything else the host sends and never a table.
    for g in [&mut old, &mut v22] {
        let quiet = Duration::from_millis(400);
        while let Ok(Some(msg)) = tokio::time::timeout(quiet, g.next_msg()).await {
            assert!(!matches!(msg, HostMsg::Looks(_)), "{msg:?}");
        }
        assert!(g.conn.close_reason().is_none(), "an older member stays");
        assert!(h.state().borrow().members.contains_key(&g.me));
    }
}

#[tokio::test]
async fn looks_a_member_sends_too_fast_land_as_the_newest() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    wait_state(&a, |s| s.members.len() == 2).await;
    for n in 0..5 {
        a.set_looks(looks(n, Finish::None));
    }
    wait_looks(&h, |t| t.get(&a.me()) == Some(&looks(4, Finish::None))).await;
}

#[tokio::test]
async fn a_mark_this_build_does_not_know_is_relayed_byte_for_byte() {
    let (h, ticket) = host().await;
    let b = guest(&ticket, "bo").await;
    let mut newer = RawGuest::join(&ticket, "newer").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    // A newer build's mark past the 15, and every byte after it up to the limit.
    let mut bytes = vec![StageMark::ALL.len() as u8 + 40];
    bytes.extend(1..MAX_LOOKS as u8);
    let sent = Looks::from_bytes(bytes).unwrap();
    newer.send_msg(&GuestMsg::Looks(sent.clone())).await;
    for r in [&h, &b] {
        let t = wait_looks(r, |t| t.contains_key(&newer.me)).await;
        assert_eq!(t[&newer.me], sent);
        assert_eq!(t[&newer.me].stage_mark(), StageMark::Ring);
    }
    // The sender hears its own looks back as it sent them.
    let table = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(HostMsg::Looks(t)) = newer.next_msg().await
                && t.iter().any(|(who, _)| *who == newer.me)
            {
                return t;
            }
        }
    })
    .await
    .expect("no table with the sender");
    assert_eq!(table, [(newer.me, sent)]);
}

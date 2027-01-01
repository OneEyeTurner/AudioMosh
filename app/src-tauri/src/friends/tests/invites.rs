//! What the invite panel lists, what the lobby's cards say, and both over real loopback links.

use mosh_core::friend::{HostTag, Invite, SeenRoom};
use mosh_core::friend_invite::{INVITE_TTL_MS, Pending, Via};
use mosh_core::invite::InvitePolicy;
use tokio::sync::mpsc;

use super::*;
use crate::friends::invites::{
    FriendInviteView, InvitableFriend, InviteFriendsView, Said, cards, check_invite,
    follow_invitable, follow_invites, invitable, invite_ticket, keep_invitable, send_invite,
};
use crate::friends::view::face_key;
use crate::presence::offer::POLICY;

const EVE: u64 = 66;

/// The account a checked pass names, which only a checked pass can.
fn account(discord: u64) -> DiscordId {
    let device = device_of(&SecretKey::generate());
    let pass = pass_for(discord, device);
    pass.verify(&pinned(), &device, unix_ms())
        .unwrap()
        .discord()
}

fn device(n: u8) -> PeerId {
    device_of(&SecretKey::from_bytes(&[n; 32]))
}

/// What the follower says next.
async fn next<T>(said: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(WAIT, said.recv())
        .await
        .expect("said in time")
        .expect("the follower runs")
}

/// What the follower says once `pred` holds.
async fn until<T>(said: &mut mpsc::UnboundedReceiver<T>, pred: impl Fn(&T) -> bool) -> T {
    loop {
        let one = next(said).await;
        if pred(&one) {
            return one;
        }
    }
}

#[test]
fn a_card_names_its_sender_from_the_list_and_a_stranger_has_none() {
    let friends = list(&[(BIX, "Bix", &[])]);
    let invite = |from: u64| Pending {
        from: account(from),
        host: device(1),
        invite: Invite {
            headcount: 5,
            capacity: 16,
        },
        via: Via::Host,
        expires_at_ms: 7,
    };
    let pending = [invite(EVE), invite(BIX)];
    let pictures = HashMap::from([(account(BIX), "data:image/png;base64,AA==".to_owned())]);

    let said = cards(&pending, &friends, &pictures, |_| Some(1_900));
    let key = &said[0].from.key;
    assert_eq!(
        serde_json::to_value(&said).unwrap(),
        serde_json::json!([{
            "from": { "key": key, "name": "Bix", "handle": "",
                "picture": "data:image/png;base64,AA==" },
            "count": 5, "cap": 16, "expiresMs": 1_900,
        }])
    );
    assert!(
        !serde_json::to_string(&said)
            .unwrap()
            .contains(&BIX.to_string())
    );
}

#[test]
fn the_panel_lists_the_friends_outside_the_room_with_where_they_are_and_who_is_invited() {
    let me = device(1);
    let [amy, bix, cy, dee] = [11, 12, 13, 14];
    let friends = list(&[
        (amy, "amy", &[]),
        (bix, "Bix", &[]),
        (cy, "Cy", &[]),
        (dee, "Dee", &[]),
    ]);
    let seen = |who: u64, from: PeerId, host: Option<PeerId>| Seen {
        discord: account(who),
        device: from,
        member_invites: false,
        room: host.map(|host| SeenRoom {
            tag: HostTag::of(host, me),
            host: (host == device(3)).then_some(host),
            headcount: 2,
            capacity: 16,
            walk_in: false,
        }),
    };
    let answered = [
        // Bix hosts a room of its own.
        seen(bix, device(3), Some(device(3))),
        // Cy is in this room on one device, and in the lobby on another.
        seen(cy, device(4), Some(me)),
        seen(cy, device(5), None),
        // Amy's answer is from before she left this room.
        seen(amy, device(6), Some(me)),
        // Dee is in a room whose host is no friend who answered.
        seen(dee, device(7), Some(device(9))),
        seen(EVE, device(8), None),
    ];
    let members = [me, device(4)];
    let invited = [account(amy)];

    let view = invitable(&members, &invited, &answered, &friends, &HashMap::new());
    let rows: Vec<(&str, Option<&str>, bool)> = view
        .friends
        .iter()
        .map(|f| (f.face.name.as_str(), f.in_room.as_deref(), f.invited))
        .collect();
    assert_eq!(
        rows,
        [
            ("amy", None, true),
            ("Bix", Some("Bix"), false),
            ("Dee", None, false),
        ]
    );
    assert!(!view.full);

    let full: Vec<PeerId> = (0..16).map(|n| device(20 + n)).collect();
    assert!(invitable(&full, &[], &[], &friends, &HashMap::new()).full);
    assert!(!invitable(&full[1..], &[], &[], &friends, &HashMap::new()).full);
}

#[test]
fn a_row_of_the_panel_is_one_flat_face() {
    let row = InvitableFriend {
        face: FriendSeen {
            key: "f0".into(),
            name: "Miro".into(),
            handle: String::new(),
            picture: None,
        },
        in_room: Some("Ada".into()),
        invited: true,
    };
    assert_eq!(
        serde_json::to_value(row).unwrap(),
        serde_json::json!({ "key": "f0", "name": "Miro", "handle": "", "picture": null,
            "inRoom": "Ada", "invited": true })
    );
}

#[tokio::test]
async fn a_key_names_a_friend_only_among_those_heard_from_and_still_listed() {
    let me = Me::new();
    me.sign_in().await;
    me.befriend(&[(BIX, "Bix", &[])]).await;
    let (bix, eve) = (account(BIX), account(EVE));
    assert_eq!(me.rail.friend(&face_key(bix), [eve, bix]), Some(bix));
    assert_eq!(me.rail.friend(&face_key(bix), [eve]), None);
    assert_eq!(me.rail.friend(&face_key(eve), [eve, bix]), None);
    assert_eq!(me.rail.friend(&BIX.to_string(), [bix]), None);
}

#[tokio::test]
async fn an_invite_shows_as_one_card_until_it_is_dismissed_taken_or_the_link_goes() {
    let me = Me::new();
    let bix = SecretKey::generate();
    me.befriend(&[(BIX, "Bix", &[])]).await;
    let (tx, mut said) = mpsc::unbounded_channel::<Vec<FriendInviteView>>();
    let follow = spawn(follow_invites(me.rail.clone(), move |cards| {
        let _ = tx.send(cards.clone());
    }));
    assert_eq!(next(&mut said).await, []);
    me.sign_in().await;

    // Bix hosts a room and invites this app, which sits in the lobby.
    let link = FriendLink::new(pinned(), pass_for(BIX, device_of(&bix)), device_of(&bix)).unwrap();
    let mut book = FriendBook::default();
    book.note_device(ADA, me.device(), me.opens().await);
    link.set_book(book);
    let room = Room::host(endpoint(&bix).await, "bix".into())
        .await
        .unwrap();
    let sent_ms = unix_ms();
    room.invite_friend(account(ADA)).await.unwrap();

    let shown = next(&mut said).await;
    let [card] = &shown[..] else {
        panic!("one card: {shown:?}");
    };
    assert_eq!(
        (card.from.name.as_str(), card.count, card.cap),
        ("Bix", 1, 16)
    );
    let ends = sent_ms + INVITE_TTL_MS;
    assert!((ends - 1_000..ends + WAIT.as_millis() as u64).contains(&card.expires_ms));
    let key = card.from.key.clone();
    // Read to join, it still stands.
    let host = |rail: &Rail| rail.invite(&key).map(|p| p.host);
    assert_eq!(host(&me.rail), Some(device_of(&bix)));
    assert_eq!(host(&me.rail), Some(device_of(&bix)));

    // A list that changes says nothing new about the card, even once the clock has moved.
    me.told.later_ms.store(60_000, SeqCst);
    me.befriend(&[(BIX, "Bix", &[]), (CY, "Cy", &[])]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(said.try_recv().is_err());

    me.rail.dismiss_invite(&key);
    assert_eq!(next(&mut said).await, []);
    assert_eq!(host(&me.rail), None);

    room.invite_friend(account(ADA)).await.unwrap();
    assert_eq!(next(&mut said).await.len(), 1);
    me.rail.take_invite(me.rail.invite(&key).unwrap().from);
    assert_eq!(next(&mut said).await, []);

    room.invite_friend(account(ADA)).await.unwrap();
    assert_eq!(next(&mut said).await.len(), 1);
    *me.told.pass.lock().unwrap() = None;
    me.rail.reconcile().await;
    assert_eq!(next(&mut said).await, []);
    follow.abort();
}

#[tokio::test]
async fn a_host_invites_a_listed_friend_who_has_the_app_open() {
    let me = Me::new();
    let bix = SecretKey::generate();
    let link = FriendLink::new(pinned(), pass_for(BIX, device_of(&bix)), device_of(&bix)).unwrap();
    let mut book = FriendBook::default();
    book.befriend(ADA);
    link.set_book(book);
    let lobby = Lobby::open(link.clone(), bix.clone(), Relays::Disabled)
        .await
        .unwrap();
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(device_of(&bix), lobby.hint());
    me.befriend(&[(BIX, "Bix", &[device_of(&bix)])]).await;
    // As the app hosts: the lobby shut, then a room on this device's key.
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();

    let (tx, mut said) = mpsc::unbounded_channel();
    let follow = follow_invitable(&room, &me.rail, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        assert_eq!(next(&mut said).await, None, "signed out");
        me.sign_in().await;
        let view = until(&mut said, |v| {
            v.as_ref().is_some_and(|v| !v.friends.is_empty())
        })
        .await
        .unwrap();
        let friend = &view.friends[0];
        assert_eq!(
            (friend.face.name.as_str(), &friend.in_room, friend.invited),
            ("Bix", &None, false)
        );

        assert!(send_invite(&me.rail, &room, "00").await.is_err());
        send_invite(&me.rail, &room, &friend.face.key)
            .await
            .unwrap();
        until(&mut said, |v| {
            v.as_ref().is_some_and(|v| v.friends[0].invited)
        })
        .await;
        let mut pending = link.invites();
        let arrived = pending.wait_for(|p| p.len() == 1);
        tokio::time::timeout(WAIT, arrived).await.unwrap().unwrap();

        *me.told.pass.lock().unwrap() = None;
        me.rail.reconcile().await;
        until(&mut said, Option::is_none).await;
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
    lobby.close().await;
}

#[tokio::test]
async fn a_host_lists_a_friend_who_comes_with_a_renewed_pass() {
    let me = Me::new();
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    me.sign_in().await;

    let (tx, mut said) = mpsc::unbounded_channel::<Option<InviteFriendsView>>();
    let follow = follow_invitable(&room, &me.rail, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        // The first view is None when the follow looks before the new host has published its
        // gate.
        until(&mut said, Option::is_some).await;
        // Which of the changes the follow hears first is random, so go round many times.
        for n in 0..40 {
            let (discord, name) = (1_000 + n, format!("friend {n}"));
            let key = SecretKey::generate();
            let device = device_of(&key);
            let link = FriendLink::new(pinned(), pass_for(discord, device), device).unwrap();
            let mut book = FriendBook::default();
            book.befriend(ADA);
            link.set_book(book);
            let lobby = Lobby::open(link, key, Relays::Disabled).await.unwrap();
            me.told.hints.lock().unwrap().insert(device, lobby.hint());

            // One reconcile renews the pass, which replaces the link, and reads a new list.
            let old = *me.told.pass.lock().unwrap();
            let renewed = loop {
                let pass = pass_for(ADA, me.device());
                if Some(pass) != old {
                    break pass;
                }
            };
            *me.told.pass.lock().unwrap() = Some(renewed);
            me.befriend(&[(discord, &name, &[device])]).await;
            until(&mut said, |v| {
                v.as_ref()
                    .is_some_and(|v| v.friends.iter().any(|f| f.face.name == name))
            })
            .await;
            lobby.close().await;
        }
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn nothing_is_invitable_once_the_rooms_follow_stops() {
    let me = Me::new();
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    me.sign_in().await;

    let said = Arc::new(Said::default());
    let (tx, mut told) = mpsc::unbounded_channel::<Option<InviteFriendsView>>();
    let (rail, kept) = (me.rail.clone(), said.clone());
    let follow = spawn(async move {
        keep_invitable(&room, &rail, &kept, move |view| {
            let _ = tx.send(view.clone());
        })
        .await;
    });
    // The first view is None when the follow looks before the new host has published its gate.
    let view = until(&mut told, Option::is_some).await;
    assert_eq!(said.invitable(), view);

    // As a room closes: its tasks are aborted.
    follow.abort();
    let _ = follow.await;
    assert_eq!(said.invitable(), None);
}

#[tokio::test]
async fn a_host_that_hands_the_room_off_stops_asking_its_friends() {
    let me = Me::new();
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    let guest = endpoint(&SecretKey::generate()).await;
    let guest = Room::join(guest, &ticket, "cy".into()).await.unwrap();
    let mut state = room.state();
    let both = state.wait_for(|s| s.members.len() == 2);
    tokio::time::timeout(WAIT, both).await.unwrap().unwrap();
    me.sign_in().await;

    let (tx, mut said) = mpsc::unbounded_channel::<Option<InviteFriendsView>>();
    let follow = follow_invitable(&room, &me.rail, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        until(&mut said, Option::is_some).await;
        let mut asking = room.friends_seen().expect("signed in");
        room.transfer(guest.me()).await.unwrap();
        until(&mut said, Option::is_none).await;
        let ended = tokio::time::timeout(WAIT, asking.wait_for(|_| false)).await;
        assert!(ended.expect("the asking ended").is_err());
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

/// A friend of the app under test as the engine makes one: a device key and a friend link.
struct Pal {
    key: SecretKey,
    link: FriendLink,
}

impl Pal {
    fn new(discord: u64) -> Pal {
        let key = SecretKey::generate();
        let device = device_of(&key);
        let link = FriendLink::new(pinned(), pass_for(discord, device), device).unwrap();
        Pal { key, link }
    }

    fn device(&self) -> PeerId {
        device_of(&self.key)
    }

    /// Lists each friend at the address given.
    fn knows(&self, friends: &[(u64, PeerId, PeerAddr)]) {
        let mut book = FriendBook::default();
        for (discord, device, at) in friends {
            book.note_device(*discord, *device, at.clone());
        }
        self.link.set_book(book);
    }
}

/// Cy hosts a room with members' invites on, and Bix is a member of it, a friend of the app
/// under test. `code` is what the host handed its members.
struct Rig {
    cy: Pal,
    bix: Pal,
    host: Room,
    host_at: PeerAddr,
    member: Room,
    member_at: PeerAddr,
    code: String,
}

impl Rig {
    async fn new() -> Rig {
        let (cy, bix) = (Pal::new(CY), Pal::new(BIX));
        let host_end = endpoint(&cy.key).await;
        let host_at = hint(&host_end);
        let host = Room::host(host_end, "cy".into()).await.unwrap();
        let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
        let member_end = endpoint(&bix.key).await;
        let member_at = hint(&member_end);
        let member = Room::join(member_end, &open, "bix".into()).await.unwrap();
        let (_, offer) = host
            .invite(POLICY, Some("Member invite".into()))
            .await
            .unwrap();
        let code = offer.join_code();
        host.set_member_invite(Some(code.clone())).unwrap();
        let rig = Rig {
            cy,
            bix,
            host,
            host_at,
            member,
            member_at,
            code,
        };
        rig.member_holds(true).await;
        rig
    }

    /// The host turns members' invites off, or on again.
    async fn share(&self, on: bool) {
        self.host
            .set_member_invite(on.then(|| self.code.clone()))
            .unwrap();
        self.member_holds(on).await;
    }

    async fn member_holds(&self, code: bool) {
        let mut held = self.member.member_invite();
        let held = held.wait_for(|c| c.is_some() == code);
        tokio::time::timeout(WAIT, held).await.unwrap().unwrap();
    }

    /// Bix invites the app, which hears at `at`, and the app's rail shows the card.
    async fn bix_invites(&self, me: &Me, at: PeerAddr) -> String {
        self.bix.knows(&[(ADA, me.device(), at)]);
        self.member.invite_friend(account(ADA)).await.unwrap();
        card_of(me, account(BIX)).await
    }
}

/// The face key of `from`'s card, once the app holds their invite.
async fn card_of(me: &Me, from: DiscordId) -> String {
    let mut standing = me.rail.link().expect("signed in").invites();
    let arrived = standing.wait_for(|p| p.iter().any(|p| p.from == from));
    tokio::time::timeout(WAIT, arrived).await.unwrap().unwrap();
    face_key(from)
}

/// The app signed in with Bix and Cy on its list, Bix at his room's endpoint.
async fn with_friends(rig: &Rig) -> Me {
    let me = Me::new();
    me.told.hints.lock().unwrap().extend([
        (rig.bix.device(), rig.member_at.clone()),
        (rig.cy.device(), rig.host_at.clone()),
    ]);
    me.sign_in().await;
    me.befriend(&[
        (BIX, "Bix", &[rig.bix.device()]),
        (CY, "Cy", &[rig.cy.device()]),
    ])
    .await;
    me
}

#[tokio::test]
async fn a_members_invite_dials_the_host_with_the_code_the_member_gives_then() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    let card = rig.bix_invites(&me, me.opens().await).await;
    let invite = me.rail.invite(&card).unwrap();

    let mut ticket = invite_ticket(&me.rail, &invite).await.unwrap();
    assert!(ticket.join_code() == rig.code, "the host's own code");
    assert!(
        me.rail.invite(&card).is_some(),
        "the card stays until let in"
    );

    // The app joins on it, and the host has it knock.
    ticket.addr = dial(rig.cy.device(), &rig.host_at);
    let mine = endpoint(&me.key).await;
    let _hold = me.rail.hold().await;
    let mut gate = rig.host.gate_watch();
    let joining = tokio::spawn(async move { Room::join(mine, &ticket, "ada".into()).await });
    let knocked = gate.wait_for(|g| !g.knocks.is_empty());
    let knock = tokio::time::timeout(WAIT, knocked)
        .await
        .unwrap()
        .unwrap()
        .knocks[0]
        .id;
    rig.host.admit(knock).unwrap();
    joining.await.unwrap().expect("admitted");
}

#[tokio::test]
async fn a_members_invite_with_no_code_left_says_so_and_drops_its_card() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    let card = rig.bix_invites(&me, me.opens().await).await;
    let invite = me.rail.invite(&card).unwrap();
    rig.share(false).await;
    assert_eq!(
        invite_ticket(&me.rail, &invite).await.unwrap_err(),
        "That invite is no longer good. Ask for a new one."
    );
    assert_eq!(me.rail.invite(&card), None);
}

#[tokio::test]
async fn a_room_is_left_for_an_invite_only_while_the_invite_still_stands() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    // Bix invites from Cy's room, and Cy invites the app to it as its host.
    rig.bix_invites(&me, me.opens().await).await;
    let cys = face_key(account(CY));
    rig.cy.knows(&[(ADA, me.device(), me.opens().await)]);
    rig.host.invite_friend(account(ADA)).await.unwrap();
    card_of(&me, account(CY)).await;
    let bixs = face_key(account(BIX));

    // The app is in a room of its own.
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    check_invite(&me.rail, &room, &bixs).await.unwrap();
    check_invite(&me.rail, &room, &cys).await.unwrap();

    let dead = Err("That invite is no longer good. Ask for a new one.".to_owned());
    rig.share(false).await;
    assert_eq!(check_invite(&me.rail, &room, &bixs).await, dead);
    assert_eq!(me.rail.invite(&bixs), None);
    rig.host.end().await;
    assert_eq!(check_invite(&me.rail, &room, &cys).await, dead);
    assert_eq!(me.rail.invite(&cys), None);
    assert_eq!(
        check_invite(&me.rail, &room, &cys).await,
        Err("That invite is no longer there.".to_owned())
    );
}

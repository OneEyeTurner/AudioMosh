//! What the invite friends modal lists, what the invite cards say, and both over real loopback
//! links.

use std::net::Ipv4Addr;

use iroh::RelayMode;
use iroh::endpoint::presets;
use mosh_core::friend::{HostTag, Invite, MemberInvite, SeenRoom};
use mosh_core::friend_invite::{INVITE_TTL_MS, Pending, Via};
use mosh_core::invite::InvitePolicy;
use mosh_core::wire::MAX_MEMBERS;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::*;
use crate::friends::invites::{
    Blocked, FriendInviteView, Inside, InviteFriendsView, InviteTo, Offer, OnlineFriend, PACE,
    Pace, Page, Said, Where, cards, check_invite, drop_invites_from_members, follow_invitable,
    follow_invites, invitable, invite_ticket, keep_invitable, send_invite,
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

fn face(key: &str, name: &str) -> FriendSeen {
    FriendSeen {
        key: key.into(),
        name: name.into(),
        handle: String::new(),
        picture: None,
    }
}

#[test]
fn a_card_names_its_sender_from_the_list_and_whose_room_it_is() {
    let friends = list(&[(BIX, "Bix", &[]), (CY, "Cy", &[])]);
    let tag = HostTag([7; 32]);
    let invite = |from: u64, via: Via| Pending {
        from: account(from),
        host: device(1),
        invite: Invite {
            headcount: 5,
            capacity: 16,
        },
        via,
        expires_at_ms: 7,
    };
    let pending = [
        invite(EVE, Via::Host),
        invite(BIX, Via::Host),
        invite(CY, Via::Member { tag }),
    ];
    let id = friends.get(account(BIX)).unwrap().id;
    let pictures = HashMap::from([(id, "data:image/png;base64,AA==".to_owned())]);
    let ada = |t: HostTag| (t == tag).then(|| "Ada".to_owned());

    let said = cards(&pending, &friends, &pictures, ada, |_| Some(1_900));
    let (bix, cy) = (&said[0].from.key, &said[1].from.key);
    assert_eq!(
        serde_json::to_value(&said).unwrap(),
        serde_json::json!([{
            "from": { "key": bix, "name": "Bix", "handle": "",
                "picture": "data:image/png;base64,AA==" },
            "to": { "kind": "own" }, "count": 5, "cap": 16, "expiresMs": 1_900,
        }, {
            "from": { "key": cy, "name": "Cy", "handle": "", "picture": null },
            "to": { "kind": "member", "host": "Ada" }, "count": 5, "cap": 16, "expiresMs": 1_900,
        }])
    );
    // A host who is no friend who answered goes unnamed.
    let unnamed = cards(&pending, &friends, &pictures, |_| None, |_| Some(1_900));
    assert_eq!(unnamed[1].to, InviteTo::Member { host: None });
    assert!(
        !serde_json::to_string(&said)
            .unwrap()
            .contains(&BIX.to_string())
    );
}

#[test]
fn the_modal_gets_the_shape_it_reads() {
    let online = OnlineFriend {
        face: face("f0", "Miro"),
        at: Where::Room {
            host: Some("Ada".into()),
        },
        offer: Offer::Update,
    };
    let view = InviteFriendsView::Friends {
        online: vec![online],
        offline: vec![face("f1", "Pax")],
        blocked: Some(Blocked::Full),
        looking: false,
    };
    assert_eq!(
        serde_json::to_value(view).unwrap(),
        serde_json::json!({ "kind": "friends", "blocked": "full", "looking": false,
            "online": [{ "key": "f0", "name": "Miro", "handle": "", "picture": null,
                "where": { "kind": "room", "host": "Ada" }, "offer": "update" }],
            "offline": [{ "key": "f1", "name": "Pax", "handle": "", "picture": null }] })
    );
    assert_eq!(
        serde_json::to_value(InviteFriendsView::SignedOut).unwrap(),
        serde_json::json!({ "kind": "signedOut" })
    );
}

/// This device and its room's host, for the pure view.
const MY_DEVICE: u8 = 1;
const THE_HOST: u8 = 2;

#[test]
fn the_modal_lists_who_is_online_outside_the_room_and_who_is_not_online() {
    let me = device(MY_DEVICE);
    let [amy, bix, cy, dee, fay, gus] = [11, 12, 13, 14, 15, 16];
    let friends = list(&[
        (amy, "amy", &[]),
        (bix, "Bix", &[]),
        (cy, "Cy", &[]),
        (dee, "Dee", &[]),
        (fay, "Fay", &[]),
        (gus, "Gus", &[device(30)]),
    ]);
    let tag = HostTag::of(device(THE_HOST), me);
    let seen = |who: u64, from: PeerId, host: Option<PeerId>, reads: bool| Seen {
        discord: account(who),
        device: from,
        member_invites: reads,
        room: host.map(|host| SeenRoom {
            tag: HostTag::of(host, me),
            host: (host == device(3)).then_some(host),
            headcount: 2,
            capacity: 16,
            walk_in: false,
            gives_code: false,
        }),
    };
    let answered = [
        // Bix hosts a room of its own.
        seen(bix, device(3), Some(device(3)), true),
        // Cy is in this room on one device, and in the lobby on another.
        seen(cy, device(4), Some(device(THE_HOST)), true),
        seen(cy, device(5), None, true),
        // Amy's answer is from before she left this room, and her app is older.
        seen(amy, device(6), Some(device(THE_HOST)), false),
        // Dee is in a room whose host is no friend who answered.
        seen(dee, device(7), Some(device(9)), true),
        seen(EVE, device(8), None, true),
    ];
    // Gus is in the room on a device the list has for him, and has not answered.
    let members = [device(THE_HOST), me, device(4), device(30)];
    let invited = [account(bix), account(amy)];
    let listed = |hosting: bool, code: bool| {
        let room = Inside {
            members: &members,
            tag,
            hosting,
            code,
            invited: &invited,
        };
        match invitable(&room, &answered, &friends, &HashMap::new(), true) {
            InviteFriendsView::Friends {
                online,
                offline,
                blocked,
                looking,
            } => {
                let rows: Vec<(String, Where, Offer)> = online
                    .into_iter()
                    .map(|f| (f.face.name, f.at, f.offer))
                    .collect();
                let off: Vec<String> = offline.into_iter().map(|f| f.name).collect();
                (rows, off, blocked, looking)
            }
            view => panic!("signed in: {view:?}"),
        }
    };
    let bixs = || Where::Room {
        host: Some("Bix".into()),
    };
    let row = |name: &str, at: Where, offer| (name.to_owned(), at, offer);
    let unknown = Where::Room { host: None };

    let (rows, offline, blocked, looking) = listed(true, false);
    assert_eq!(
        rows,
        [
            row("amy", Where::Open, Offer::Invited),
            row("Bix", bixs(), Offer::Invited),
            row("Dee", unknown.clone(), Offer::Invite),
        ]
    );
    assert_eq!(offline, ["Fay"]);
    assert_eq!((blocked, looking), (None, false));

    // A member sends nothing to an app too old to read it.
    let (rows, _, blocked, _) = listed(false, true);
    assert_eq!(
        rows,
        [
            row("amy", Where::Open, Offer::Update),
            row("Bix", bixs(), Offer::Invited),
            row("Dee", unknown, Offer::Invite),
        ]
    );
    assert_eq!(blocked, None);
    assert_eq!(listed(false, false).2, Some(Blocked::Host));
}

#[test]
fn a_full_room_blocks_the_modal_and_a_quiet_one_keeps_looking_for_a_while() {
    let friends = list(&[(BIX, "Bix", &[])]);
    let tag = HostTag([0; 32]);
    let told = |members: usize, looking: bool| {
        let members: Vec<PeerId> = (0..members as u8).map(|n| device(20 + n)).collect();
        let room = Inside {
            members: &members,
            tag,
            hosting: true,
            code: false,
            invited: &[],
        };
        match invitable(&room, &[], &friends, &HashMap::new(), looking) {
            InviteFriendsView::Friends {
                blocked, looking, ..
            } => (blocked, looking),
            view => panic!("signed in: {view:?}"),
        }
    };
    assert_eq!(told(MAX_MEMBERS - 1, true), (None, true));
    assert_eq!(told(MAX_MEMBERS, false), (Some(Blocked::Full), false));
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
    let follow = spawn(follow_invites(me.rail.clone(), move |cards, _| {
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

/// The friends the view lists as online.
fn online(view: &InviteFriendsView) -> &[OnlineFriend] {
    match view {
        InviteFriendsView::Friends { online, .. } => online,
        InviteFriendsView::SignedOut => &[],
    }
}

fn blocked(view: &InviteFriendsView) -> Option<Blocked> {
    match view {
        InviteFriendsView::Friends { blocked, .. } => *blocked,
        InviteFriendsView::SignedOut => None,
    }
}

/// A friend on a build before members could invite: it answers an ask and takes no watch.
async fn on_an_older_app(me: &Me, discord: u64) -> Pal {
    let pal = Pal::new(discord);
    let endpoint = iroh::Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(pal.key.clone())
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(pal.device(), hint(&endpoint));
    let pass = pass_for(discord, pal.device());
    let answer = Msg::Answer { pass, room: None }.to_bytes();
    tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            let Ok(accepting) = incoming.accept() else {
                continue;
            };
            let Ok(conn) = accepting.await else { continue };
            let Ok((mut send, _asked)) = conn.accept_bi().await else {
                continue;
            };
            let len = (answer.len() as u16).to_be_bytes();
            let _ = send.write_all(&len).await;
            let _ = send.write_all(&answer).await;
            let _ = send.finish();
            conn.closed().await;
        }
    });
    pal
}

/// A friend with the app open in the lobby, which lists the app under test back.
async fn in_the_lobby(me: &Me, discord: u64) -> (Pal, Lobby) {
    let pal = Pal::new(discord);
    let mut book = FriendBook::default();
    book.befriend(ADA);
    pal.link.set_book(book);
    let lobby = Lobby::open(pal.link.clone(), pal.key.clone(), Relays::Disabled)
        .await
        .unwrap();
    me.told
        .hints
        .lock()
        .unwrap()
        .insert(pal.device(), lobby.hint());
    (pal, lobby)
}

#[tokio::test]
async fn a_host_invites_a_listed_friend_who_has_the_app_open() {
    let me = Me::new();
    let (bix, lobby) = in_the_lobby(&me, BIX).await;
    me.befriend(&[(BIX, "Bix", &[bix.device()])]).await;
    // As the app hosts: the lobby shut, then a room on this device's key.
    let _hold = me.rail.hold().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();

    let (tx, mut said) = mpsc::unbounded_channel();
    let page = watch::Sender::new(Page::default());
    let follow = follow_invitable(&room, &me.rail, page.subscribe(), PACE, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        assert_eq!(next(&mut said).await, InviteFriendsView::SignedOut);
        me.sign_in().await;
        // A host's list is ready with the modal shut.
        let view = until(&mut said, |v| !online(v).is_empty()).await;
        let friend = &online(&view)[0];
        assert_eq!(
            (friend.face.name.as_str(), &friend.at, friend.offer),
            ("Bix", &Where::Open, Offer::Invite)
        );

        assert!(send_invite(&me.rail, &room, "00").await.is_err());
        send_invite(&me.rail, &room, &friend.face.key)
            .await
            .unwrap();
        until(&mut said, |v| {
            online(v).first().is_some_and(|f| f.offer == Offer::Invited)
        })
        .await;
        let mut pending = bix.link.invites();
        let arrived = pending.wait_for(|p| p.len() == 1);
        tokio::time::timeout(WAIT, arrived).await.unwrap().unwrap();

        *me.told.pass.lock().unwrap() = None;
        me.rail.reconcile().await;
        until(&mut said, |v| *v == InviteFriendsView::SignedOut).await;
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
    lobby.close().await;
}

#[tokio::test]
async fn a_member_invites_a_friend_while_its_modal_shows_and_stops_asking_a_while_after() {
    let me = Me::new();
    let cy = Pal::new(CY);
    let host_end = endpoint(&cy.key).await;
    let host_at = hint(&host_end);
    let host = Room::host(host_end, "cy".into()).await.unwrap();
    let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let (_, offer) = host
        .invite(POLICY, Some("Member invite".into()))
        .await
        .unwrap();
    let (nova, lobby) = in_the_lobby(&me, BIX).await;
    let echo = on_an_older_app(&me, 91).await;
    me.told.hints.lock().unwrap().insert(cy.device(), host_at);
    me.sign_in().await;
    me.befriend(&[
        (BIX, "Nova", &[nova.device()]),
        (CY, "Cy", &[cy.device()]),
        (90, "Pax", &[]),
        (91, "Echo", &[echo.device()]),
    ])
    .await;
    let _hold = me.rail.hold().await;
    let room = Room::join(endpoint(&me.key).await, &open, "ada".into())
        .await
        .unwrap();

    let pace = Pace {
        linger: Duration::from_millis(500),
        looking: Duration::from_secs(8),
    };
    let (tx, mut said) = mpsc::unbounded_channel();
    let page = watch::Sender::new(Page::default());
    let follow = follow_invitable(&room, &me.rail, page.subscribe(), pace, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        // The host has shared no code yet.
        let view = until(&mut said, |v| blocked(v) == Some(Blocked::Host)).await;
        assert_eq!(online(&view), [], "nobody is asked with the modal shut");
        host.set_member_invite(Some(offer.join_code())).unwrap();
        page.send_modify(|p| p.open = true);
        let both = |v: &InviteFriendsView| blocked(v).is_none() && online(v).len() == 2;
        let view = until(&mut said, both).await;
        let InviteFriendsView::Friends {
            online: rows,
            offline,
            ..
        } = view
        else {
            panic!("signed in");
        };
        // Cy is in the room, so it is in neither list.
        let shown: Vec<(&str, Offer)> = rows
            .iter()
            .map(|f| (f.face.name.as_str(), f.offer))
            .collect();
        assert_eq!(shown, [("Echo", Offer::Update), ("Nova", Offer::Invite)]);
        let off: Vec<&str> = offline.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(off, ["Pax"]);

        let mut asking = room.friends_seen().expect("signed in");
        // The older app would show nothing, so nothing is sent and the member hears why.
        assert_eq!(
            send_invite(&me.rail, &room, &rows[0].face.key).await,
            Err("This friend's AudioMosh needs an update to take your invite.".to_owned())
        );
        send_invite(&me.rail, &room, &rows[1].face.key)
            .await
            .unwrap();
        page.send_modify(|p| p.sent += 1);
        until(&mut said, |v| {
            online(v).get(1).is_some_and(|f| f.offer == Offer::Invited)
        })
        .await;
        let mut pending = nova.link.invites();
        let arrived = pending.wait_for(|p| p.len() == 1);
        let invite = tokio::time::timeout(WAIT, arrived).await.unwrap().unwrap()[0];
        let tag = HostTag::of(cy.device(), nova.device());
        assert_eq!(invite.via, Via::Member { tag });

        let closed = Instant::now();
        page.send_modify(|p| p.open = false);
        let ended = tokio::time::timeout(WAIT, asking.wait_for(|_| false)).await;
        assert!(ended.expect("the asking ended").is_err());
        assert!(closed.elapsed() >= pace.linger, "not at once");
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

    let (tx, mut said) = mpsc::unbounded_channel::<InviteFriendsView>();
    let page = watch::Sender::new(Page::default());
    let follow = follow_invitable(&room, &me.rail, page.subscribe(), PACE, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        next(&mut said).await;
        // Which of the changes the follow hears first is random, so go round many times.
        for n in 0..40 {
            let (discord, name) = (1_000 + n, format!("friend {n}"));
            let (pal, lobby) = in_the_lobby(&me, discord).await;

            // One reconcile renews the pass, which replaces the link, and reads a new list.
            let old = *me.told.pass.lock().unwrap();
            let renewed = loop {
                let pass = pass_for(ADA, me.device());
                if Some(pass) != old {
                    break pass;
                }
            };
            *me.told.pass.lock().unwrap() = Some(renewed);
            me.befriend(&[(discord, &name, &[pal.device()])]).await;
            until(&mut said, |v| online(v).iter().any(|f| f.face.name == name)).await;
            lobby.close().await;
        }
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn a_host_may_invite_before_its_room_says_it_hosts() {
    let me = Me::new();
    let _hold = me.rail.hold().await;
    me.sign_in().await;
    let room = Room::host(endpoint(&me.key).await, "ada".into())
        .await
        .unwrap();
    // The room's own task has not run yet, as on a busy machine. It says so a moment later.
    assert!(!room.gate_watch().borrow().hosting, "not hosting yet");

    let (tx, mut said) = mpsc::unbounded_channel::<InviteFriendsView>();
    let page = watch::Sender::new(Page::default());
    let follow = follow_invitable(&room, &me.rail, page.subscribe(), PACE, move |view| {
        let _ = tx.send(view.clone());
    });
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        first = next(&mut said) => assert!(
            matches!(first, InviteFriendsView::Friends { blocked: None, .. }),
            "{first:?}"
        ),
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
    let (tx, mut told) = mpsc::unbounded_channel::<InviteFriendsView>();
    let (rail, kept) = (me.rail.clone(), said.clone());
    let follow = spawn(async move {
        keep_invitable(&room, &rail, &kept, PACE, move |view| {
            let _ = tx.send(view.clone());
        })
        .await;
    });
    let view = next(&mut told).await;
    assert_eq!(said.invitable(), Some(view));
    said.page.send_modify(|p| p.open = true);

    // As a room closes: its tasks are aborted.
    follow.abort();
    let _ = follow.await;
    assert_eq!(said.invitable(), None);
    assert!(!said.page.borrow().open, "no later room shows the modal");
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

    let (tx, mut said) = mpsc::unbounded_channel::<InviteFriendsView>();
    let page = watch::Sender::new(Page::default());
    let follow = follow_invitable(&room, &me.rail, page.subscribe(), PACE, move |view| {
        let _ = tx.send(view.clone());
    });
    let script = async {
        next(&mut said).await;
        let mut asking = room.friends_seen().expect("signed in");
        room.transfer(guest.me()).await.unwrap();
        // The new host has shared no code, so this member may invite nobody.
        until(&mut said, |v| blocked(v) == Some(Blocked::Host)).await;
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
    befriend_rig(&me, rig).await;
    me
}

async fn befriend_rig(me: &Me, rig: &Rig) {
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

/// Bix invited the app as a member of Cy's room, and now his app takes every ask and answers none.
/// Returns the app, the invite, and word of each Fetch that reaches Bix.
async fn invited_by_a_friend_who_went_quiet() -> (Me, Pending, mpsc::UnboundedReceiver<()>) {
    let me = Me::new();
    let bix = SecretKey::generate();
    let quiet = iroh::Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(bix.clone())
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    let at = hint(&quiet);
    me.told.hints.lock().unwrap().insert(device_of(&bix), at);
    me.sign_in().await;
    me.befriend(&[(BIX, "Bix", &[device_of(&bix)])]).await;

    let invite = MemberInvite {
        host: HostTag::of(device(9), me.device()),
        headcount: 2,
        capacity: 16,
    };
    let pass = pass_for(BIX, device_of(&bix));
    let frame = Msg::MemberInvite { pass, invite }.to_bytes();
    let conn = quiet
        .connect(dial(me.device(), &me.opens().await), ALPN)
        .await
        .unwrap();
    let (mut send, _recv) = conn.open_bi().await.unwrap();
    let len = (frame.len() as u16).to_be_bytes();
    send.write_all(&len).await.unwrap();
    send.write_all(&frame).await.unwrap();
    send.finish().unwrap();
    let card = card_of(&me, account(BIX)).await;
    let invite = me.rail.invite(&card).unwrap();

    let (tx, fetches) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(incoming) = quiet.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let conn = incoming.await.ok()?;
                let (_send, mut recv) = conn.accept_bi().await.ok()?;
                let mut len = [0; 2];
                recv.read_exact(&mut len).await.ok()?;
                let mut frame = vec![0; u16::from_be_bytes(len).into()];
                recv.read_exact(&mut frame).await.ok()?;
                if let Ok(Msg::Fetch { .. }) = Msg::parse(&frame) {
                    let _ = tx.send(());
                }
                conn.closed().await;
                Some(())
            });
        }
    });
    (me, invite, fetches)
}

#[tokio::test]
async fn a_friend_slow_to_give_the_code_delays_nothing_else_on_the_rail() {
    let (me, invite, mut fetches) = invited_by_a_friend_who_went_quiet().await;
    let handed = me.books_handed().await;
    let rail = me.rail.clone();
    let joining = tokio::spawn(async move { invite_ticket(&rail, &invite).await });
    next(&mut fetches).await;

    me.befriend(&[(BIX, "Bix", &[]), (CY, "Cy", &[])]).await;
    assert!(!joining.is_finished(), "the rail was held for the fetch");
    assert_eq!(me.books_handed().await, handed + 1);
    assert!(me.rail.ticket_to_ask("00").await.is_none());
    assert!(!joining.is_finished(), "the rail was held for the fetch");
    joining.abort();
}

#[tokio::test]
async fn signing_out_ends_a_join_that_waits_for_a_friends_code() {
    let (me, invite, mut fetches) = invited_by_a_friend_who_went_quiet().await;
    let rail = me.rail.clone();
    let joining = tokio::spawn(async move { invite_ticket(&rail, &invite).await });
    next(&mut fetches).await;

    *me.told.pass.lock().unwrap() = None;
    me.rail.reconcile().await;
    assert!(me.rail.link().is_none());
    assert_eq!(
        joining.await.unwrap().unwrap_err(),
        "That invite is no longer there."
    );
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

#[tokio::test]
async fn a_muted_friends_invite_has_no_card_until_the_friend_is_unmuted() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    let (tx, mut said) = mpsc::unbounded_channel::<Vec<FriendInviteView>>();
    let follow = spawn(follow_invites(me.rail.clone(), move |cards, _| {
        let _ = tx.send(cards.clone());
    }));
    let card = rig.bix_invites(&me, me.opens().await).await;
    until(&mut said, |c| c.len() == 1).await;

    assert!(me.rail.set_muted(&card, true).await);
    until(&mut said, Vec::is_empty).await;
    assert_eq!(me.rail.invite(&card), None);
    let muted = me.rail.muted().await;
    let names: Vec<&str> = muted.iter().map(|f| f.name.as_str()).collect();
    assert_eq!((names, muted[0].key.clone()), (vec!["Bix"], card.clone()));

    // Bix tries again: the app takes the invite and shows nothing.
    rig.member.invite_friend(account(ADA)).await.unwrap();
    card_of(&me, account(BIX)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(said.try_recv().is_err(), "no card");
    assert_eq!(me.rail.invite(&card), None);

    assert!(me.rail.set_muted(&card, false).await);
    assert_eq!(me.rail.muted().await, []);
    until(&mut said, |c| c.len() == 1).await;
    assert!(!me.rail.set_muted("00", true).await, "no such friend");
    follow.abort();
}

#[tokio::test]
async fn a_card_reaches_an_app_in_a_room_and_flashes_its_window_at_most_every_30_seconds() {
    let rig = Rig::new().await;
    let me = Me::new();
    // The app is in a room of its own, so its lobby never opens.
    let _hold = me.rail.hold().await;
    befriend_rig(&me, &rig).await;
    let mine = endpoint(&me.key).await;
    let at = hint(&mine);
    let _room = Room::host(mine, "ada".into()).await.unwrap();
    assert!(me.lobby().await.is_none());
    let (tx, mut said) = mpsc::unbounded_channel::<(Vec<String>, bool)>();
    let follow = spawn(follow_invites(me.rail.clone(), move |cards, flash| {
        let names = cards.iter().map(|c| c.from.name.clone()).collect();
        let _ = tx.send((names, flash));
    }));
    assert_eq!(next(&mut said).await, (vec![], false));

    rig.bix_invites(&me, at.clone()).await;
    assert_eq!(next(&mut said).await, (vec!["Bix".to_owned()], true));
    rig.cy.knows(&[(ADA, me.device(), at.clone())]);
    rig.host.invite_friend(account(ADA)).await.unwrap();
    let both = vec!["Bix".to_owned(), "Cy".to_owned()];
    assert_eq!(next(&mut said).await, (both, false), "too soon to flash");

    me.told.later_ms.store(31_000, SeqCst);
    rig.member.invite_friend(account(ADA)).await.unwrap();
    let both = vec!["Cy".to_owned(), "Bix".to_owned()];
    assert_eq!(next(&mut said).await, (both, true));
    follow.abort();
}

#[tokio::test]
async fn a_members_card_names_the_host_who_is_a_friend_and_answered() {
    let rig = Rig::new().await;
    // Cy lists the app, so the app's lobby hears that Cy hosts.
    let me = with_friends(&rig).await;
    rig.cy.knows(&[(ADA, me.device(), PeerAddr::default())]);
    me.shows(|view| {
        let rooms = matches!(view, FriendsView::Friends { rooms, .. } if !rooms.is_empty());
        rooms && format!("{view:?}").contains("host_name: Some(\"Cy\")")
    })
    .await;
    let (tx, mut said) = mpsc::unbounded_channel::<Vec<FriendInviteView>>();
    let follow = spawn(follow_invites(me.rail.clone(), move |cards, _| {
        let _ = tx.send(cards.clone());
    }));
    rig.bix_invites(&me, me.opens().await).await;
    let cards = until(&mut said, |c| !c.is_empty()).await;
    let host = Some("Cy".into());
    assert_eq!(cards[0].to, InviteTo::Member { host });
    follow.abort();
}

/// Two members of one room invite the app, and it joins on one of the invites.
#[tokio::test]
async fn an_invite_into_the_room_i_am_in_has_no_card() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    rig.bix_invites(&me, me.opens().await).await;
    let _hold = me.rail.hold().await;
    let (_, open) = rig.host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let room = Room::join(endpoint(&me.key).await, &open, "ada".into())
        .await
        .unwrap();
    let card = face_key(account(BIX));
    let gone = async {
        while me.rail.invite(&card).is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::select! {
        () = drop_invites_from_members(&room, &me.rail) => panic!("it runs while the room does"),
        gone = tokio::time::timeout(Duration::from_secs(3), gone) => gone.expect("the card went"),
    }
}

#[tokio::test]
async fn a_room_that_ends_during_the_check_keeps_the_invites_card() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    let card = rig.bix_invites(&me, me.opens().await).await;
    let _hold = me.rail.hold().await;
    let other = Room::host(endpoint(&SecretKey::generate()).await, "eve".into())
        .await
        .unwrap();
    let (_, open) = other.invite(InvitePolicy::OPEN, None).await.unwrap();
    let room = Room::join(endpoint(&me.key).await, &open, "ada".into())
        .await
        .unwrap();
    other.end().await;
    let mut state = room.state();
    let ended = async { while state.changed().await.is_ok() {} };
    tokio::time::timeout(WAIT, ended).await.expect("it ended");

    assert!(check_invite(&me.rail, &room, &card).await.is_err());
    assert!(me.rail.invite(&card).is_some(), "Bix's invite still stands");
}

/// A join reads the rail while the cards follow the same answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_and_the_cards_never_wait_on_each_other() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    rig.bix_invites(&me, me.opens().await).await;
    let follow = spawn(follow_invites(me.rail.clone(), |_, _| {}));
    let runtime = tokio::runtime::Handle::current();
    let threads = [0, 1, 2].map(|n| {
        let (rail, runtime) = (me.rail.clone(), runtime.clone());
        let (tx, steps) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for _ in 0..300 {
                for _ in 0..1_000 {
                    match n {
                        0 => drop(rail.0.seen.send_replace(Vec::new())),
                        _ => drop(runtime.block_on(rail.ticket_to_ask("00"))),
                    }
                }
                let _ = tx.send(());
            }
        });
        steps
    });
    // A busy machine makes the whole run slow. Only a stuck thread takes this long for one step.
    for steps in threads {
        for _ in 0..300 {
            let step = tokio::task::block_in_place(|| steps.recv_timeout(Duration::from_secs(20)));
            step.expect("no thread is stuck");
        }
    }
    follow.abort();
}

#[tokio::test]
async fn the_muted_list_loads_every_picture_at_once() {
    let told = Told {
        pictures: Some(Arc::new(Semaphore::new(0))),
        ..Told::default()
    };
    let me = Me::with(told);
    let avatar = "0123456789abcdef0123456789abcdef";
    let friends = [BIX, CY].map(|id| {
        serde_json::json!({ "id": id.to_string(), "name": "x", "avatar": avatar, "mutedInvites": true })
    });
    let text = serde_json::json!({ "friends": friends }).to_string();
    *me.told.friends.lock().unwrap() = Friends::parse(&text);
    let asked = async {
        while me.told.pictures_asked.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = me.rail.muted() => panic!("no picture may load yet"),
        asked = tokio::time::timeout(Duration::from_secs(3), asked) => asked.expect("both asked"),
    }
}

/// A new friends list may come at any time. The cards borrow the friends and then the answers,
/// so a join that borrowed them the other way round would wait on the cards, and they on it, as
/// soon as a writer stood between the two borrows of each.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_friends_list_stalls_neither_a_join_nor_the_cards() {
    let rig = Rig::new().await;
    let me = with_friends(&rig).await;
    rig.bix_invites(&me, me.opens().await).await;
    let follow = spawn(follow_invites(me.rail.clone(), |_, _| {}));
    let threads = [0, 1, 2].map(|n| {
        let rail = me.rail.clone();
        let (tx, steps) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for _ in 0..300 {
                for _ in 0..1_000 {
                    match n {
                        0 => drop(rail.0.seen.send_replace(Vec::new())),
                        1 => rail.0.friends.send_modify(|_| {}),
                        _ => drop(rail.door("00")),
                    }
                }
                let _ = tx.send(());
            }
        });
        steps
    });
    // A busy machine makes the whole run slow. Only a stuck thread takes this long for one step.
    for steps in threads {
        for _ in 0..300 {
            let step = tokio::task::block_in_place(|| steps.recv_timeout(Duration::from_secs(20)));
            step.expect("no thread is stuck");
        }
    }
    follow.abort();
}

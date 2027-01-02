//! Two signed-in Discord friends who never shared a room, each with the app's own store and rail.
//! Each has a stand-in for Discord and the pass service, since one stand-in knows one account.
//! The directory's answers are set by hand, and so is where to dial a device, which the device
//! key alone finds outside a test.

use mosh_engine::discord::stub::{CODE, Stub, USER_ID};
use mosh_engine::load_or_create_identity;

use super::*;
use crate::discord::{DiscordStore, Files, Pictures};
use tokio::sync::oneshot;

const CHECK_IN: &str = "POST /v1/directory";

type Hints = Arc<Mutex<HashMap<PeerId, PeerAddr>>>;

/// What [`App`] is to the running app, over a store and a config folder of its own.
struct StoreWorld {
    store: Arc<DiscordStore>,
    key: SecretKey,
    hints: Hints,
    shown: watch::Sender<FriendsView>,
}

impl World for StoreWorld {
    fn pass(&self) -> Option<Pass> {
        self.store.pass()
    }

    fn friends(&self) -> Option<Friends> {
        self.store.friends()
    }

    fn device(&self) -> Option<SecretKey> {
        Some(self.key.clone())
    }

    fn note_heard(&self, discord: DiscordId, device: PeerId) {
        self.store.note_heard(discord, device);
    }

    fn mute_invites(&self, friend: FriendId, muted: bool) {
        self.store.mute_invites(friend, muted);
    }

    fn picture(&self, _friend: FriendId) -> BoxFuture<Option<String>> {
        Box::pin(async { None })
    }

    fn show(&self, view: &FriendsView) {
        self.shown.send_replace(view.clone());
    }

    fn hint(&self, device: PeerId) -> PeerAddr {
        let hints = self.hints.lock().unwrap();
        hints.get(&device).cloned().unwrap_or_default()
    }
}

struct Person {
    folder: std::path::PathBuf,
    stub: Stub,
    store: Arc<DiscordStore>,
    rail: Rail,
    device: PeerId,
    shown: watch::Sender<FriendsView>,
}

impl Drop for Person {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn json(body: serde_json::Value) -> (u16, String, Vec<u8>) {
    (200, String::new(), body.to_string().into_bytes())
}

impl Person {
    /// The account `id`, whose one Discord friend is `friend`, on a new device.
    async fn new(id: u64, name: &str, friend: (u64, &str), hints: &Hints) -> Person {
        let folder =
            std::env::temp_dir().join(format!("mosh-directory-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let identity = folder.join("identity.key");
        let key = load_or_create_identity(&identity).unwrap();
        let device = device_of(&key);
        let stub = Stub::start().await;
        {
            let mut record = stub.record();
            record.instead.insert(
                "GET /api/users/@me".into(),
                json(serde_json::json!({ "id": id.to_string(), "username": name })),
            );
            let user = serde_json::json!({ "id": friend.0.to_string(), "username": friend.1 });
            record.instead.insert(
                "GET /api/users/@me/relationships".into(),
                json(serde_json::json!([{ "type": 1, "user": user }])),
            );
            // The stand-in signs passes for one account only.
            if id != USER_ID {
                let pass = pass_for(id, device);
                record.instead.insert(
                    "POST /v1/pass".into(),
                    json(serde_json::json!({
                        "pass": pass.to_bytes().map(|b| format!("{b:02x}")).concat(),
                        "expires_at_ms": pass.expires_at_ms(),
                    })),
                );
            }
        }
        let files = Files {
            account: Some(folder.join("discord.json")),
            friends: Some(folder.join("friends.json")),
        };
        let store = Arc::new(DiscordStore::load(
            stub.config(),
            files,
            Pictures::over(None),
            Some(identity),
            true,
            |_| {},
        ));
        let shown = watch::Sender::default();
        let world = StoreWorld {
            store: store.clone(),
            key,
            hints: hints.clone(),
            shown: shown.clone(),
        };
        let rail = Rail::new(world, pinned(), Relays::Disabled);
        Person {
            folder,
            stub,
            store,
            rail,
            device,
            shown,
        }
    }

    /// The directory's next answers: the friend `id` is listed at these devices.
    fn directory_lists(&self, id: u64, devices: &[PeerId]) {
        let friends = match devices {
            [] => Vec::new(),
            _ => {
                let devices: Vec<String> = devices.iter().map(hex).collect();
                vec![serde_json::json!({ "id": id.to_string(), "devices": devices })]
            }
        };
        let answer = serde_json::json!({ "expires_at_ms": unix_ms(), "friends": friends });
        self.stub
            .record()
            .instead
            .insert(CHECK_IN.into(), json(answer));
    }

    async fn sign_in(&self) {
        let approve = format!("code={CODE}");
        let browser = self.stub.browser(&[&approve]);
        self.store.sign_in(browser).await.unwrap();
        self.rail.reconcile().await;
    }

    async fn lobby(&self) -> PeerAddr {
        let held = self.rail.0.state.lock().await;
        held.lobby.as_ref().expect("an open lobby").lobby.hint()
    }

    /// Waits until the rail shows a friend named `name` with AudioMosh open.
    async fn sees(&self, name: &str) {
        let mut shown = self.shown.subscribe();
        let found = shown.wait_for(|v| {
            matches!(v, FriendsView::Friends { open, .. } if open.iter().any(|f| f.name == name))
        });
        tokio::time::timeout(WAIT, found)
            .await
            .unwrap_or_else(|_| panic!("{name} never showed"))
            .unwrap();
    }

    fn check_ins(&self) -> usize {
        let record = self.stub.record();
        record.requests.iter().filter(|r| *r == CHECK_IN).count()
    }
}

#[tokio::test]
async fn friends_who_never_shared_a_room_see_each_other_after_each_checked_in() {
    let hints = Hints::default();
    let ada = Person::new(USER_ID, "ada", (BIX, "bix"), &hints).await;
    let bix = Person::new(BIX, "bix", (ADA, "ada"), &hints).await;

    // Ada is first: nobody is listed yet, so she has nobody to ask.
    ada.directory_lists(BIX, &[]);
    ada.sign_in().await;
    let at = ada.lobby().await;
    hints.lock().unwrap().insert(ada.device, at);

    // Bix's check-in names Ada's device, and his lobby asks it.
    bix.directory_lists(ADA, &[ada.device]);
    bix.sign_in().await;
    bix.sees("ada").await;
    let heard = async {
        let knows = |f: Friends| f.iter().any(|f| f.heard() == [bix.device]);
        while !ada.store.friends().is_some_and(knows) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(WAIT, heard)
        .await
        .expect("Ada learned Bix's device from his ask");

    // Ada learned Bix's device from that ask. Here the test says where it is, and her next
    // reconcile asks there.
    let at = bix.lobby().await;
    hints.lock().unwrap().insert(bix.device, at);
    ada.directory_lists(BIX, &[bix.device]);
    let later = unix_ms() + mosh_core::discord::FRIENDS_GAP_MS;
    ada.store.refresh(later).await;
    ada.rail.reconcile().await;
    ada.sees("bix").await;
    assert_eq!((ada.check_ins(), bix.check_ins()), (2, 1));

    // Nothing either page got names a device, a token or an account.
    for (person, other) in [(&ada, &bix), (&bix, &ada)] {
        let view = serde_json::to_string(&person.rail.view()).unwrap();
        let account = serde_json::to_string(&person.store.show(unix_ms())).unwrap();
        for secret in [
            hex(&person.device),
            hex(&other.device),
            "access-1".into(),
            ADA.to_string(),
            BIX.to_string(),
        ] {
            assert!(
                !view.contains(&secret) && !account.contains(&secret),
                "{view} {account}"
            );
        }
    }
}

/// A room a [`Person`] hosts as the app does, with what keeps it as the app would.
struct Hosted {
    room: Arc<Room>,
    at: iroh::EndpointAddr,
    _hold: RoomHold,
    _walk_in: watch::Sender<bool>,
    _friends: watch::Sender<Option<Arc<[u64]>>>,
}

impl Person {
    fn key(&self) -> SecretKey {
        load_or_create_identity(&self.folder.join("identity.key")).unwrap()
    }

    fn profile(&self, name: &str) -> mosh_core::room::Profile {
        mosh_core::room::Profile {
            pass: self.store.pass(),
            ..name.to_string().into()
        }
    }

    /// Hosts as the app's Host button does: the hold shuts the lobby, the room binds this
    /// device's key, and the friends door hands the gate the friends list and tells the rail's
    /// link. `walk_in` is "Friends can walk in".
    async fn hosts(&self, name: &str, walk_in: bool, hints: &Hints) -> Hosted {
        let hold = self.rail.hold().await;
        let ep = endpoint(&self.key()).await;
        hints.lock().unwrap().insert(self.device, hint(&ep));
        let at = ep.addr();
        let room = Room::host_believing(ep, self.profile(name), pinned());
        let room = Arc::new(room.await.unwrap());
        let walk_in = watch::Sender::new(walk_in);
        let listed = self.store.friends().unwrap();
        let ids: Arc<[u64]> = listed.iter().map(|f| f.id.get()).collect();
        let friends = watch::Sender::new(Some(ids));
        let (rail, n, followed) = (self.rail.clone(), self.rail.next_room(), room.clone());
        let (w, f) = (walk_in.subscribe(), friends.subscribe());
        tokio::spawn(async move {
            let told = move |open| rail.set_walk_in_open(n, open);
            crate::friends_door::follow_room(&followed, w, f, told).await
        });
        Hosted {
            room,
            at,
            _hold: hold,
            _walk_in: walk_in,
            _friends: friends,
        }
    }

    /// Waits until the rail shows a room, and gives it.
    async fn sees_room(&self) -> view::FriendRoom {
        let mut shown = self.shown.subscribe();
        let found = shown
            .wait_for(|v| matches!(v, FriendsView::Friends { rooms, .. } if !rooms.is_empty()));
        let view = tokio::time::timeout(WAIT, found)
            .await
            .unwrap_or_else(|_| panic!("no room showed: {:?}", self.rail.view()))
            .unwrap()
            .clone();
        let FriendsView::Friends { mut rooms, .. } = view else {
            unreachable!("matched above");
        };
        rooms.remove(0)
    }

    /// Joins as the rail's button does: the door the rail names for `room`, on the host's key
    /// with the asking token and this device's pass. `knocking` hears when the host has this
    /// friend wait. `at` stands in for the address lookup, which loopback has none of.
    async fn joins(
        &self,
        name: &str,
        room: &view::FriendRoom,
        at: &iroh::EndpointAddr,
        knocking: Option<oneshot::Sender<()>>,
    ) -> Room {
        let ticket = self.rail.ticket_to_ask(&room.key).await;
        let mut ticket = ticket.expect("the rail has a ticket to ask with");
        let _hold = self.rail.hold().await;
        assert_eq!(ticket.addr.id, at.id);
        ticket.addr = at.clone();
        let me = self.profile(name);
        Room::join_knocking(endpoint(&self.key()).await, &ticket, me, knocking)
            .await
            .expect("the host lets a friend in")
    }
}

/// The whole path for two friends who never shared a room: Ada hosts, Bix's check-in names her
/// device, his rail shows her room with Join, and he walks in on his pass with no link.
#[tokio::test]
async fn a_friend_found_by_the_directory_walks_into_the_room() {
    let hints = Hints::default();
    let ada = Person::new(USER_ID, "ada", (BIX, "bix"), &hints).await;
    let bix = Person::new(BIX, "bix", (ADA, "ada"), &hints).await;
    ada.directory_lists(BIX, &[]);
    ada.sign_in().await;
    let hosted = ada.hosts("ada", true, &hints).await;

    bix.directory_lists(ADA, &[ada.device]);
    bix.sign_in().await;
    let shown = bix.sees_room().await;
    assert_eq!(shown.host_name.as_deref(), Some("ada"));
    assert!(shown.can_join);
    assert!(!shown.can_ask);
    let joined = bix.joins("bix", &shown, &hosted.at, None).await;

    let state = hosted.room.state().borrow().clone();
    let bix_there = &state.members[&joined.me()];
    assert!(bix_there.verified, "the host shows the verified mark");
    // Neither had the other's device from a room: hers came from the directory, his from his ask.
    let ada_kept = ada.store.friends().unwrap();
    let kept = ada_kept.iter().next().unwrap();
    assert_eq!((kept.devices().len(), kept.listed().len()), (0, 0));
}

/// "Friends can walk in" is off. Bix still sees Ada's room, now with Ask to join: his app dials
/// her gate, she gets a knock that names no link, and her Admit lets him in.
#[tokio::test]
async fn with_walk_in_off_a_friend_found_by_the_directory_asks_and_the_host_admits() {
    let hints = Hints::default();
    let ada = Person::new(USER_ID, "ada", (BIX, "bix"), &hints).await;
    let bix = Person::new(BIX, "bix", (ADA, "ada"), &hints).await;
    ada.directory_lists(BIX, &[]);
    ada.sign_in().await;
    let hosted = ada.hosts("ada", false, &hints).await;

    bix.directory_lists(ADA, &[ada.device]);
    bix.sign_in().await;
    let shown = bix.sees_room().await;
    assert_eq!(shown.host_name.as_deref(), Some("ada"));
    assert_eq!((shown.can_join, shown.can_ask), (false, true));

    let (knocking, knocked) = oneshot::channel();
    let joining = bix.joins("bix", &shown, &hosted.at, Some(knocking));
    let admits = async {
        tokio::time::timeout(WAIT, knocked)
            .await
            .expect("Bix heard that he waits for the host")
            .unwrap();
        let mut gate = hosted.room.gate_watch();
        let gate = gate
            .wait_for(|g| !g.knocks.is_empty())
            .await
            .unwrap()
            .clone();
        let friends = ada.store.friends();
        let card = &crate::invites::gate_ui(&gate, &["ada"], friends.as_ref()).knocks[0];
        // The card names him by Ada's own friends list, whatever name he typed.
        assert_eq!(
            (card.name.as_str(), card.friend.as_deref(), card.invite),
            ("bix", Some("bix"), None)
        );
        hosted.room.admit(gate.knocks[0].id).unwrap();
    };
    let (joined, ()) = tokio::join!(joining, admits);
    let state = hosted.room.state().borrow().clone();
    assert!(state.members[&joined.me()].verified);
}

/// Cy sees his friend Bix in a room. Its host, Ada, is nobody Cy knows: no friend, no shared
/// room. The rail still offers Ask to join, because Bix's app gives the code Ada shares for her
/// members' friends. Cy's app fetches it from Bix, knocks at Ada's gate, and her Admit lets him
/// in. Ada's device is never told to Cy's page, and Cy learns it only from his own friend.
#[tokio::test]
async fn a_friend_who_sees_a_guest_asks_the_host_it_never_met_through_that_guest() {
    let hints = Hints::default();
    let ada = Person::new(USER_ID, "ada", (BIX, "bix"), &hints).await;
    let bix = Person::new(BIX, "bix", (CY, "cy"), &hints).await;
    let cy = Person::new(CY, "cy", (BIX, "bix"), &hints).await;
    for (person, friend) in [(&ada, BIX), (&bix, CY), (&cy, BIX)] {
        person.directory_lists(friend, &[]);
    }
    ada.sign_in().await;
    let hosted = ada.hosts("ada", false, &hints).await;
    let everyone_knocks = mosh_core::invite::InvitePolicy {
        ttl_ms: Some(15 * 60_000),
        max_uses: None,
        approval: true,
        always_ask: true,
        shared_knocks: true,
    };
    let open = mosh_core::invite::InvitePolicy::OPEN;
    let (_, mut way_in) = hosted.room.invite(open, None).await.unwrap();
    way_in.addr = hosted.at.clone();
    let (offer, shared) = hosted.room.invite(everyone_knocks, None).await.unwrap();

    // Bix is Ada's guest, on his own device's key, as the app joins.
    bix.sign_in().await;
    let _bix_hold = bix.rail.hold().await;
    let bix_ep = endpoint(&bix.key()).await;
    hints.lock().unwrap().insert(bix.device, hint(&bix_ep));
    let bix_room = Room::join(bix_ep, &way_in, bix.profile("bix"))
        .await
        .unwrap();
    cy.directory_lists(BIX, &[bix.device]);
    cy.sign_in().await;
    // Ada shares no code yet, so Bix's app holds none and Cy's card offers nothing to press.
    let room = cy.sees_room().await;
    assert_eq!((room.can_join, room.can_ask), (false, false));
    assert!(cy.rail.ticket_to_ask(&room.key).await.is_none());
    hosted
        .room
        .set_member_invite(Some(shared.join_code()))
        .unwrap();
    let mut code = bix_room.member_invite();
    tokio::time::timeout(WAIT, code.wait_for(Option::is_some))
        .await
        .expect("Bix holds Ada's code")
        .unwrap();

    let mut shown = cy.shown.subscribe();
    let asks = shown.wait_for(
        |v| matches!(v, FriendsView::Friends { rooms, .. } if rooms.iter().any(|r| r.can_ask)),
    );
    tokio::time::timeout(WAIT, asks)
        .await
        .unwrap_or_else(|_| panic!("no room to ask at: {:?}", cy.rail.view()))
        .unwrap();
    let room = cy.sees_room().await;
    assert_eq!((room.host_name.as_deref(), room.can_join), (None, false));
    let page = serde_json::to_string(&cy.rail.view()).unwrap();
    assert!(!page.contains(&hex(&ada.device)), "{page}");

    let (knocking, knocked) = oneshot::channel();
    let joining = cy.joins("cy", &room, &hosted.at, Some(knocking));
    let admits = async {
        tokio::time::timeout(WAIT, knocked)
            .await
            .expect("Cy heard that he waits for the host")
            .unwrap();
        let mut gate = hosted.room.gate_watch();
        let gate = gate
            .wait_for(|g| !g.knocks.is_empty())
            .await
            .unwrap()
            .clone();
        assert_eq!(gate.knocks[0].via.invite(), Some(offer));
        hosted.room.admit(gate.knocks[0].id).unwrap();
    };
    let (joined, ()) = tokio::join!(joining, admits);
    let state = hosted.room.state().borrow().clone();
    assert_eq!(state.members.len(), 3);
    assert!(state.members.contains_key(&joined.me()));
}

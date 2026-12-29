//! Two signed-in Discord friends who never shared a room, each with the app's own store and rail.
//! Each has a stand-in for Discord and the pass service, since one stand-in knows one account.
//! The directory's answers are set by hand, and so is where to dial a device, which the device
//! key alone finds outside a test.

use mosh_engine::discord::stub::{CODE, Stub, USER_ID};
use mosh_engine::load_or_create_identity;

use super::*;
use crate::discord::{DiscordStore, Files, Pictures};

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

    fn picture(&self, _friend: DiscordId) -> BoxFuture<Option<String>> {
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

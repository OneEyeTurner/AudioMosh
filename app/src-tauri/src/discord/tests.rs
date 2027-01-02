//! The store against the engine's stand-in for Discord and the pass service.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mosh_core::discord::{Account, FRIENDS_GAP_MS, PassRefusal};
use mosh_core::friends::Friends;
use mosh_core::ids::PeerId;
use mosh_core::pass::{KeyId, ServiceKey};
use mosh_engine::discord::stub::{CODE, LISTED, SLOW, Stub, USER_ID, service_public, unix_ms};
use mosh_engine::load_or_create_identity;

use super::view::notice;
use super::{DiscordAccount, DiscordStore, Files, Pictures};

const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;
const TOKEN: &str = "POST /api/oauth2/token";
const PASS: &str = "POST /v1/pass";
const FRIENDS: &str = "GET /api/users/@me/relationships";
const ME: &str = "GET /api/users/@me";
const REVOKE: &str = "POST /api/oauth2/token/revoke";
const CHECK_IN: &str = "POST /v1/directory";
const REMOVE: &str = "POST /v1/directory/remove";

type Heard = Arc<Mutex<Vec<DiscordAccount>>>;

fn told(heard: &Heard) -> Vec<DiscordAccount> {
    std::mem::take(&mut heard.lock().unwrap())
}

/// A config folder of one test, with its own identity key.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("mosh-discord-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn files(&self) -> Files {
        Files {
            account: Some(self.0.join("discord.json")),
            friends: Some(self.0.join("friends.json")),
        }
    }

    fn store(&self, stub: &Stub) -> DiscordStore {
        self.heard_store(stub).0
    }

    /// A store and every account it tells the page.
    fn heard_store(&self, stub: &Stub) -> (DiscordStore, Heard) {
        self.load(stub, true)
    }

    /// A store with "List this device for Discord friends" off.
    fn unlisted_store(&self, stub: &Stub) -> DiscordStore {
        self.load(stub, false).0
    }

    fn load(&self, stub: &Stub, find_me: bool) -> (DiscordStore, Heard) {
        let heard = Heard::default();
        let page = heard.clone();
        let store = DiscordStore::load(
            stub.config(),
            self.files(),
            Pictures::over(Some(self.0.join("pictures"))),
            Some(self.0.join("identity.key")),
            find_me,
            move |account| page.lock().unwrap().push(account.clone()),
        );
        (store, heard)
    }

    fn account(&self) -> Option<Account> {
        Account::parse(&std::fs::read_to_string(self.0.join("discord.json")).ok()?)
    }

    /// How many pictures the cache holds.
    fn pictures(&self) -> usize {
        std::fs::read_dir(self.0.join("pictures")).map_or(0, |d| {
            d.filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".png")
            })
            .count()
        })
    }

    /// The devices `friends.json` keeps as listed for the friend with `id`.
    fn listed(&self, id: u64) -> Vec<PeerId> {
        let text = std::fs::read_to_string(self.0.join("friends.json")).unwrap();
        let friends = Friends::parse(&text).unwrap();
        let friend = friends.iter().find(|f| f.id.get() == id).unwrap();
        friend.listed().to_vec()
    }

    fn has(&self, name: &str) -> bool {
        Path::exists(&self.0.join(name))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Signs in. The store stamps the check-in or removal it ends with from the real clock, so a
/// test reads its own `now` after this: an earlier `now` is a clock set back, and that is due.
async fn sign_in(store: &DiscordStore, stub: &Stub) -> DiscordAccount {
    let approve = format!("code={CODE}");
    store.sign_in(stub.browser(&[&approve])).await.unwrap()
}

fn down(status: u16, error: &str) -> (u16, String, Vec<u8>) {
    let body = format!(r#"{{"error":"{error}"}}"#);
    (status, String::new(), body.into_bytes())
}

fn asked(stub: &Stub, line: &str) -> usize {
    stub.record().requests.iter().filter(|r| *r == line).count()
}

/// A `200` answer of the stub's.
fn ok(body: serde_json::Value) -> (u16, String, Vec<u8>) {
    (200, String::new(), body.to_string().into_bytes())
}

/// Signs in while Discord withholds the friends list, then lets the stub give it again.
async fn sign_in_without_friends(store: &DiscordStore, stub: &Stub) -> DiscordAccount {
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(403, "no"));
    let account = sign_in(store, stub).await;
    assert_eq!(signed_in(account.clone()).0, None);
    stub.record().instead.clear();
    account
}

/// The body of the last `line` the stub was sent, as text.
fn body(stub: &Stub, line: &str) -> String {
    String::from_utf8(stub.record().bodies[line].clone()).unwrap()
}

fn hex(key: &PeerId) -> String {
    key.0.iter().map(|b| format!("{b:02x}")).collect()
}

/// Waits until the stub has been sent `line`.
async fn sent(stub: &Stub, line: &str) {
    let arrived = async {
        while asked(stub, line) == 0 {
            tokio::time::sleep(SLOW / 30).await;
        }
    };
    let waited = tokio::time::timeout(SLOW * 30, arrived).await;
    waited.unwrap_or_else(|_| panic!("{line} never came"));
}

/// The fields of a signed-in account: friends, pass and notice.
fn signed_in(account: DiscordAccount) -> (Option<usize>, bool, Option<&'static str>) {
    let DiscordAccount::SignedIn {
        friends,
        pass,
        notice,
        ..
    } = account
    else {
        panic!("signed in, not {account:?}");
    };
    (friends, pass, notice)
}

#[tokio::test]
async fn a_sign_in_shows_who_and_keeps_it_across_a_restart() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);

    let account = sign_in(&store, &stub).await;
    let DiscordAccount::SignedIn {
        name,
        handle,
        picture,
        friends,
        pass,
        notice,
    } = &account
    else {
        panic!("{account:?}");
    };
    assert_eq!((name.as_str(), handle.as_str()), ("Ada", "ada.static"));
    assert_eq!((*friends, *pass, *notice), (Some(2), true, None));
    assert!(
        picture
            .as_ref()
            .unwrap()
            .starts_with("data:image/png;base64,iVBORw0KGg")
    );
    let shown = serde_json::to_string(&account).unwrap();
    for secret in ["access-1", "refresh-1", "80351110224678912"] {
        assert!(!shown.contains(secret), "{shown}");
    }

    let kept = folder.account().unwrap();
    assert!(kept.pass.is_some());
    assert!(folder.has("identity.key"));
    #[cfg(unix)]
    for name in ["discord.json", "friends.json"] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(folder.0.join(name))
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o600, "{name}");
    }

    // Signed in already, a sign-in asks nothing of anyone.
    let requests = stub.record().requests.len();
    assert_eq!(store.sign_in(stub.browser(&[])).await.unwrap(), account);
    assert_eq!(stub.record().requests.len(), requests);

    // The next start has everything but the picture, which the upkeep fetches.
    let again = folder.store(&stub);
    assert_eq!(signed_in(again.show(unix_ms())), (Some(2), true, None));
    again.upkeep(unix_ms()).await;
    assert_eq!(again.show(unix_ms()), account);
    assert_eq!(asked(&stub, PASS), 1, "the pass held is in date");
}

#[tokio::test]
async fn sign_out_deletes_both_files_and_revokes_the_tokens() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    assert!(folder.has("discord.json") && folder.has("friends.json"));

    assert_eq!(store.sign_out().await, DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json") && !folder.has("friends.json"));
    let mut revoked = stub.record().revoked.clone();
    revoked.sort();
    assert_eq!(revoked, ["access-1", "refresh-1"]);
}

#[tokio::test]
async fn a_file_that_does_not_read_means_signed_out_and_sign_out_deletes_it() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    std::fs::write(folder.0.join("discord.json"), "{\"accessToken\":").unwrap();
    std::fs::write(folder.0.join("friends.json"), "{}").unwrap();
    let store = folder.store(&stub);
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert!(folder.has("discord.json"), "left for the user to look at");
    store.sign_out().await;
    assert!(!folder.has("discord.json") && !folder.has("friends.json"));
}

#[tokio::test]
async fn with_no_pass_service_you_are_signed_in_and_it_is_asked_again_later() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(PASS.into(), down(502, "discord_unavailable"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    let account = sign_in(&store, &stub).await;
    let unreachable = Some(notice(PassRefusal::Unavailable));
    assert_eq!(signed_in(account), (Some(2), false, unreachable));
    assert!(folder.account().unwrap().pass.is_none());

    // Not before the wait is over.
    stub.record().instead.clear();
    store.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, PASS), 1);
    store.upkeep(unix_ms() + 2 * 60 * 1000).await;
    assert_eq!(asked(&stub, PASS), 2);
    assert_eq!(signed_in(store.show(unix_ms())), (Some(2), true, None));
    assert!(folder.account().unwrap().pass.is_some());
}

#[tokio::test]
async fn a_wrong_clock_says_to_set_the_clock() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    stub.record()
        .instead
        .insert(PASS.into(), down(502, "discord_unavailable"));
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record().instead.clear();

    // This computer's clock runs an hour ahead of the service's.
    store.upkeep(unix_ms() + HOUR_MS).await;
    let wrong = Some(notice(PassRefusal::ClockWrong));
    assert_eq!(signed_in(store.show(unix_ms())), (Some(2), false, wrong));
    // Set right, the wait that looks longer than any is over at once.
    store.upkeep(unix_ms()).await;
    assert_eq!(signed_in(store.show(unix_ms())), (Some(2), true, None));
}

#[tokio::test]
async fn the_token_and_the_pass_are_renewed_in_their_last_day() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    store.upkeep(unix_ms() + 5 * DAY_MS).await;
    assert_eq!((asked(&stub, TOKEN), asked(&stub, PASS)), (1, 1));

    let later = unix_ms() + 6 * DAY_MS + HOUR_MS;
    store.upkeep(later).await;
    assert_eq!(asked(&stub, TOKEN), 2);
    let kept = folder.account().unwrap();
    assert_eq!(kept.tokens.refresh.expose(), "refresh-2");
    assert_eq!(kept.tokens.expires_at_ms, later + 7 * DAY_MS);
    // The pass was due too. This stub's clock is today's, so it calls that request stale.
    assert_eq!(asked(&stub, PASS), 2);
}

#[tokio::test]
async fn a_refresh_that_discord_will_not_take_signs_out() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let later = unix_ms() + 7 * DAY_MS;

    // Discord down is not a refusal.
    stub.record()
        .instead
        .insert(TOKEN.into(), down(503, "unavailable"));
    store.upkeep(later).await;
    assert!(folder.has("discord.json"));
    assert_ne!(store.show(unix_ms()), DiscordAccount::SignedOut);

    stub.record()
        .instead
        .insert(TOKEN.into(), down(400, "invalid_grant"));
    store.upkeep(later + HOUR_MS).await;
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json") && !folder.has("friends.json"));
}

#[tokio::test]
async fn a_token_the_user_withdrew_signs_out_when_the_lobby_opens() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    sign_in(&folder.store(&stub), &stub).await;
    // Discord forgets the app: neither token works.
    stub.record().issued += 1;
    let store = folder.store(&stub);
    assert_eq!(store.refresh(unix_ms()).await, DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json"));
}

#[tokio::test]
async fn the_friends_list_is_read_at_most_once_in_five_minutes() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let now = unix_ms();
    store.refresh(now).await;
    assert_eq!(asked(&stub, FRIENDS), 1, "sign-in just read it");

    let one = serde_json::json!([{ "type": 1, "user": { "id": "11", "username": "bix" } }]);
    stub.record().instead.insert(
        FRIENDS.into(),
        (200, String::new(), one.to_string().into_bytes()),
    );
    let account = store.refresh(now + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, FRIENDS), 2);
    assert_eq!(signed_in(account).0, Some(1));
    let kept = std::fs::read_to_string(folder.0.join("friends.json")).unwrap();
    assert_eq!(Friends::parse(&kept).unwrap().len(), 1);

    // Out of reach, the cached list stands. Withheld, the profile is all there is.
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(500, "no"));
    let account = store.refresh(now + 2 * FRIENDS_GAP_MS).await;
    assert_eq!(signed_in(account).0, Some(1));
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(403, "no"));
    let account = store.refresh(now + 3 * FRIENDS_GAP_MS).await;
    assert_eq!(signed_in(account).0, None);
}

#[tokio::test]
async fn a_sign_out_while_a_token_is_renewed_stays_signed_out() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record().slow.insert(TOKEN.into());

    let renewing = store.upkeep(unix_ms() + 7 * DAY_MS);
    let leaving = async {
        tokio::time::sleep(SLOW / 3).await;
        assert_eq!(asked(&stub, TOKEN), 2, "the refresh is on its way");
        store.sign_out().await
    };
    let ((), account) = tokio::join!(renewing, leaving);
    assert_eq!(account, DiscordAccount::SignedOut);
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json") && !folder.has("friends.json"));
    let revoked = stub.record().revoked.clone();
    assert!(revoked.contains(&"refresh-2".to_owned()), "{revoked:?}");
}

#[tokio::test]
async fn a_sign_in_reads_as_signing_in_until_the_whole_account_is_there() {
    let stub = Stub::start().await;
    stub.record().slow.insert(PASS.into());
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    let approve = format!("code={CODE}");
    let waiting = store.sign_in(stub.browser(&[&approve]));
    let meanwhile = async {
        while asked(&stub, PASS) == 0 {
            tokio::time::sleep(SLOW / 30).await;
        }
        // Discord has answered and the pass is on its way.
        assert_eq!(store.show(unix_ms()), DiscordAccount::SigningIn);
        assert!(told(&heard).is_empty());
    };
    let (result, ()) = tokio::join!(waiting, meanwhile);
    let account = result.unwrap();
    assert_eq!(signed_in(account.clone()), (Some(2), true, None));
    assert_eq!(told(&heard), std::slice::from_ref(&account));
    assert_eq!(store.show(unix_ms()), account);
    assert!(folder.account().unwrap().pass.is_some());
}

#[tokio::test]
async fn a_sign_in_that_fails_says_why_and_tells_the_page() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    stub.record()
        .instead
        .insert(TOKEN.into(), down(500, "broken"));
    let failed = store
        .sign_in(stub.browser(&[&format!("code={CODE}")]))
        .await;
    assert_eq!(
        failed.unwrap_err(),
        "Discord answered with error 500. Try again later."
    );
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert_eq!(told(&heard), [DiscordAccount::SignedOut]);
    assert!(!folder.has("discord.json"));
}

#[tokio::test]
async fn cancel_signs_out_at_once_and_a_second_sign_in_waits_for_the_first() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    let waiting = store.sign_in(stub.browser(&[]));
    let meanwhile = async {
        tokio::task::yield_now().await;
        assert_eq!(store.show(unix_ms()), DiscordAccount::SigningIn);
        let second = store.sign_in(stub.browser(&[])).await;
        assert!(second.unwrap_err().contains("already"));
        assert!(told(&heard).is_empty());
        store.cancel_sign_in();
        assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
        assert_eq!(told(&heard), [DiscordAccount::SignedOut]);
    };
    let (result, ()) = tokio::join!(waiting, meanwhile);
    assert_eq!(result.unwrap_err(), "Sign-in was cancelled.");
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json"));
    assert_eq!(stub.record().asked.len(), 1, "one page was opened");
    // With no sign-in waiting, cancel says nothing.
    told(&heard);
    store.cancel_sign_in();
    assert!(told(&heard).is_empty());
}

#[tokio::test]
async fn a_cancel_after_discord_answered_revokes_what_it_gave() {
    for sign_out in [false, true] {
        let stub = Stub::start().await;
        stub.record().slow.insert(PASS.into());
        let folder = Folder::new();
        let store = folder.store(&stub);
        let approve = format!("code={CODE}");
        let waiting = store.sign_in(stub.browser(&[&approve]));
        let meanwhile = async {
            while asked(&stub, PASS) == 0 {
                tokio::time::sleep(SLOW / 30).await;
            }
            if sign_out {
                store.sign_out().await;
            } else {
                store.cancel_sign_in();
            }
        };
        let (result, ()) = tokio::join!(waiting, meanwhile);
        assert_eq!(result.unwrap_err(), "Sign-in was cancelled.");
        assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
        assert!(!folder.has("discord.json") && !folder.has("friends.json"));
        let mut revoked = stub.record().revoked.clone();
        revoked.sort();
        assert_eq!(revoked, ["access-1", "refresh-1"]);
    }
}

#[tokio::test]
async fn a_change_the_page_does_not_have_is_told_once() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    store.tell_changes(unix_ms());
    assert!(told(&heard).is_empty());
    let account = sign_in(&store, &stub).await;
    told(&heard);
    store.tell_changes(unix_ms());
    assert!(told(&heard).is_empty(), "the command returned it");
    // The pass runs out with nothing to renew it.
    let after = unix_ms() + 8 * DAY_MS;
    store.tell_changes(after);
    store.tell_changes(after);
    let changes = told(&heard);
    assert_eq!(changes.len(), 1);
    assert_ne!(changes[0], account);
}

#[tokio::test]
async fn asking_discord_again_brings_the_friends_list() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in_without_friends(&store, &stub).await;

    let account = sign_in(&store, &stub).await;
    assert_eq!(signed_in(account).0, Some(2));
    assert_eq!(stub.record().asked.len(), 2, "Discord's page opened again");
    assert_eq!(
        folder.account().unwrap().tokens.refresh.expose(),
        "refresh-2"
    );
    // Revoking the tokens before would take the new ones with them: it is the same user.
    assert!(stub.record().revoked.is_empty());
}

#[tokio::test]
async fn asking_again_as_another_account_revokes_the_one_before() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in_without_friends(&store, &stub).await;
    stub.record().instead.insert(
        ME.into(),
        ok(serde_json::json!({ "id": "7", "username": "bix" })),
    );

    let account = sign_in(&store, &stub).await;
    let DiscordAccount::SignedIn { name, .. } = account else {
        panic!("{account:?}");
    };
    assert_eq!(name, "bix");
    let mut revoked = stub.record().revoked.clone();
    revoked.sort();
    assert_eq!(revoked, ["access-1", "refresh-1"]);
}

#[tokio::test]
async fn asking_again_and_not_signing_in_keeps_the_account() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    let before = sign_in_without_friends(&store, &stub).await;
    let file = folder.account().unwrap();
    told(&heard);

    let waiting = store.sign_in(stub.browser(&[]));
    let meanwhile = async {
        tokio::task::yield_now().await;
        assert_eq!(store.show(unix_ms()), DiscordAccount::SigningIn);
        store.cancel_sign_in();
        assert_eq!(store.show(unix_ms()), before);
        assert_eq!(told(&heard), std::slice::from_ref(&before));
    };
    let (result, ()) = tokio::join!(waiting, meanwhile);
    assert_eq!(result.unwrap_err(), "Sign-in was cancelled.");

    // Said no on Discord's page, and then a fault of Discord's.
    let refused = store.sign_in(stub.browser(&["error=access_denied"])).await;
    assert!(refused.is_err());
    stub.record()
        .instead
        .insert(TOKEN.into(), down(500, "broken"));
    let approve = format!("code={CODE}");
    assert!(store.sign_in(stub.browser(&[&approve])).await.is_err());
    // The exchange worked and the profile call did not, so these may be the same user's tokens.
    stub.record().instead.clear();
    stub.record().instead.insert(ME.into(), down(500, "broken"));
    assert!(store.sign_in(stub.browser(&[&approve])).await.is_err());

    assert_eq!(store.show(unix_ms()), before);
    assert_eq!(folder.account().unwrap(), file);
    assert!(stub.record().revoked.is_empty());
}

#[tokio::test]
async fn a_token_renewed_while_discord_is_asked_again_stays_with_the_account() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in_without_friends(&store, &stub).await;
    stub.record().slow.insert(TOKEN.into());

    let renewing = store.upkeep(unix_ms() + 7 * DAY_MS);
    let asking = async {
        tokio::time::sleep(SLOW / 3).await;
        assert_eq!(asked(&stub, TOKEN), 2, "the refresh is on its way");
        store.sign_in(stub.browser(&[])).await
    };
    let giving_up = async {
        tokio::time::sleep(SLOW * 2).await;
        store.cancel_sign_in();
    };
    let ((), result, ()) = tokio::join!(renewing, asking, giving_up);
    assert!(result.is_err());
    let kept = folder.account().unwrap();
    assert_eq!(kept.tokens.refresh.expose(), "refresh-2");
    assert!(stub.record().revoked.is_empty());
}

#[tokio::test]
async fn a_friends_list_that_cannot_be_read_is_read_when_the_lobby_next_opens() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(500, "no"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    // Not the profile alone: Discord did not withhold the list.
    let account = sign_in(&store, &stub).await;
    assert_eq!(signed_in(account).0, Some(0));
    assert!(!folder.has("friends.json"));
    let restarted = folder.store(&stub);
    assert_eq!(signed_in(restarted.show(unix_ms())).0, Some(0));

    // With no wait of five minutes.
    stub.record().instead.clear();
    let account = store.refresh(unix_ms()).await;
    assert_eq!(signed_in(account).0, Some(2));
    assert!(folder.has("friends.json"));
}

#[tokio::test]
async fn a_friends_list_that_cannot_be_read_keeps_the_cached_one() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(403, "no"));
    let account = store.refresh(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(signed_in(account).0, None);

    stub.record()
        .instead
        .insert(FRIENDS.into(), down(500, "no"));
    let account = sign_in(&store, &stub).await;
    assert_eq!(signed_in(account).0, Some(2));
    let kept = std::fs::read_to_string(folder.0.join("friends.json")).unwrap();
    assert_eq!(Friends::parse(&kept).unwrap().len(), 2);
}

#[tokio::test]
async fn a_sign_in_that_breaks_after_the_exchange_revokes_what_discord_gave() {
    // The profile call fails, or Cancel comes while it is on its way.
    for cancel in [false, true] {
        let stub = Stub::start().await;
        if cancel {
            stub.record().slow.insert(ME.into());
        } else {
            stub.record().instead.insert(ME.into(), down(500, "broken"));
        }
        let folder = Folder::new();
        let store = folder.store(&stub);
        let approve = format!("code={CODE}");
        let waiting = store.sign_in(stub.browser(&[&approve]));
        let meanwhile = async {
            while asked(&stub, ME) == 0 {
                tokio::time::sleep(SLOW / 30).await;
            }
            if cancel {
                store.cancel_sign_in();
            }
        };
        let (result, ()) = tokio::join!(waiting, meanwhile);
        assert!(result.is_err());
        assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
        assert!(!folder.has("discord.json"));
        let mut revoked = stub.record().revoked.clone();
        revoked.sort();
        assert_eq!(revoked, ["access-1", "refresh-1"], "cancel: {cancel}");
    }
}

#[tokio::test]
async fn an_instance_beside_another_takes_its_tokens_and_stays_signed_in() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    sign_in(&folder.store(&stub), &stub).await;
    let (first, second) = (folder.store(&stub), folder.store(&stub));
    let later = unix_ms() + 7 * DAY_MS;

    first.upkeep(later).await;
    // The refresh token the second one holds is used up now.
    second.upkeep(later).await;
    assert_eq!(asked(&stub, TOKEN), 3);
    assert_ne!(second.show(unix_ms()), DiscordAccount::SignedOut);
    assert!(folder.has("friends.json"));
    assert_eq!(
        folder.account().unwrap().tokens.refresh.expose(),
        "refresh-2"
    );

    second.upkeep(later + 7 * DAY_MS).await;
    assert_eq!(
        folder.account().unwrap().tokens.refresh.expose(),
        "refresh-3"
    );
}

#[tokio::test]
async fn a_403_on_the_profile_spends_no_refresh_token() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record().instead.insert(ME.into(), down(403, "no"));

    let account = store.refresh(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, ME), 2);
    assert_eq!(asked(&stub, TOKEN), 1, "the sign-in's own");
    assert_eq!(signed_in(account).0, Some(2));
}

#[tokio::test]
async fn a_token_discord_will_not_take_is_renewed_once_in_an_hour() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record().instead.insert(ME.into(), down(401, "no"));
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(401, "no"));

    let now = unix_ms();
    store.refresh(now + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, TOKEN), 2);
    let account = store.refresh(now + 2 * FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, TOKEN), 2);
    // It says nothing of the friends list either.
    assert_eq!(signed_in(account).0, Some(2));
}

#[tokio::test]
async fn a_token_the_pass_service_will_not_take_is_renewed_once_in_an_hour() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(PASS.into(), down(401, "discord_refused_token"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;

    let now = unix_ms();
    store.upkeep(now + 2 * 60 * 1000).await;
    assert_eq!((asked(&stub, TOKEN), asked(&stub, PASS)), (2, 3));
    store.upkeep(now + 5 * 60 * 1000).await;
    assert_eq!((asked(&stub, TOKEN), asked(&stub, PASS)), (2, 4));
}

#[tokio::test]
async fn a_device_key_that_does_not_read_is_not_blamed_on_the_service() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    std::fs::write(folder.0.join("identity.key"), "short").unwrap();
    let store = folder.store(&stub);
    let account = sign_in(&store, &stub).await;
    let local = Some(notice(PassRefusal::Local));
    assert_eq!(signed_in(account), (Some(2), false, local));
    assert_eq!(asked(&stub, PASS), 0);
}

#[tokio::test]
async fn a_friends_new_device_is_saved_and_named_once() {
    let stub = Stub::start().await;
    // The stub signs passes for one account, so that account is the friend here.
    let friend = serde_json::json!({ "id": USER_ID.to_string(), "username": "bix" });
    stub.record().instead.insert(
        FRIENDS.into(),
        ok(serde_json::json!([{ "type": 1, "user": friend }])),
    );
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let key = load_or_create_identity(&folder.0.join("identity.key")).unwrap();
    let me = PeerId(*key.public().as_bytes());
    let keys = [ServiceKey {
        id: KeyId(1),
        public: service_public(),
    }];
    let pass = store.pass().unwrap();
    let discord = pass.verify(&keys, &me, unix_ms()).unwrap().discord();

    // Heard over the friend link first, as before a walk-in from the rail.
    let device = PeerId([3; 32]);
    store.note_heard(discord, device);
    let text = std::fs::read_to_string(folder.0.join("friends.json")).unwrap();
    let kept = Friends::parse(&text).unwrap();
    let friend = kept.get(discord).unwrap();
    assert_eq!((friend.devices(), friend.heard()), (&[][..], &[device][..]));

    // The walk-in is still news, once, after a restart too.
    let store = folder.store(&stub);
    assert_eq!(store.note_device(discord, device), Some("bix".into()));
    assert_eq!(store.note_device(discord, device), None, "seen already");
    let text = std::fs::read_to_string(folder.0.join("friends.json")).unwrap();
    let kept = Friends::parse(&text).unwrap();
    let friend = kept.get(discord).unwrap();
    assert_eq!((friend.devices(), friend.heard()), (&[device][..], &[][..]));
    assert_eq!(store.friends(), Some(kept));
    store.note_heard(discord, device);
    assert_eq!(
        std::fs::read_to_string(folder.0.join("friends.json")).unwrap(),
        text
    );

    // Withheld, there are no friends to name.
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(403, "no"));
    store.refresh(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(store.friends(), None);
    assert_eq!(store.note_device(discord, PeerId([4; 32])), None);
    store.note_heard(discord, PeerId([4; 32]));
    assert!(store.pass().is_some());

    store.sign_out().await;
    assert_eq!((store.pass(), store.friends()), (None, None));
    assert_eq!(store.note_device(discord, PeerId([5; 32])), None);
    store.note_heard(discord, PeerId([5; 32]));
    assert!(!folder.has("friends.json"));
}

#[tokio::test]
async fn a_device_of_someone_who_is_no_friend_is_not_kept() {
    // The stub's own list names two others, not the account it signs passes for.
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let key = load_or_create_identity(&folder.0.join("identity.key")).unwrap();
    let keys = [ServiceKey {
        id: KeyId(1),
        public: service_public(),
    }];
    let me = PeerId(*key.public().as_bytes());
    let pass = store.pass().unwrap();
    let discord = pass.verify(&keys, &me, unix_ms()).unwrap().discord();
    let before = std::fs::read(folder.0.join("friends.json")).unwrap();

    assert_eq!(store.note_device(discord, PeerId([3; 32])), None);
    store.note_heard(discord, PeerId([3; 32]));
    assert_eq!(
        std::fs::read(folder.0.join("friends.json")).unwrap(),
        before
    );
}

const AVATAR_LINE: &str = "GET /cdn/avatars/";

fn avatars_asked(stub: &Stub) -> usize {
    let asked = |r: &&String| r.starts_with(AVATAR_LINE);
    stub.record().requests.iter().filter(asked).count()
}

#[tokio::test]
async fn the_picture_is_cached_across_a_restart_and_a_sign_out_deletes_it() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let account = sign_in(&folder.store(&stub), &stub).await;
    assert_eq!((avatars_asked(&stub), folder.pictures()), (1, 1));

    // The next start reads the picture from the cache: Discord's CDN is not asked again.
    let again = folder.store(&stub);
    again.upkeep(unix_ms()).await;
    assert_eq!(again.show(unix_ms()), account);
    assert_eq!(avatars_asked(&stub), 1);

    again.sign_out().await;
    assert_eq!(folder.pictures(), 0);
}

#[tokio::test]
async fn a_sign_in_without_a_friends_list_keeps_the_picture() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(403, "forbidden"));
    let folder = Folder::new();
    let account = sign_in(&folder.store(&stub), &stub).await;
    assert_eq!(signed_in(account).0, None, "the profile alone");
    assert_eq!(folder.pictures(), 1);
}

#[tokio::test]
async fn a_refresh_discord_will_not_take_deletes_the_picture() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    assert_eq!(folder.pictures(), 1);
    stub.record()
        .instead
        .insert(TOKEN.into(), down(400, "invalid_grant"));
    store.upkeep(unix_ms() + 7 * DAY_MS).await;
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert_eq!(folder.pictures(), 0);
}

#[tokio::test]
async fn a_picture_that_arrives_after_a_sign_out_is_not_kept() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    sign_in(&folder.store(&stub), &stub).await;
    // A start with an empty cache, and a CDN that takes its time.
    std::fs::remove_dir_all(folder.0.join("pictures")).unwrap();
    let line = stub
        .record()
        .requests
        .iter()
        .find(|r| r.starts_with(AVATAR_LINE))
        .unwrap()
        .clone();
    stub.record().slow.insert(line);
    let store = Arc::new(folder.store(&stub));
    let upkeep = tokio::spawn({
        let store = store.clone();
        async move { store.upkeep(unix_ms()).await }
    });
    while avatars_asked(&stub) < 2 {
        tokio::task::yield_now().await;
    }
    store.sign_out().await;
    upkeep.await.unwrap();
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    assert_eq!(folder.pictures(), 0);
}

#[tokio::test]
async fn a_sign_in_checks_in_and_keeps_the_devices_listed_for_friends() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    let account = sign_in(&store, &stub).await;
    let now = unix_ms();
    assert_eq!(asked(&stub, CHECK_IN), 1);
    assert_eq!(folder.listed(11), [LISTED]);
    assert_eq!(folder.listed(12), []);
    let shown = serde_json::to_string(&account).unwrap();
    for secret in [hex(&LISTED).as_str(), "access-1", "80351110224678912"] {
        assert!(!shown.contains(secret), "{shown}");
    }

    // As the friends list is read: at most once in five minutes.
    store.refresh(now + 1000).await;
    store.upkeep(now + 1000).await;
    assert_eq!(asked(&stub, CHECK_IN), 1);
    store.refresh(now + FRIENDS_GAP_MS + 1000).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);

    // The next start checks in once the lobby has read the friends list, not before.
    let again = folder.store(&stub);
    again.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
    again.refresh(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 3);
    assert_eq!(asked(&stub, REMOVE), 0);
}

#[tokio::test]
async fn a_check_in_waits_for_the_pass() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(PASS.into(), down(502, "discord_unavailable"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    assert_eq!(asked(&stub, CHECK_IN), 0);

    stub.record().instead.clear();
    store.upkeep(unix_ms() + 2 * 60 * 1000).await;
    assert_eq!(asked(&stub, CHECK_IN), 1);
    assert_eq!(folder.listed(11), [LISTED]);
}

#[tokio::test]
async fn with_the_setting_off_nothing_checks_in_and_this_device_is_removed() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.unlisted_store(&stub);
    sign_in(&store, &stub).await;
    let now = unix_ms();
    assert_eq!((asked(&stub, CHECK_IN), asked(&stub, REMOVE)), (0, 1));
    assert!(!body(&stub, REMOVE).contains("token"), "this device alone");
    // Done once, it is not asked again.
    store.refresh(now + FRIENDS_GAP_MS + 1000).await;
    store.upkeep(now + FRIENDS_GAP_MS + 1000).await;
    assert_eq!((asked(&stub, CHECK_IN), asked(&stub, REMOVE)), (0, 1));
}

#[tokio::test]
async fn a_removal_that_failed_is_tried_again_on_the_same_clock() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(REMOVE.into(), down(502, "discord_unavailable"));
    let folder = Folder::new();
    let store = folder.unlisted_store(&stub);
    sign_in(&store, &stub).await;
    let now = unix_ms();
    store.refresh(now + 1000).await;
    assert_eq!(asked(&stub, REMOVE), 1);
    stub.record().instead.clear();
    store.refresh(now + FRIENDS_GAP_MS + 1000).await;
    assert_eq!(asked(&stub, REMOVE), 2);
}

#[tokio::test]
async fn turning_the_setting_off_removes_this_device_after_the_check_in_on_its_way() {
    let stub = Stub::start().await;
    stub.record().slow.insert(CHECK_IN.into());
    let folder = Folder::new();
    let store = folder.store(&stub);
    let off = async {
        sent(&stub, CHECK_IN).await;
        assert!(store.set_find_me(false));
        let removing = store.apply_find_me(unix_ms());
        let meanwhile = async {
            tokio::time::sleep(SLOW / 3).await;
            assert_eq!(asked(&stub, REMOVE), 0, "the check-in is still on its way");
        };
        tokio::join!(removing, meanwhile);
    };
    tokio::join!(sign_in(&store, &stub), off);
    assert_eq!((asked(&stub, CHECK_IN), asked(&stub, REMOVE)), (1, 1));
    // Friends who already met this device still see it, and this app keeps what it knows.
    assert_eq!(folder.listed(11), [LISTED]);

    // The switch cannot check in faster than the clock: on again, the next check-in waits.
    for _ in 0..2 {
        assert!(store.set_find_me(true));
        assert!(!store.set_find_me(true), "no change");
        store.apply_find_me(unix_ms()).await;
        assert!(store.set_find_me(false));
        store.apply_find_me(unix_ms()).await;
    }
    // Off still removes at once, each time.
    assert_eq!((asked(&stub, CHECK_IN), asked(&stub, REMOVE)), (1, 3));
    assert!(store.set_find_me(true));
    store.apply_find_me(unix_ms()).await;
    store.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 1);
    store.upkeep(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
}

#[tokio::test]
async fn turning_the_setting_on_checks_in_at_once_when_the_clock_allows() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    // Off since the start, so there is no check-in before this one.
    let store = folder.unlisted_store(&stub);
    sign_in(&store, &stub).await;
    store.set_find_me(true);
    store.apply_find_me(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 1);
    // And with the last one older than the clock.
    store.set_find_me(false);
    store.apply_find_me(unix_ms()).await;
    store.set_find_me(true);
    store.apply_find_me(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
}

#[tokio::test]
async fn a_failed_check_in_keeps_the_listed_devices_and_waits_five_minutes() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let now = unix_ms();

    stub.record()
        .instead
        .insert(CHECK_IN.into(), down(429, "slow_down"));
    let later = now + FRIENDS_GAP_MS + 1000;
    store.refresh(later).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
    assert_eq!(folder.listed(11), [LISTED]);
    stub.record().instead.clear();
    store.refresh(later + FRIENDS_GAP_MS - 2000).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
}

#[tokio::test]
async fn a_full_answer_keeps_the_devices_of_the_friends_it_leaves_out() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    // `count` devices, four to a friend, none of them a friend of the lists above.
    let answer = |count: usize| {
        let keys: Vec<String> = (0..count).map(|n| hex(&PeerId([n as u8; 32]))).collect();
        let friends: Vec<_> = keys
            .chunks(4)
            .enumerate()
            .map(|(n, keys)| serde_json::json!({ "id": (1000 + n).to_string(), "devices": keys }))
            .collect();
        ok(serde_json::json!({ "expires_at_ms": unix_ms() + DAY_MS, "friends": friends }))
    };

    // The service sends 128 devices at most, so it may have left friend 11 out for room.
    stub.record().instead.insert(CHECK_IN.into(), answer(128));
    let now = unix_ms();
    store.refresh(now + FRIENDS_GAP_MS).await;
    assert_eq!(folder.listed(11), [LISTED]);
    // One fewer, and leaving them out says they have no listed device.
    stub.record().instead.insert(CHECK_IN.into(), answer(127));
    store.refresh(now + 2 * FRIENDS_GAP_MS).await;
    assert_eq!(folder.listed(11), []);
}

#[tokio::test]
async fn a_wrong_clock_at_a_check_in_says_to_set_the_clock() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(CHECK_IN.into(), down(400, "stale_timestamp"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    let account = sign_in(&store, &stub).await;
    let wrong = Some(notice(PassRefusal::ClockWrong));
    assert_eq!(signed_in(account), (Some(2), true, wrong));

    stub.record().instead.clear();
    store.upkeep(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(signed_in(store.show(unix_ms())), (Some(2), true, None));
}

#[tokio::test]
async fn a_token_the_directory_will_not_take_is_renewed_once() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(CHECK_IN.into(), down(401, "discord_refused_token"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    // The code's exchange, then one refresh, and one more try with the new token.
    assert_eq!((asked(&stub, TOKEN), asked(&stub, CHECK_IN)), (2, 2));
    assert!(body(&stub, CHECK_IN).contains("access-2"));
    assert_ne!(store.show(unix_ms()), DiscordAccount::SignedOut);
}

#[tokio::test]
async fn sign_out_removes_the_account_from_the_directory_before_it_revokes() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    assert_eq!(store.sign_out().await, DiscordAccount::SignedOut);

    let requests = stub.record().requests.clone();
    let at = |line: &str| requests.iter().position(|r| r == line).unwrap();
    assert!(at(REMOVE) < at(REVOKE), "{requests:?}");
    assert_eq!(asked(&stub, REMOVE), 1);
    assert!(body(&stub, REMOVE).contains("access-1"), "every device");
}

#[tokio::test]
async fn a_directory_that_is_down_does_not_stop_sign_out() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record()
        .instead
        .insert(REMOVE.into(), down(502, "discord_unavailable"));

    assert_eq!(store.sign_out().await, DiscordAccount::SignedOut);
    assert!(!folder.has("discord.json") && !folder.has("friends.json"));
    assert_eq!(stub.record().revoked.len(), 2);
    // The whole account, then this device alone.
    assert_eq!(asked(&stub, REMOVE), 2);
    assert!(!body(&stub, REMOVE).contains("token"));
}

#[tokio::test]
async fn no_check_in_follows_the_removal_of_a_sign_out() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    let now = unix_ms();
    stub.record().slow.insert(REMOVE.into());

    let opening = async {
        sent(&stub, REMOVE).await;
        store.refresh(now + FRIENDS_GAP_MS + 1000).await;
    };
    tokio::join!(store.sign_out(), opening);
    assert_eq!(asked(&stub, CHECK_IN), 1);
}

#[tokio::test]
async fn a_sign_in_that_could_not_read_the_friends_list_checks_in_once_it_is_read() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(FRIENDS.into(), down(500, "no"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    store.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 0, "no list to keep the answer for");

    // With no wait of five minutes.
    stub.record().instead.clear();
    store.refresh(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 1);
    assert_eq!(folder.listed(11), [LISTED]);
}

#[tokio::test]
async fn a_sign_in_that_discord_gives_no_friends_list_still_checks_in() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in_without_friends(&store, &stub).await;
    assert_eq!(
        asked(&stub, CHECK_IN),
        1,
        "friends can still find this device"
    );
}

#[tokio::test]
async fn sign_out_reads_as_signed_out_before_the_service_answers() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let (store, heard) = folder.heard_store(&stub);
    sign_in(&store, &stub).await;
    told(&heard);
    stub.record().slow.insert(REMOVE.into());

    let meanwhile = async {
        sent(&stub, REMOVE).await;
        // The removal is on its way and has no answer yet.
        assert_eq!(told(&heard), [DiscordAccount::SignedOut]);
        assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
        assert!(!folder.has("discord.json") && !folder.has("friends.json"));
        assert!(stub.record().revoked.is_empty(), "the removal goes first");
    };
    tokio::join!(store.sign_out(), meanwhile);
    assert_eq!(stub.record().revoked.len(), 2);
}

#[tokio::test]
async fn a_sign_in_while_a_sign_out_still_removes_keeps_its_tokens() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record().slow.insert(REMOVE.into());

    let again = async {
        sent(&stub, REMOVE).await;
        sign_in(&store, &stub).await;
    };
    tokio::join!(store.sign_out(), again);
    // Revoking the old tokens would take the new ones with them: it is the same user.
    assert!(stub.record().revoked.is_empty());
    assert!(folder.has("discord.json"));
}

#[tokio::test]
async fn a_sign_out_revokes_nothing_while_a_sign_in_still_waits() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    {
        let mut record = stub.record();
        record.slow.insert(REMOVE.into());
        record.slow.insert(PASS.into());
        // The removal works whichever tokens the stub holds by then, so nothing falls back.
        let removed = (200, String::new(), br#"{"ok":true}"#.to_vec());
        record.instead.insert(REMOVE.into(), removed);
    }

    let again = async {
        sent(&stub, REMOVE).await;
        sign_in(&store, &stub).await;
    };
    tokio::join!(store.sign_out(), again);
    // The removal answers while the new sign-in still waits for its pass. A revoke then would
    // take the new sign-in's tokens too.
    assert!(stub.record().revoked.is_empty());
    assert!(folder.has("discord.json"));
}

#[tokio::test]
async fn a_failed_check_in_is_tried_again_by_the_upkeep() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(CHECK_IN.into(), down(429, "slow_down"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    store.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, CHECK_IN), 1, "not before five minutes");

    stub.record().instead.clear();
    store.upkeep(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
    assert_eq!(folder.listed(11), [LISTED]);
    // One that worked waits for the lobby.
    store.upkeep(unix_ms() + 3 * FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, CHECK_IN), 2);
}

#[tokio::test]
async fn a_failed_removal_is_tried_again_by_the_upkeep() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(REMOVE.into(), down(502, "discord_unavailable"));
    let folder = Folder::new();
    let store = folder.unlisted_store(&stub);
    sign_in(&store, &stub).await;
    store.upkeep(unix_ms()).await;
    assert_eq!(asked(&stub, REMOVE), 1, "not before five minutes");

    stub.record().instead.clear();
    store.upkeep(unix_ms() + FRIENDS_GAP_MS).await;
    assert_eq!(asked(&stub, REMOVE), 2);
    store.upkeep(unix_ms() + 3 * FRIENDS_GAP_MS).await;
    assert_eq!((asked(&stub, REMOVE), asked(&stub, CHECK_IN)), (2, 0));
}

#[tokio::test]
async fn a_token_the_directory_keeps_refusing_is_not_tried_again_by_the_upkeep() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert(CHECK_IN.into(), down(401, "discord_refused_token"));
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    for gaps in 1..4 {
        store.upkeep(unix_ms() + gaps * FRIENDS_GAP_MS).await;
    }
    // The first try and the one after the renewal.
    assert_eq!((asked(&stub, TOKEN), asked(&stub, CHECK_IN)), (2, 2));
}

#[tokio::test]
async fn a_refresh_that_discord_will_not_take_removes_this_device() {
    let stub = Stub::start().await;
    let folder = Folder::new();
    let store = folder.store(&stub);
    sign_in(&store, &stub).await;
    stub.record()
        .instead
        .insert(TOKEN.into(), down(400, "invalid_grant"));
    store.upkeep(unix_ms() + 7 * DAY_MS).await;
    assert_eq!(store.show(unix_ms()), DiscordAccount::SignedOut);
    sent(&stub, REMOVE).await;
    assert!(!body(&stub, REMOVE).contains("token"), "this device alone");
    assert_eq!(asked(&stub, REMOVE), 1);
}

//! Sign-in from end to end, against the stub.

use std::time::Duration;

use data_encoding::HEXLOWER;
use iroh::{PublicKey, SecretKey, Signature};
use mosh_core::directory::MAX_ANSWER_BYTES;
use mosh_core::discord::{AccessToken, Account, PassRefusal, Scopes};
use mosh_core::friends::{AvatarHash, FriendId};
use mosh_core::ids::PeerId;
use mosh_core::pass::{KeyId, ServiceKey};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use super::stub::{AVATAR, CODE, LISTED, PNG, Stub, USER_ID, service_public, unix_ms};
use super::{
    ApiError, DirectoryError, Discord, MAX_AVATAR_BYTES, Relationships, SignInError, SignedIn,
};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const APPROVE: &str = "code=code-1";

fn client(stub: &Stub) -> Discord {
    Discord::new(stub.config()).unwrap()
}

/// Signs in with a browser that answers each opening with the next of `queries`.
async fn sign_in(stub: &Stub, queries: &[&str]) -> Result<SignedIn, SignInError> {
    client(stub).sign_in(stub.browser(queries), &mut None).await
}

fn device() -> (SecretKey, PeerId) {
    let key = SecretKey::from_bytes(&[9; 32]);
    let peer = PeerId(*key.public().as_bytes());
    (key, peer)
}

fn denied(status: u16, error: &str) -> (u16, String, Vec<u8>) {
    let body = format!(r#"{{"error":"{error}"}}"#);
    (status, String::new(), body.into_bytes())
}

#[tokio::test]
async fn a_sign_in_gives_the_profile_the_friends_and_a_pass_to_keep() {
    let stub = Stub::start().await;
    assert_eq!(APPROVE, format!("code={CODE}"));
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    assert_eq!(stub.record().asked, ["identify relationships.read"]);
    assert_eq!(signed.tokens.scopes, Scopes::ALL);
    assert_eq!(signed.tokens.access.expose(), "access-1");
    assert!(signed.tokens.expires_at_ms > unix_ms() + 6 * DAY_MS);
    assert_eq!(signed.profile.handle, "ada.static");
    assert_eq!(signed.profile.name, "Ada");
    let Relationships::Listed(friends) = &signed.relationships else {
        panic!("{:?}", signed.relationships);
    };
    let names: Vec<_> = friends.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["bix", "cy"]);

    let discord = client(&stub);
    let hash = signed.profile.avatar.as_ref().unwrap();
    // The app's own encoding of the picture, not the bytes as sent.
    let picture = discord.avatar(signed.profile.id, hash).await.unwrap();
    assert_eq!(
        Some(&picture),
        crate::discord_picture::reencode(PNG).as_ref()
    );
    assert_ne!(picture, PNG);

    let (key, peer) = device();
    let pass = discord
        .request_pass(&signed.tokens.access, &key, unix_ms())
        .await
        .unwrap();
    let keys = [ServiceKey {
        id: KeyId(1),
        public: service_public(),
    }];
    let verified = pass.verify(&keys, &peer, unix_ms()).unwrap();
    assert_eq!(verified.discord().get(), USER_ID);

    let account = Account {
        tokens: signed.tokens,
        profile: signed.profile,
        pass: Some(pass),
    };
    assert_eq!(Account::parse(&account.to_json()), Some(account));
    assert_eq!(
        stub.record().requests,
        [
            "POST /api/oauth2/token".to_owned(),
            "GET /api/users/@me".to_owned(),
            "GET /api/users/@me/relationships".to_owned(),
            format!("GET /cdn/avatars/{USER_ID}/{AVATAR}.png"),
            "POST /v1/pass".to_owned(),
        ]
    );
}

#[tokio::test]
async fn a_refused_friends_scope_asks_again_for_the_profile_alone() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &["error=invalid_scope", APPROVE])
        .await
        .unwrap();
    assert_eq!(
        stub.record().asked,
        ["identify relationships.read", "identify"]
    );
    assert_eq!(signed.tokens.scopes, Scopes::IDENTIFY);
    assert_eq!(signed.relationships, Relationships::Withheld);
    let asked_friends = stub
        .record()
        .requests
        .iter()
        .any(|r| r.ends_with("relationships"));
    assert!(!asked_friends);

    // A second refusal of the scope is final.
    let stub = Stub::start().await;
    let refused = sign_in(&stub, &["error=invalid_scope", "error=invalid_scope"]).await;
    assert!(matches!(refused, Err(SignInError::Refused)), "{refused:?}");
    assert_eq!(stub.record().asked.len(), 2);
}

#[tokio::test]
async fn saying_no_cancels_and_any_other_refusal_fails() {
    let stub = Stub::start().await;
    let no = sign_in(&stub, &["error=access_denied"]).await;
    assert!(matches!(no, Err(SignInError::Cancelled)), "{no:?}");
    assert_eq!(stub.record().asked.len(), 1);
    assert!(stub.record().requests.is_empty(), "nothing was exchanged");
    let other = sign_in(&stub, &["error=server_error"]).await;
    assert!(matches!(other, Err(SignInError::Refused)), "{other:?}");
}

#[tokio::test]
async fn an_unreadable_friends_list_does_not_fail_the_sign_in() {
    // A 200 with no list in it is an answer that does not read.
    for (status, want) in [
        (401, Relationships::Withheld),
        (403, Relationships::Withheld),
        (500, Relationships::Failed),
        (200, Relationships::Failed),
    ] {
        let stub = Stub::start().await;
        stub.record().instead.insert(
            "GET /api/users/@me/relationships".into(),
            denied(status, "no"),
        );
        let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
        assert_eq!(signed.relationships, want, "{status}");
        assert_eq!(signed.profile.name, "Ada");
    }
}

#[tokio::test]
async fn a_code_discord_does_not_take_fails_the_sign_in_without_saying_it() {
    let stub = Stub::start().await;
    let failed = sign_in(&stub, &["code=another"]).await.unwrap_err();
    assert!(
        matches!(failed, SignInError::Api(ApiError::InvalidGrant)),
        "{failed:?}"
    );
    assert!(!failed.to_string().contains("another"), "{failed}");
}

#[tokio::test]
async fn a_dropped_sign_in_stops_listening() {
    let stub = Stub::start().await;
    let discord = client(&stub);
    let mut browser = stub.browser(&[]);
    let mut port = None;
    let mut issued = None;
    let open = |address: &str| {
        let address = Url::parse(address).unwrap();
        let (_, back) = address
            .query_pairs()
            .find(|(k, _)| k == "redirect_uri")
            .unwrap();
        port = Url::parse(&back).unwrap().port();
        browser(address.as_str())
    };
    let waiting = discord.sign_in(open, &mut issued);
    let gave_up = tokio::time::timeout(Duration::from_millis(100), waiting).await;
    assert!(gave_up.is_err(), "it was waiting for the browser");
    let after = TcpStream::connect(("127.0.0.1", port.unwrap())).await;
    assert_eq!(
        after.unwrap_err().kind(),
        std::io::ErrorKind::ConnectionRefused
    );
}

#[tokio::test(start_paused = true)]
async fn a_browser_that_never_comes_back_times_out_after_five_minutes() {
    let stub = Stub::start().await;
    let started = tokio::time::Instant::now();
    let result = sign_in(&stub, &[]).await;
    assert!(matches!(result, Err(SignInError::TimedOut)), "{result:?}");
    let waited = started.elapsed().as_secs();
    assert!((300..310).contains(&waited), "{waited} s");
}

#[tokio::test]
async fn a_browser_that_does_not_open_says_so_without_the_address() {
    let stub = Stub::start().await;
    let failed = client(&stub)
        .sign_in(|url| Err(format!("no handler for {url}")), &mut None)
        .await
        .unwrap_err();
    assert_eq!(failed.to_string(), "AudioMosh could not open your browser.");
}

#[tokio::test]
async fn a_refresh_replaces_both_tokens_and_a_used_one_is_an_invalid_grant() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    let discord = client(&stub);
    let next = discord
        .refresh(&signed.tokens.refresh, unix_ms())
        .await
        .unwrap();
    assert_eq!(next.access.expose(), "access-2");
    assert_eq!(next.refresh.expose(), "refresh-2");
    let used = discord.refresh(&signed.tokens.refresh, unix_ms()).await;
    assert!(matches!(used, Err(ApiError::InvalidGrant)), "{used:?}");
    let old = discord.profile(&signed.tokens.access).await;
    assert!(matches!(old, Err(ApiError::Unauthorized)), "{old:?}");

    // A fault of Discord's is no invalid grant, which would sign the user out.
    stub.record().instead.insert(
        "POST /api/oauth2/token".into(),
        denied(503, "invalid_grant"),
    );
    let down = discord.refresh(&next.refresh, unix_ms()).await;
    assert!(matches!(down, Err(ApiError::Status(503))), "{down:?}");
}

#[tokio::test]
async fn revoke_names_both_tokens() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    client(&stub).revoke(&signed.tokens).await;
    let mut revoked = stub.record().revoked.clone();
    revoked.sort();
    assert_eq!(revoked, ["access-1", "refresh-1"]);
}

#[tokio::test]
async fn a_pass_service_that_is_down_or_a_wrong_clock_says_which() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    let token = &signed.tokens.access;
    let (key, _) = device();
    let discord = client(&stub);

    let slow_clock = unix_ms() - 10 * 60 * 1000;
    assert_eq!(
        discord.request_pass(token, &key, slow_clock).await,
        Err(PassRefusal::ClockWrong)
    );

    stub.record()
        .instead
        .insert("POST /v1/pass".into(), denied(502, "discord_unavailable"));
    assert_eq!(
        discord.request_pass(token, &key, unix_ms()).await,
        Err(PassRefusal::Unavailable)
    );

    // Nothing listens there.
    let mut config = stub.config();
    config.pass_url = "http://127.0.0.1:9/v1/pass".into();
    let nowhere = Discord::new(config).unwrap();
    assert_eq!(
        nowhere.request_pass(token, &key, unix_ms()).await,
        Err(PassRefusal::Unavailable)
    );
}

#[tokio::test]
async fn no_call_follows_a_redirect() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    let elsewhere = Stub::start().await;
    let to = (
        307,
        format!("Location: {}/users/@me\r\n", elsewhere.config().api),
        Vec::new(),
    );
    for line in [
        "GET /api/users/@me",
        "POST /api/oauth2/token",
        "POST /v1/pass",
    ] {
        stub.record().instead.insert(line.into(), to.clone());
    }
    let discord = client(&stub);
    let (key, _) = device();
    let profile = discord.profile(&signed.tokens.access).await;
    assert!(matches!(profile, Err(ApiError::Status(307))), "{profile:?}");
    let tokens = discord.refresh(&signed.tokens.refresh, unix_ms()).await;
    assert!(matches!(tokens, Err(ApiError::Status(307))), "{tokens:?}");
    assert_eq!(
        discord
            .request_pass(&signed.tokens.access, &key, unix_ms())
            .await,
        Err(PassRefusal::Unavailable)
    );
    assert!(elsewhere.record().requests.is_empty());
}

#[tokio::test]
async fn an_answer_too_large_or_not_a_picture_is_refused() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    let discord = client(&stub);
    let id = FriendId::parse(&USER_ID.to_string()).unwrap();
    let hash = AvatarHash::parse(AVATAR).unwrap();
    let line = format!("GET /cdn/avatars/{USER_ID}/{AVATAR}.png");
    let png = "Content-Type: image/png\r\n";
    let large = [PNG, &vec![0; MAX_AVATAR_BYTES]].concat();
    for (headers, body) in [
        (png, large),
        (png, b"<html>".to_vec()),
        (png, PNG[..PNG.len() / 2].to_vec()),
        ("Content-Type: text/html\r\n", PNG.to_vec()),
        ("Content-Type: image/svg+xml\r\n", PNG.to_vec()),
        ("", PNG.to_vec()),
    ] {
        stub.record()
            .instead
            .insert(line.clone(), (200, headers.into(), body));
        let got = discord.avatar(id, &hash).await;
        assert!(
            matches!(got, Err(ApiError::Unreadable)),
            "{headers}: {got:?}"
        );
    }
    // A redirect is refused, and nothing asks where it points.
    let elsewhere = Stub::start().await;
    let to = format!("Location: {}/moved.png\r\n", elsewhere.config().cdn);
    stub.record().instead.insert(line, (302, to, Vec::new()));
    let got = discord.avatar(id, &hash).await;
    assert!(matches!(got, Err(ApiError::Status(302))), "{got:?}");
    assert!(elsewhere.record().requests.is_empty());
    let huge = vec![b' '; 5 * 1024 * 1024];
    stub.record().instead.insert(
        "GET /api/users/@me/relationships".into(),
        (200, String::new(), huge),
    );
    let got = discord.relationships(&signed.tokens.access).await;
    assert!(matches!(got, Err(ApiError::Unreadable)), "{got:?}");
}

#[tokio::test]
async fn a_sign_in_that_fails_after_the_exchange_hands_back_the_tokens() {
    let stub = Stub::start().await;
    stub.record()
        .instead
        .insert("GET /api/users/@me".into(), denied(500, "no"));
    let mut issued = None;
    let failed = client(&stub)
        .sign_in(stub.browser(&[APPROVE]), &mut issued)
        .await;
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(issued.unwrap().access.expose(), "access-1");
}

const CHECK_IN: &str = "POST /v1/directory";
const REMOVE: &str = "POST /v1/directory/remove";

/// `check_in`, `remove_device` and `remove_account`, each as far as whether it worked.
async fn directory_calls(
    discord: &Discord,
    token: &AccessToken,
    key: &SecretKey,
    now_ms: u64,
) -> [Result<(), DirectoryError>; 3] {
    [
        discord.check_in(token, key, now_ms).await.map(drop),
        discord.remove_device(key, now_ms).await,
        discord.remove_account(token, key, now_ms).await,
    ]
}

#[tokio::test]
async fn a_check_in_lists_friends_devices_and_both_removals_are_taken() {
    let stub = Stub::start().await;
    let signed = sign_in(&stub, &[APPROVE]).await.unwrap();
    let token = &signed.tokens.access;
    let (key, _) = device();
    let discord = client(&stub);

    let answer = discord.check_in(token, &key, unix_ms()).await.unwrap();
    assert!(answer.expires_at_ms > unix_ms() + 6 * DAY_MS);
    let listed: Vec<_> = answer
        .friends
        .iter()
        .map(|(id, keys)| (id.get(), keys.clone()))
        .collect();
    assert_eq!(listed, [(11, vec![LISTED])]);
    assert_eq!(discord.remove_device(&key, unix_ms()).await, Ok(()));
    assert_eq!(discord.remove_account(token, &key, unix_ms()).await, Ok(()));

    let slow_clock = unix_ms() - 10 * 60 * 1000;
    assert_eq!(
        directory_calls(&discord, token, &key, slow_clock).await,
        [Err(DirectoryError::ClockWrong); 3]
    );
    // A token Discord no longer takes still lets this device leave.
    let old = AccessToken::parse("access-0").unwrap();
    assert_eq!(
        directory_calls(&discord, &old, &key, unix_ms()).await,
        [
            Err(DirectoryError::SignInAgain),
            Ok(()),
            Err(DirectoryError::SignInAgain),
        ]
    );
}

/// The bytes on the wire against the vectors the service's own tests read. Their device key is
/// the public half of the seed `22…`, and Ed25519 signs one message one way.
#[tokio::test]
async fn a_directory_request_is_the_body_and_the_signature_the_service_reads() {
    let vectors = include_str!("../../../../services/api/test/vectors/directory.json");
    let vectors: serde_json::Value = serde_json::from_str(vectors).unwrap();
    let text = |k: &str| vectors[k].as_str().unwrap();
    let key = SecretKey::from_bytes(&[0x22; 32]);
    let public = HEXLOWER.encode(key.public().as_bytes());
    assert_eq!(public, text("device_key"));
    let token = AccessToken::parse(text("token")).unwrap();
    let now = vectors["timestamp_ms"].as_u64().unwrap();

    let stub = Stub::start().await;
    let discord = client(&stub);
    // The body is what was signed for: the message of `vector`, and these fields in this order.
    let check = |line: &str, vector: &str, with_token: bool| {
        let body = stub.record().bodies[line].clone();
        let body = String::from_utf8(body).unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let signature = json["signature"].as_str().unwrap();
        let token = match with_token {
            true => format!(r#""token":"{}","#, token.expose()),
            false => String::new(),
        };
        let want = format!(
            r#"{{{token}"device_key":"{public}","timestamp_ms":{now},"signature":"{signature}"}}"#
        );
        assert_eq!(body, want);
        let signature = HEXLOWER.decode(signature.as_bytes()).unwrap();
        let signature = Signature::from_bytes(&signature.try_into().unwrap());
        let message = HEXLOWER.decode(text(vector).as_bytes()).unwrap();
        let signer = PublicKey::from_bytes(key.public().as_bytes()).unwrap();
        assert!(signer.verify(&message, &signature).is_ok(), "{vector}");
    };

    let answer = vectors["answer"]["body"].as_str().unwrap();
    stub.record().instead.insert(
        CHECK_IN.into(),
        (200, String::new(), answer.as_bytes().to_vec()),
    );
    let got = discord.check_in(&token, &key, now).await;
    assert_eq!(got.ok(), mosh_core::directory::parse_answer(answer));
    check(CHECK_IN, "check_in_message", true);

    stub.record().instead.insert(
        REMOVE.into(),
        (200, String::new(), br#"{"ok":true}"#.into()),
    );
    assert_eq!(discord.remove_device(&key, now).await, Ok(()));
    check(REMOVE, "remove_device_message", false);
    assert_eq!(discord.remove_account(&token, &key, now).await, Ok(()));
    check(REMOVE, "remove_account_message", true);
}

#[tokio::test]
async fn each_directory_refusal_says_what_to_do() {
    use DirectoryError::*;
    let stub = Stub::start().await;
    let discord = client(&stub);
    let token = AccessToken::parse("access-1").unwrap();
    let (key, _) = device();
    let coded = [
        (400, "bad_request", Bug),
        (400, "stale_timestamp", ClockWrong),
        (401, "bad_signature", Bug),
        (401, "discord_refused_token", SignInAgain),
        (403, "origin_not_allowed", Bug),
        (403, "wrong_application", SignInAgain),
        (403, "missing_scope", SignInAgain),
        (405, "method_not_allowed", Bug),
        (409, "removed", TryLater),
        (413, "body_too_large", Bug),
        (415, "unsupported_media_type", Bug),
        (429, "slow_down", TryLater),
        (500, "misconfigured", TryLater),
        (502, "discord_unavailable", TryLater),
        (503, "directory_unavailable", TryLater),
    ]
    .map(|(status, code, want)| (denied(status, code), want));
    // What something in the way of the service answers: the rate limit, a portal, nothing.
    let uncoded = [
        (429, "<html>"),
        (403, "<html>blocked</html>"),
        (200, "<html>sign in to this network</html>"),
        (200, r#"{"error":"slow_down"}"#),
    ]
    .map(|(status, body)| ((status, String::new(), body.into()), TryLater));
    for (answer, want) in coded.into_iter().chain(uncoded) {
        for line in [CHECK_IN, REMOVE] {
            stub.record().instead.insert(line.into(), answer.clone());
        }
        assert_eq!(
            directory_calls(&discord, &token, &key, unix_ms()).await,
            [Err(want); 3],
            "{} {}",
            answer.0,
            String::from_utf8_lossy(&answer.2)
        );
    }
}

#[tokio::test]
async fn a_directory_answer_is_read_under_its_cap_and_no_redirect_is_followed() {
    let stub = Stub::start().await;
    let discord = client(&stub);
    let token = AccessToken::parse("access-1").unwrap();
    let (key, _) = device();
    // Good answers but for their length.
    let pad = " ".repeat(MAX_ANSWER_BYTES);
    for (line, body) in [
        (
            CHECK_IN,
            format!(r#"{{"expires_at_ms":1,"friends":[]{pad}}}"#),
        ),
        (REMOVE, format!(r#"{{"ok":true{pad}}}"#)),
    ] {
        stub.record()
            .instead
            .insert(line.into(), (200, String::new(), body.into_bytes()));
    }
    assert_eq!(
        directory_calls(&discord, &token, &key, unix_ms()).await,
        [Err(DirectoryError::TryLater); 3]
    );

    let elsewhere = Stub::start().await;
    let pass_url = elsewhere.config().pass_url;
    let to = (307, format!("Location: {pass_url}\r\n"), Vec::new());
    for line in [CHECK_IN, REMOVE] {
        stub.record().instead.insert(line.into(), to.clone());
    }
    assert_eq!(
        directory_calls(&discord, &token, &key, unix_ms()).await,
        [Err(DirectoryError::TryLater); 3]
    );
    assert!(elsewhere.record().requests.is_empty());
}

/// What `call` gives, and after how many seconds, when `silent` takes its request and never
/// answers. The clock runs until the request is there, and only then stops: a stopped clock jumps
/// to the next timer whenever the runtime has nothing to do, and while the kernel still connects
/// that timer is the client's `CONNECT_TIMEOUT`.
async fn unanswered<T>(silent: &TcpListener, call: impl Future<Output = T>) -> (T, u64) {
    let started = tokio::time::Instant::now();
    let silence = async {
        let (mut stream, _) = silent.accept().await.unwrap();
        stream.read_u8().await.unwrap();
        tokio::time::pause();
        std::future::pending::<()>().await
    };
    tokio::select! {
        got = call => (got, started.elapsed().as_secs()),
        () = silence => unreachable!("it holds the connection until the call ends"),
    }
}

/// Sign-out waits on a removal, so it gives up as fast as a revoke does.
#[tokio::test]
async fn a_directory_that_never_answers_is_given_up_on() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = Stub::start().await.config();
    config.pass_url = format!("http://{}/v1/pass", silent.local_addr().unwrap());
    let discord = Discord::new(config).unwrap();
    let token = AccessToken::parse("access-1").unwrap();
    let (key, _) = device();

    let (got, waited) = unanswered(&silent, discord.check_in(&token, &key, unix_ms())).await;
    assert_eq!((got.err(), waited), (Some(DirectoryError::TryLater), 20));
    tokio::time::resume();
    let removal = discord.remove_account(&token, &key, unix_ms());
    let (got, waited) = unanswered(&silent, removal).await;
    assert_eq!((got, waited), (Err(DirectoryError::TryLater), 5));
}

//! The signed-in account as `discord.json` keeps it: the tokens, the scopes Discord granted,
//! the profile, and the pass if one was had.
//!
//! ```json
//! {
//!   "accessToken": "...", "refreshToken": "...", "expiresAtMs": 1800000000000,
//!   "scopes": "identify relationships.read",
//!   "id": "80351110224678912", "handle": "ada.static", "name": "Ada",
//!   "avatar": "0123456789abcdef0123456789abcdef",
//!   "pass": "<284 lowercase hex characters>"
//! }
//! ```
//!
//! `avatar` and `pass` are left out when there is none. Persisted formats only add fields
//! (ARCHITECTURE.md, Persisted files), so the scopes are words in a string: a later scope is
//! one more word, which this build ignores.

use data_encoding::HEXLOWER;
use serde_json::{Map, Value, json};

use super::{AccessToken, Profile, RefreshToken, Scopes, Tokens};
use crate::friends::{AvatarHash, FriendId};
use crate::pass::Pass;

/// The file's name in the app's config folder.
pub const FILE: &str = "discord.json";
/// The most bytes read from the file. The longest tokens and a pass take under 2 KiB.
pub const MAX_FILE_BYTES: usize = 16 * 1024;

/// A signed-in account. Its `Debug` shows no token and no Discord id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub tokens: Tokens,
    pub profile: Profile,
    /// The last pass the service gave this device. Nothing here has checked it.
    pub pass: Option<Pass>,
}

impl Account {
    /// Reads the file, field by field. None, which means signed out, when the text is over
    /// [`MAX_FILE_BYTES`], is not a JSON object, or lacks a token, an expiry, the `identify`
    /// scope, an id or a username. A pass that does not read is left out.
    pub fn parse(text: &str) -> Option<Self> {
        // An editor may leave a BOM. `friends.json` is read without it too.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let obj = super::object(text.as_bytes(), MAX_FILE_BYTES)?;
        let text = |key: &str| obj.get(key).and_then(Value::as_str);
        let scopes = Scopes::parse(text("scopes")?);
        if !scopes.identify {
            return None;
        }
        Some(Self {
            tokens: Tokens {
                access: AccessToken::parse(text("accessToken")?)?,
                refresh: RefreshToken::parse(text("refreshToken")?)?,
                expires_at_ms: obj.get("expiresAtMs")?.as_u64()?,
                scopes,
            },
            profile: Profile::from_fields(&obj, "handle", "name")?,
            pass: text("pass")
                .and_then(|hex| HEXLOWER.decode(hex.as_bytes()).ok())
                .and_then(|bytes| Pass::parse(&bytes).ok()),
        })
    }

    /// The file's text. [`Account::parse`] reads it back as this account. It holds the tokens.
    pub fn to_json(&self) -> String {
        let mut out = Map::new();
        let tokens = &self.tokens;
        out.insert("accessToken".into(), json!(tokens.access.expose()));
        out.insert("refreshToken".into(), json!(tokens.refresh.expose()));
        out.insert("expiresAtMs".into(), json!(tokens.expires_at_ms));
        out.insert("scopes".into(), json!(tokens.scopes.param()));
        let profile = &self.profile;
        out.insert("id".into(), json!(profile.id.get().to_string()));
        out.insert("handle".into(), json!(profile.handle));
        out.insert("name".into(), json!(profile.name));
        if let Some(avatar) = &profile.avatar {
            out.insert("avatar".into(), json!(avatar.as_str()));
        }
        if let Some(pass) = &self.pass {
            out.insert("pass".into(), json!(HEXLOWER.encode(&pass.to_bytes())));
        }
        Value::Object(out).to_string()
    }
}

/// The fixed account the downgrade fixture of [`FILE`] is written from. Nothing in it is real.
#[doc(hidden)]
pub fn fixture() -> Account {
    let mut pass = b"audiomosh-pass-v1".to_vec();
    pass.push(1);
    pass.extend(1u32.to_be_bytes());
    pass.extend(80_351_110_224_678_912u64.to_be_bytes());
    pass.extend([1; 32]);
    pass.extend(1_800_000_000_000u64.to_be_bytes());
    pass.extend(1_800_604_800_000u64.to_be_bytes());
    pass.extend([0; 64]);
    Account {
        tokens: Tokens {
            access: AccessToken::parse("test-access-token").expect("a token"),
            refresh: RefreshToken::parse("test-refresh-token").expect("a token"),
            expires_at_ms: 1_800_604_800_000,
            scopes: Scopes::ALL,
        },
        profile: Profile {
            id: FriendId::parse("80351110224678912").expect("an id"),
            handle: "ada.static".into(),
            name: "Ada".into(),
            avatar: AvatarHash::parse("a_0123456789abcdef0123456789abcdef"),
        },
        pass: Some(Pass::parse(&pass).expect("a pass")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_reads_back_as_the_account_that_wrote_it() {
        let account = fixture();
        assert_eq!(Account::parse(&account.to_json()), Some(account.clone()));
        let marked = format!("\u{feff}{}", account.to_json());
        assert_eq!(Account::parse(&marked), Some(account.clone()));
        let without = Account {
            pass: None,
            profile: Profile {
                avatar: None,
                ..account.profile.clone()
            },
            ..account
        };
        let text = without.to_json();
        assert!(!text.contains("pass") && !text.contains("avatar"), "{text}");
        assert_eq!(Account::parse(&text), Some(without));
    }

    fn changed(key: &str, value: Option<Value>) -> Option<Account> {
        let mut obj: Map<String, Value> = serde_json::from_str(&fixture().to_json()).unwrap();
        match value {
            Some(value) => obj.insert(key.into(), value),
            None => obj.remove(key),
        };
        Account::parse(&Value::Object(obj).to_string())
    }

    #[test]
    fn a_file_without_what_sign_in_needs_means_signed_out() {
        for key in [
            "accessToken",
            "refreshToken",
            "expiresAtMs",
            "scopes",
            "id",
            "handle",
        ] {
            assert_eq!(changed(key, None), None, "{key}");
            assert_eq!(changed(key, Some(json!(true))), None, "{key}");
        }
        assert_eq!(changed("scopes", Some(json!("relationships.read"))), None);
        assert_eq!(changed("accessToken", Some(json!("a b"))), None);
        for text in ["", "[]", "null", "{", "{}"] {
            assert_eq!(Account::parse(text), None, "{text}");
        }
        assert_eq!(
            changed("pad", Some(json!("x".repeat(MAX_FILE_BYTES)))),
            None
        );
    }

    #[test]
    fn a_field_that_does_not_read_costs_only_itself() {
        let account = changed("later", Some(json!({"x": 1}))).unwrap();
        assert_eq!(account, fixture());
        for bad in [
            json!("00"),
            json!("zz".repeat(142)),
            json!("AB".repeat(142)),
            json!("00".repeat(142)),
            json!(7),
        ] {
            let account = changed("pass", Some(bad.clone())).unwrap();
            assert_eq!(account.pass, None, "{bad}");
        }
        assert_eq!(changed("name", None).unwrap().profile.name, "ada.static");
        assert_eq!(
            changed("avatar", Some(json!("../x")))
                .unwrap()
                .profile
                .avatar,
            None
        );
    }

    #[test]
    fn an_account_shows_no_token_or_id_in_debug() {
        let shown = format!("{:?}", fixture());
        for secret in [
            "test-access-token",
            "test-refresh-token",
            "80351110224678912",
        ] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }
}

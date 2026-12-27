//! What Discord gives a signed-in app: tokens, the scopes it granted, and who the user is.

use serde_json::Value;

use crate::friends::{AvatarHash, FriendId};

/// The most bytes read of Discord's answer to a token or a user request.
pub const MAX_ANSWER_BYTES: usize = 16 * 1024;
/// The most characters of a token. Discord's are about 30.
pub const MAX_TOKEN_CHARS: usize = 512;
/// The longest life an access token may claim, in seconds. Discord gives 7 days.
const MAX_LIFETIME_S: u64 = 366 * 24 * 60 * 60;

/// Printable ASCII with no space, quote or backslash: safe in a header, a form and the pass
/// request, which takes no `\` escape.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_TOKEN_CHARS
        && text
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

/// The two tokens are separate types, so a refresh token is never sent where an access token
/// goes. Neither shows in `Debug`.
macro_rules! secret {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, PartialEq, Eq)]
        pub struct $name(String);

        impl $name {
            pub fn parse(text: &str) -> Option<Self> {
                is_token(text).then(|| Self(text.to_owned()))
            }

            /// The token itself, to send to whoever it is for and nowhere else.
            pub fn expose(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        }
    };
}

secret!(AccessToken, "Proves to Discord's API who the user is.");
secret!(
    RefreshToken,
    "Buys the next [`AccessToken`]. Discord replaces it at each use."
);

/// Which of the scopes this app asks for Discord granted. Others are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scopes {
    /// Who the user is. Sign-in needs it.
    pub identify: bool,
    /// The user's friends list, `relationships.read`. Discord may withhold it.
    pub relationships: bool,
}

impl Scopes {
    pub const ALL: Self = Self {
        identify: true,
        relationships: true,
    };
    pub const IDENTIFY: Self = Self {
        identify: true,
        relationships: false,
    };

    /// Reads a space-separated `scope` value.
    pub fn parse(text: &str) -> Self {
        let has = |name| text.split(' ').any(|s| s == name);
        Self {
            identify: has("identify"),
            relationships: has("relationships.read"),
        }
    }

    /// The `scope` value [`Scopes::parse`] reads back.
    pub fn param(self) -> &'static str {
        match (self.identify, self.relationships) {
            (true, true) => "identify relationships.read",
            (true, false) => "identify",
            (false, true) => "relationships.read",
            (false, false) => "",
        }
    }
}

/// The answer to a code exchange or a refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub access: AccessToken,
    pub refresh: RefreshToken,
    /// When the access token stops working, in ms since the Unix epoch.
    pub expires_at_ms: u64,
    pub scopes: Scopes,
}

impl Tokens {
    /// Reads the token endpoint's answer, received at `now_ms`. None for anything but a bearer
    /// token with a refresh token, a life from 1 second to a year, and the `identify` scope.
    pub fn parse_answer(body: &[u8], now_ms: u64) -> Option<Self> {
        let obj = super::object(body, MAX_ANSWER_BYTES)?;
        let text = |key: &str| obj.get(key).and_then(Value::as_str);
        if !text("token_type")?.eq_ignore_ascii_case("bearer") {
            return None;
        }
        let life_s = obj
            .get("expires_in")?
            .as_u64()
            .filter(|s| (1..=MAX_LIFETIME_S).contains(s))?;
        let scopes = Scopes::parse(text("scope")?);
        if !scopes.identify {
            return None;
        }
        Some(Self {
            access: AccessToken::parse(text("access_token")?)?,
            refresh: RefreshToken::parse(text("refresh_token")?)?,
            expires_at_ms: now_ms.saturating_add(life_s * 1000),
            scopes,
        })
    }
}

/// Who signed in, as `GET /users/@me` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: FriendId,
    /// The username, unique on Discord. Never empty.
    pub handle: String,
    /// The display name, else the username. Never empty.
    pub name: String,
    pub avatar: Option<AvatarHash>,
}

impl Profile {
    /// Reads Discord's answer. None without a readable id and username.
    pub fn parse_answer(body: &[u8]) -> Option<Self> {
        let obj = super::object(body, MAX_ANSWER_BYTES)?;
        Self::from_fields(&obj, "username", "global_name")
    }

    /// The profile in `obj`, whose username and display name sit under these keys.
    pub(super) fn from_fields(
        obj: &serde_json::Map<String, Value>,
        handle: &str,
        name: &str,
    ) -> Option<Self> {
        let text = |key: &str| obj.get(key).and_then(Value::as_str);
        let clean = |key: &str| crate::friends::name(text(key).unwrap_or(""));
        let handle = clean(handle);
        if handle.is_empty() {
            return None;
        }
        let name = clean(name);
        Some(Self {
            id: FriendId::parse(text("id")?)?,
            name: if name.is_empty() {
                handle.clone()
            } else {
                name
            },
            handle,
            avatar: text("avatar").and_then(AvatarHash::parse),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;
    const ANSWER: &str = r#"{"token_type":"Bearer","access_token":"access-1","expires_in":604800,
        "refresh_token":"refresh-1","scope":"identify relationships.read"}"#;

    #[test]
    fn a_token_answer_reads() {
        let tokens = Tokens::parse_answer(ANSWER.as_bytes(), NOW).unwrap();
        assert_eq!(tokens.access.expose(), "access-1");
        assert_eq!(tokens.refresh.expose(), "refresh-1");
        assert_eq!(tokens.expires_at_ms, NOW + 7 * 24 * 60 * 60 * 1000);
        assert_eq!(tokens.scopes, Scopes::ALL);
    }

    #[test]
    fn a_token_never_shows_in_debug() {
        let tokens = Tokens::parse_answer(ANSWER.as_bytes(), NOW).unwrap();
        let shown = format!("{tokens:?} {tokens:#?}");
        assert!(!shown.contains("access-1"), "{shown}");
        assert!(!shown.contains("refresh-1"), "{shown}");
    }

    #[test]
    fn a_token_answer_that_is_not_one_is_refused() {
        let with = |from: &str, to: &str| {
            assert!(ANSWER.contains(from), "{from}");
            Tokens::parse_answer(ANSWER.replace(from, to).as_bytes(), NOW)
        };
        for (from, to) in [
            ("Bearer", "mac"),
            (r#""access-1""#, r#""""#),
            (r#""access-1""#, r#""has space""#),
            (r#""access-1""#, r#""line\nbreak""#),
            (r#""access-1""#, r#""quo\"te""#),
            (r#""access-1""#, r#""back\\slash""#),
            (r#""access-1""#, r#""né""#),
            (r#""access-1""#, "7"),
            (r#""refresh-1""#, "null"),
            ("604800", "0"),
            ("604800", "-5"),
            ("604800", "1.5"),
            ("604800", "99999999999"),
            ("identify relationships.read", "relationships.read"),
            (r#""scope""#, r#""scopes""#),
        ] {
            assert_eq!(with(from, to), None, "{to}");
        }
        let longest = "t".repeat(MAX_TOKEN_CHARS);
        assert!(with("access-1", &longest).is_some());
        assert_eq!(with("access-1", &format!("{longest}t")), None);
        for body in ["", "[]", "null", "{", r#"{"error":"invalid_grant"}"#] {
            assert_eq!(Tokens::parse_answer(body.as_bytes(), NOW), None, "{body}");
        }
        let mut large = ANSWER.to_owned();
        large.push_str(&" ".repeat(MAX_ANSWER_BYTES));
        assert_eq!(Tokens::parse_answer(large.as_bytes(), NOW), None);
    }

    #[test]
    fn scopes_read_their_own_words_and_ignore_the_rest() {
        assert_eq!(Scopes::parse("identify"), Scopes::IDENTIFY);
        assert_eq!(
            Scopes::parse("email relationships.read identify"),
            Scopes::ALL
        );
        assert!(!Scopes::parse("identifyx Relationships.read").identify);
        for scopes in [Scopes::ALL, Scopes::IDENTIFY] {
            assert_eq!(Scopes::parse(scopes.param()), scopes);
        }
    }

    #[test]
    fn a_profile_takes_the_display_name_else_the_username() {
        let hash = "0123456789abcdef0123456789abcdef";
        let full = format!(
            r#"{{"id":"80351110224678912","username":"ada.static","global_name":"Ada","avatar":"{hash}","email":"x"}}"#
        );
        let got = Profile::parse_answer(full.as_bytes()).unwrap();
        assert_eq!(got.id.get(), 80_351_110_224_678_912);
        assert_eq!(
            (got.handle.as_str(), got.name.as_str()),
            ("ada.static", "Ada")
        );
        assert_eq!(got.avatar.as_ref().map(AvatarHash::as_str), Some(hash));
        assert!(!format!("{got:?}").contains("80351110224678912"));

        let bare = br#"{"id":"5","username":"bix","global_name":null,"avatar":"../../x"}"#;
        let got = Profile::parse_answer(bare).unwrap();
        assert_eq!((got.name.as_str(), &got.avatar), ("bix", &None));
    }

    #[test]
    fn a_profile_without_an_id_or_a_username_is_refused() {
        for body in [
            r#"{"username":"bix"}"#.to_owned(),
            r#"{"id":5,"username":"bix"}"#.to_owned(),
            r#"{"id":"0","username":"bix"}"#.to_owned(),
            r#"{"id":"5"}"#.to_owned(),
            r#"{"id":"5","username":"  "}"#.to_owned(),
            r#"{"id":"5","username":"a\u0007"}"#.to_owned(),
            format!(r#"{{"id":"5","username":"{}"}}"#, "n".repeat(33)),
            format!(
                r#"{{"id":"5","username":"bix","pad":"{}"}}"#,
                "x".repeat(MAX_ANSWER_BYTES)
            ),
        ] {
            assert_eq!(Profile::parse_answer(body.as_bytes()), None, "{body}");
        }
    }
}

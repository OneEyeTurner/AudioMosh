//! What the webview gets of the Discord account: no token, no pass and no Discord id.

use mosh_core::discord::PassRefusal;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiscordAccount {
    #[default]
    SignedOut,
    /// The browser is open on Discord's page.
    SigningIn,
    SignedIn {
        /// The display name, else the username.
        name: String,
        /// The username.
        handle: String,
        /// A `data:image/png` URL: the CSP allows no image from Discord's CDN.
        picture: Option<String>,
        /// How many Discord friends the app knows, or null for the profile alone.
        friends: Option<usize>,
        /// Whether a pass in date is held.
        pass: bool,
        /// One sentence on why there is no pass.
        notice: Option<&'static str>,
    },
}

/// The sentence that tells the user why there is no pass.
pub fn notice(why: PassRefusal) -> &'static str {
    match why {
        PassRefusal::ClockWrong => {
            "This computer's clock is more than 5 minutes off. Set the clock, then sign in again."
        }
        PassRefusal::Unavailable => {
            "AudioMosh's sign-in service is not reachable right now. AudioMosh will try again."
        }
        PassRefusal::SignInAgain => {
            "AudioMosh's sign-in service did not accept your Discord sign-in. Sign out, then sign \
             in again."
        }
        PassRefusal::Bug => {
            "AudioMosh's sign-in service refused the request. AudioMosh will try again."
        }
        PassRefusal::Local => {
            "AudioMosh could not prepare the request to its sign-in service on this computer. \
             AudioMosh will try again."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The page reads exactly these names.
    #[test]
    fn the_page_gets_these_fields_and_no_others() {
        let shown = |account| serde_json::to_value::<DiscordAccount>(account).unwrap();
        assert_eq!(
            shown(DiscordAccount::SignedOut),
            json!({ "kind": "signedOut" })
        );
        assert_eq!(
            shown(DiscordAccount::SigningIn),
            json!({ "kind": "signingIn" })
        );
        assert_eq!(
            shown(DiscordAccount::SignedIn {
                name: "Ada".into(),
                handle: "ada.static".into(),
                picture: None,
                friends: None,
                pass: false,
                notice: Some(notice(PassRefusal::Unavailable)),
            }),
            json!({
                "kind": "signedIn", "name": "Ada", "handle": "ada.static", "picture": null,
                "friends": null, "pass": false,
                "notice": "AudioMosh's sign-in service is not reachable right now. \
                           AudioMosh will try again."
            })
        );
    }
}

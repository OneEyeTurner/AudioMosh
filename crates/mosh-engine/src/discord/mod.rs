//! Sign in with Discord, the network half: the loopback listener, the calls to Discord's API and
//! CDN, and the calls to the pass service, for a pass and for its friend directory.
//! `mosh_core::discord` and `mosh_core::directory` read what they answer.
//!
//! A token goes to Discord and to the pass service only: no call follows a redirect. No error
//! here holds a token, an id, a pass or a link.

mod api;
mod directory;
mod loopback;
mod sign_in;
#[cfg(any(test, feature = "test-stub"))]
pub mod stub;
#[cfg(test)]
mod tests;

use std::time::Duration;

use thiserror::Error;

use crate::fetch::http::{net_text, tls_client};

pub use api::{MAX_AVATAR_BYTES, Relationships};
pub use directory::DirectoryError;
pub use sign_in::{SignInError, SignedIn};

/// Where the app asks for a pass.
pub const PASS_URL: &str = "https://api.audiomosh.party/v1/pass";
/// The longest one call may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Sign-out must not wait on a Discord that does not answer.
const REVOKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Which servers to talk to, and as which application.
#[derive(Debug, Clone)]
pub struct Config {
    /// Discord's API, without a trailing slash.
    pub api: String,
    /// Discord's CDN, without a trailing slash.
    pub cdn: String,
    /// The pass service's endpoint. The friend directory's routes are beside it.
    pub pass_url: String,
    /// The Discord application's id, a public value.
    pub client_id: String,
    /// Whether to honor `HTTPS_PROXY` and friends.
    pub proxy: bool,
}

impl Config {
    pub fn production(client_id: &str) -> Self {
        Self {
            api: "https://discord.com/api/v10".into(),
            cdn: "https://cdn.discordapp.com".into(),
            pass_url: PASS_URL.into(),
            client_id: client_id.to_owned(),
            proxy: true,
        }
    }
}

/// Why a call to Discord gave nothing. The app shows the message as it is written.
#[derive(Debug, Error)]
pub enum ApiError {
    /// The cause, for a log. It holds no link and no token.
    #[error("AudioMosh could not reach Discord. Check your connection, then try again.")]
    Network(String),
    #[error("Discord answered with error {0}. Try again later.")]
    Status(u16),
    #[error("AudioMosh could not read Discord's answer.")]
    Unreadable,
    /// 401: the access token does not work.
    #[error("Discord no longer accepts this sign-in. Sign in again.")]
    Unauthorized,
    /// The refresh token or the code is used up or withdrawn. Only a new sign-in helps.
    #[error("Discord did not accept the sign-in. Try again.")]
    InvalidGrant,
}

/// The client every call here goes through.
pub struct Discord {
    config: Config,
    http: reqwest::Client,
}

impl Discord {
    pub fn new(config: Config) -> Result<Self, ApiError> {
        let http = tls_client(config.proxy, reqwest::redirect::Policy::none())
            .map_err(ApiError::Network)?;
        Ok(Self { config, http })
    }
}

fn network(e: reqwest::Error) -> ApiError {
    ApiError::Network(net_text(e))
}

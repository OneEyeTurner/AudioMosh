//! One sign-in: the browser, the loopback redirect, the code exchange, then who the user is and
//! their friends.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mosh_core::discord::{Pkce, Profile, Refusal, Scopes, State, Tokens, authorize_url};
use mosh_core::friends::Seen;
use thiserror::Error;
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use super::loopback::{Answer, Loopback};
use super::{ApiError, Discord};
use crate::fetch::redact_urls;

/// How long the user has in the browser.
const BROWSER_WAIT: Duration = Duration::from_secs(5 * 60);

/// What a sign-in got.
#[derive(Debug)]
pub struct SignedIn {
    pub tokens: Tokens,
    pub profile: Profile,
    /// The friends list, or None when Discord gave none: the scope was not granted, or the read
    /// failed.
    pub relationships: Option<Vec<Seen>>,
}

#[derive(Debug, Error)]
pub enum SignInError {
    /// The app gave up, or the user said no on Discord's page.
    #[error("Sign-in cancelled.")]
    Cancelled,
    #[error("Discord sign-in took too long. Try again.")]
    TimedOut,
    #[error("AudioMosh could not wait for Discord's answer on this computer: {0}")]
    Listen(std::io::Error),
    #[error("AudioMosh could not open your browser: {0}")]
    Browser(String),
    #[error("Discord refused the sign-in.")]
    Refused,
    #[error(transparent)]
    Api(#[from] ApiError),
}

/// The code and what its exchange needs.
struct Approved {
    answer: Answer,
    redirect_uri: String,
    pkce: Pkce,
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Discord {
    /// Signs the user in. `open_browser` shows them the address it is given, and is called a
    /// second time when Discord refuses the friends scope, to ask for the profile alone.
    /// Sending on `cancel`, or dropping it, gives up.
    pub async fn sign_in(
        &self,
        open_browser: impl FnMut(&str) -> Result<(), String>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<SignedIn, SignInError> {
        tokio::select! {
            biased;
            _ = cancel => Err(SignInError::Cancelled),
            signed_in = self.flow(open_browser) => signed_in,
        }
    }

    async fn flow(
        &self,
        mut open_browser: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<SignedIn, SignInError> {
        let deadline = Instant::now() + BROWSER_WAIT;
        let mut approved = self.ask(Scopes::ALL, &mut open_browser, deadline).await?;
        if matches!(approved.answer, Answer::Refused(Refusal::InvalidScope)) {
            approved = self
                .ask(Scopes::IDENTIFY, &mut open_browser, deadline)
                .await?;
        }
        let code = match approved.answer {
            Answer::Code(code) => code,
            Answer::Refused(Refusal::AccessDenied) => return Err(SignInError::Cancelled),
            Answer::Refused(_) => return Err(SignInError::Refused),
        };
        let tokens = self
            .exchange(&code, &approved.redirect_uri, &approved.pkce, unix_ms())
            .await?;
        let profile = self.profile(&tokens.access).await?;
        let relationships = if tokens.scopes.relationships {
            self.relationships(&tokens.access).await.ok()
        } else {
            None
        };
        Ok(SignedIn {
            tokens,
            profile,
            relationships,
        })
    }

    /// Sends the user to Discord's page once, with a new listener, state and PKCE pair.
    async fn ask(
        &self,
        scopes: Scopes,
        open_browser: &mut impl FnMut(&str) -> Result<(), String>,
        deadline: Instant,
    ) -> Result<Approved, SignInError> {
        let loopback = Loopback::bind().await.map_err(SignInError::Listen)?;
        let redirect_uri = loopback.redirect_uri();
        let state = State::new(rand::random());
        let pkce = Pkce::new(rand::random());
        let url = authorize_url(&self.config.client_id, &redirect_uri, scopes, &state, &pkce);
        open_browser(&url).map_err(|e| SignInError::Browser(redact_urls(&e)))?;
        let answer = timeout_at(deadline, loopback.wait(state))
            .await
            .map_err(|_| SignInError::TimedOut)?;
        Ok(Approved {
            answer,
            redirect_uri,
            pkce,
        })
    }
}

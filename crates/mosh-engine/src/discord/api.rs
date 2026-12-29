//! The calls: Discord's token, user, friends and revoke endpoints, its CDN, and the pass service.

use iroh::SecretKey;
use mosh_core::discord::{
    AccessToken, AuthCode, MAX_ANSWER_BYTES, MAX_PASS_ANSWER_BYTES, PassRefusal, Pkce, Profile,
    RefreshToken, Tokens, parse_pass_answer, pass_request_body,
};
use mosh_core::friends::{
    AvatarHash, FriendId, MAX_RELATIONSHIPS_BYTES, Seen, parse_relationships,
};
use mosh_core::ids::PeerId;
use mosh_core::pass::{Pass, request_message};
use reqwest::header::CONTENT_TYPE;
use url::form_urlencoded;

use super::{ApiError, Discord, REQUEST_TIMEOUT, REVOKE_TIMEOUT, network};

/// The most bytes of a profile picture. A 64 pixel PNG takes under 20 KiB.
pub const MAX_AVATAR_BYTES: usize = 256 * 1024;
/// A picture that takes longer is given up on.
const AVATAR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What became of a read of the friends list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relationships {
    Listed(Vec<Seen>),
    /// The scope was not granted, or Discord answered 401 or 403.
    Withheld,
    /// Discord was out of reach, or its answer did not read. A later read may give the list.
    Failed,
}

/// The body, at most `max` bytes of it.
pub(super) async fn read(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, ApiError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if body.len() + chunk.len() > max {
            return Err(ApiError::Unreadable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn form(fields: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}

impl Discord {
    fn post_form(&self, path: &str, fields: &[(&str, &str)]) -> reqwest::RequestBuilder {
        self.http
            .post(format!("{}{path}", self.config.api))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form(fields))
    }

    async fn token(&self, fields: &[(&str, &str)], now_ms: u64) -> Result<Tokens, ApiError> {
        let response = self
            .post_form("/oauth2/token", fields)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(network)?;
        let status = response.status().as_u16();
        let body = read(response, MAX_ANSWER_BYTES).await?;
        if status == 200 {
            return Tokens::parse_answer(&body, now_ms).ok_or(ApiError::Unreadable);
        }
        let error = serde_json::from_slice::<serde_json::Value>(&body).ok();
        if status == 400 && error.is_some_and(|e| e["error"] == "invalid_grant") {
            return Err(ApiError::InvalidGrant);
        }
        Err(ApiError::Status(status))
    }

    pub(super) async fn exchange(
        &self,
        code: &AuthCode,
        redirect_uri: &str,
        pkce: &Pkce,
        now_ms: u64,
    ) -> Result<Tokens, ApiError> {
        self.token(
            &[
                ("client_id", &self.config.client_id),
                ("grant_type", "authorization_code"),
                ("code", code.expose()),
                ("redirect_uri", redirect_uri),
                ("code_verifier", pkce.verifier()),
            ],
            now_ms,
        )
        .await
    }

    /// New tokens for `refresh`, which Discord then no longer takes.
    pub async fn refresh(&self, refresh: &RefreshToken, now_ms: u64) -> Result<Tokens, ApiError> {
        self.token(
            &[
                ("client_id", &self.config.client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh.expose()),
            ],
            now_ms,
        )
        .await
    }

    /// Asks Discord to forget both tokens. Best effort: nothing is left to do when it fails.
    pub async fn revoke(&self, tokens: &Tokens) {
        let revoke = |token: &str| {
            self.post_form(
                "/oauth2/token/revoke",
                &[("token", token), ("client_id", &self.config.client_id)],
            )
            .timeout(REVOKE_TIMEOUT)
            .send()
        };
        let _ = tokio::join!(
            revoke(tokens.refresh.expose()),
            revoke(tokens.access.expose())
        );
    }

    /// A `GET` of Discord's API as the user.
    async fn get(&self, path: &str, token: &AccessToken, max: usize) -> Result<Vec<u8>, ApiError> {
        let response = self
            .http
            .get(format!("{}{path}", self.config.api))
            .bearer_auth(token.expose())
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(network)?;
        match response.status().as_u16() {
            200 => read(response, max).await,
            401 => Err(ApiError::Unauthorized),
            status => Err(ApiError::Status(status)),
        }
    }

    pub async fn profile(&self, token: &AccessToken) -> Result<Profile, ApiError> {
        let body = self.get("/users/@me", token, MAX_ANSWER_BYTES).await?;
        Profile::parse_answer(&body).ok_or(ApiError::Unreadable)
    }

    /// The friends list, as far as `tokens` get it.
    pub async fn friends_list(&self, tokens: &Tokens) -> Relationships {
        if !tokens.scopes.relationships {
            return Relationships::Withheld;
        }
        match self.relationships(&tokens.access).await {
            Ok(list) => Relationships::Listed(list),
            Err(ApiError::Unauthorized | ApiError::Status(403)) => Relationships::Withheld,
            Err(_) => Relationships::Failed,
        }
    }

    pub(super) async fn relationships(&self, token: &AccessToken) -> Result<Vec<Seen>, ApiError> {
        let body = self
            .get("/users/@me/relationships", token, MAX_RELATIONSHIPS_BYTES)
            .await?;
        std::str::from_utf8(&body)
            .ok()
            .and_then(parse_relationships)
            .ok_or(ApiError::Unreadable)
    }

    /// A profile picture of 64 pixels, as a PNG this app encoded and never the bytes Discord
    /// sent. Only a `200` that says `image/png`, of at most [`MAX_AVATAR_BYTES`], is read. Sends
    /// no token. [`crate::discord_picture::Cache`] keeps what this returns.
    pub async fn avatar(&self, id: FriendId, hash: &AvatarHash) -> Result<Vec<u8>, ApiError> {
        let response = self
            .http
            .get(format!(
                "{}/avatars/{}/{}.png?size=64",
                self.config.cdn,
                id.get(),
                hash.as_str()
            ))
            .timeout(AVATAR_TIMEOUT)
            .send()
            .await
            .map_err(network)?;
        if response.status().as_u16() != 200 {
            return Err(ApiError::Status(response.status().as_u16()));
        }
        let is_png = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|t| t.split(';').next())
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("image/png"));
        let too_long = response
            .content_length()
            .is_some_and(|n| n > MAX_AVATAR_BYTES as u64);
        if !is_png || too_long {
            return Err(ApiError::Unreadable);
        }
        let bytes = read(response, MAX_AVATAR_BYTES).await?;
        crate::discord_picture::reencode(&bytes).ok_or(ApiError::Unreadable)
    }

    /// Asks the pass service to vouch that the account behind `token` holds `device`'s key,
    /// which signs the request. `now_ms` is this computer's clock.
    pub async fn request_pass(
        &self,
        token: &AccessToken,
        device: &SecretKey,
        now_ms: u64,
    ) -> Result<Pass, PassRefusal> {
        let peer = PeerId(*device.public().as_bytes());
        let signature = device.sign(&request_message(&peer, now_ms)).to_bytes();
        let response = self
            .http
            .post(&self.config.pass_url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(REQUEST_TIMEOUT)
            .body(pass_request_body(token, &peer, now_ms, &signature))
            .send()
            .await
            .map_err(|_| PassRefusal::Unavailable)?;
        let status = response.status().as_u16();
        let body = read(response, MAX_PASS_ANSWER_BYTES)
            .await
            .map_err(|_| PassRefusal::Unavailable)?;
        parse_pass_answer(status, &body, now_ms)
    }
}

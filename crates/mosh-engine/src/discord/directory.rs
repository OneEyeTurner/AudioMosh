//! The calls to the friend directory, which the pass service keeps beside its passes: check in,
//! and leave. `mosh_core::directory` says what a device signs and reads a check-in's answer, and
//! `services/api/README.md` is the contract.

use std::time::Duration;

use data_encoding::HEXLOWER;
use iroh::SecretKey;
use mosh_core::directory::{
    Answer, MAX_ANSWER_BYTES, check_in_message, parse_answer, remove_message,
};
use mosh_core::discord::{AccessToken, PassRefusal, parse_pass_answer, pass_request_body};
use mosh_core::ids::PeerId;
use reqwest::header::CONTENT_TYPE;
use url::Url;

use super::api::read;
use super::{Discord, REQUEST_TIMEOUT, REVOKE_TIMEOUT};

/// Why the directory did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryError {
    /// The service would not take this Discord token.
    SignInAgain,
    /// This computer's clock is too far from the service's. No retry helps until it is set.
    ClockWrong,
    /// Asked too often, removed since this was signed, or the service or Discord is out of reach
    /// or gave nonsense. A later try may work.
    TryLater,
    /// The service refused the request itself, which is a fault in the app or the service.
    Bug,
}

/// What a refusal's status and body say to do.
fn refusal(status: u16, body: &[u8]) -> DirectoryError {
    // `removed`, which a pass request never gets. The next check-in is signed after the removal.
    if status == 409 {
        return DirectoryError::TryLater;
    }
    // Every other code means here what it means to a pass request. No time matters to a refusal.
    match parse_pass_answer(status, body, 0) {
        Err(PassRefusal::SignInAgain) => DirectoryError::SignInAgain,
        Err(PassRefusal::ClockWrong) => DirectoryError::ClockWrong,
        Err(PassRefusal::Bug) => DirectoryError::Bug,
        Err(PassRefusal::Unavailable | PassRefusal::Local) | Ok(_) => DirectoryError::TryLater,
    }
}

fn peer(device: &SecretKey) -> PeerId {
    PeerId(*device.public().as_bytes())
}

impl Discord {
    /// Files `device` in the directory under the account behind `token`, and answers with the
    /// listed devices of that account's Discord friends. `now_ms` is this computer's clock.
    pub async fn check_in(
        &self,
        token: &AccessToken,
        device: &SecretKey,
        now_ms: u64,
    ) -> Result<Answer, DirectoryError> {
        let key = peer(device);
        let signature = device
            .sign(&check_in_message(&key, now_ms, token.expose()))
            .to_bytes();
        let body = pass_request_body(token, &key, now_ms, &signature);
        let answer = self
            .post_directory("directory", body, REQUEST_TIMEOUT)
            .await?;
        std::str::from_utf8(&answer)
            .ok()
            .and_then(parse_answer)
            .ok_or(DirectoryError::TryLater)
    }

    /// Takes `device` out of the directory. It needs no token, so it works once Discord no
    /// longer takes this one's.
    pub async fn remove_device(
        &self,
        device: &SecretKey,
        now_ms: u64,
    ) -> Result<(), DirectoryError> {
        let key = peer(device);
        let signature = device.sign(&remove_message(&key, now_ms, None)).to_bytes();
        let body = format!(
            r#"{{"device_key":"{}","timestamp_ms":{now_ms},"signature":"{}"}}"#,
            HEXLOWER.encode(&key.0),
            HEXLOWER.encode(&signature),
        );
        self.remove(body).await
    }

    /// Takes every device of the account behind `token` out of the directory. `device` signs.
    pub async fn remove_account(
        &self,
        token: &AccessToken,
        device: &SecretKey,
        now_ms: u64,
    ) -> Result<(), DirectoryError> {
        let key = peer(device);
        let signature = device
            .sign(&remove_message(&key, now_ms, Some(token.expose())))
            .to_bytes();
        self.remove(pass_request_body(token, &key, now_ms, &signature))
            .await
    }

    /// A removal, which sign-out waits on, so it gets no longer than a revoke does.
    async fn remove(&self, body: String) -> Result<(), DirectoryError> {
        let answer = self
            .post_directory("directory/remove", body, REVOKE_TIMEOUT)
            .await?;
        let answer: Option<serde_json::Value> = serde_json::from_slice(&answer).ok();
        // A 200 from something in the way must not read as a removal.
        match answer.is_some_and(|a| a["ok"] == true) {
            true => Ok(()),
            false => Err(DirectoryError::TryLater),
        }
    }

    /// The body of a `200` from `route`, which is a path beside the pass request's.
    async fn post_directory(
        &self,
        route: &str,
        body: String,
        timeout: Duration,
    ) -> Result<Vec<u8>, DirectoryError> {
        let url = Url::parse(&self.config.pass_url)
            .and_then(|pass| pass.join(route))
            .map_err(|_| DirectoryError::TryLater)?;
        let response = self
            .http
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .timeout(timeout)
            .body(body)
            .send()
            .await
            .map_err(|_| DirectoryError::TryLater)?;
        let status = response.status().as_u16();
        let body = read(response, MAX_ANSWER_BYTES)
            .await
            .map_err(|_| DirectoryError::TryLater)?;
        match status {
            200 => Ok(body),
            _ => Err(refusal(status, &body)),
        }
    }
}

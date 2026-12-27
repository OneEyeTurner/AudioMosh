//! Sign in with Discord, the pure half: what the app sends Discord and the pass service, how it
//! reads their answers, what it keeps in [`FILE`], and when it asks again. Randomness and time
//! are arguments. `mosh_engine::discord` does the talking.
//!
//! Every parser here reads bytes a server or a local program sent, so each has a size limit and
//! takes only what it names. A token never shows in `Debug`.

use serde_json::{Map, Value};

mod account;
mod oauth;
mod pass_service;
mod schedule;
mod token;

#[doc(hidden)]
pub use account::fixture;
pub use account::{Account, FILE, MAX_FILE_BYTES};
pub use oauth::{
    AUTHORIZE_URL, AuthCode, CALLBACK_PATH, Callback, MAX_CODE_CHARS, MAX_REQUEST_LINE, Pkce,
    Refusal, State, authorize_url, parse_callback, redirect_uri,
};
pub use pass_service::{MAX_PASS_ANSWER_BYTES, PassRefusal, parse_pass_answer, pass_request_body};
pub use schedule::{
    FRIENDS_GAP_MS, PASS_RENEW_AHEAD_MS, TOKEN_REFRESH_AHEAD_MS, friends_due, pass_due,
    pass_in_date, retry_after_ms, token_due, wait_over,
};
pub use token::{
    AccessToken, MAX_ANSWER_BYTES, MAX_TOKEN_CHARS, Profile, RefreshToken, Scopes, Tokens,
};

/// The JSON object in `body`, unless it is over `max` bytes or is something else.
fn object(body: &[u8], max: usize) -> Option<Map<String, Value>> {
    if body.len() > max {
        return None;
    }
    match serde_json::from_slice(body).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

//! What the app sends the pass service and how it reads the answer. `services/api/README.md`
//! is the contract.

use data_encoding::HEXLOWER;
use serde_json::Value;

use super::AccessToken;
use crate::ids::PeerId;
use crate::pass::Pass;

/// The most bytes read of the service's answer. A pass answer takes about 340.
pub const MAX_PASS_ANSWER_BYTES: usize = 4096;

/// Why the app has no new pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassRefusal {
    /// This computer's clock is too far from the service's. No retry helps until it is set.
    ClockWrong,
    /// The service or Discord could not be reached or gave nonsense. A later try may work.
    Unavailable,
    /// The service would not take this Discord token.
    SignInAgain,
    /// The service refused the request itself, which is a fault in the app or the service.
    Bug,
    /// Nothing was asked: this computer could not make the request.
    Local,
}

/// The body of `POST /v1/pass`. `signature` is the device key's over
/// [`request_message`](crate::pass::request_message) of `device` and `timestamp_ms`.
///
/// Written by hand because the service takes one encoding: no `\` escape, which no
/// [`AccessToken`] needs, and a timestamp in plain digits.
pub fn pass_request_body(
    token: &AccessToken,
    device: &PeerId,
    timestamp_ms: u64,
    signature: &[u8; 64],
) -> String {
    format!(
        r#"{{"token":"{}","device_key":"{}","timestamp_ms":{timestamp_ms},"signature":"{}"}}"#,
        token.expose(),
        HEXLOWER.encode(&device.0),
        HEXLOWER.encode(signature),
    )
}

/// Reads the service's answer, received at `now_ms`. The pass is well formed and not yet over,
/// which is all this checks.
pub fn parse_pass_answer(status: u16, body: &[u8], now_ms: u64) -> Result<Pass, PassRefusal> {
    let obj = super::object(body, MAX_PASS_ANSWER_BYTES);
    let text = |key: &str| obj.as_ref()?.get(key).and_then(Value::as_str);
    if status == 200 {
        return text("pass")
            .and_then(|hex| HEXLOWER.decode(hex.as_bytes()).ok())
            .and_then(|bytes| Pass::parse(&bytes).ok())
            .filter(|pass| pass.expires_at_ms() > now_ms)
            .ok_or(PassRefusal::Unavailable);
    }
    Err(match text("error") {
        Some("stale_timestamp") => PassRefusal::ClockWrong,
        Some("discord_unavailable") => PassRefusal::Unavailable,
        Some("discord_refused_token" | "wrong_application" | "missing_scope") => {
            PassRefusal::SignInAgain
        }
        // A server fault, or the rate limit in front of the service.
        _ if status >= 500 || status == 429 => PassRefusal::Unavailable,
        Some(_) => PassRefusal::Bug,
        // Nothing the service writes: a page from something in the way.
        None => PassRefusal::Unavailable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn pass_hex() -> String {
        let pass = super::super::fixture().pass.unwrap();
        HEXLOWER.encode(&pass.to_bytes())
    }

    fn answer(status: u16, body: &str) -> Result<Pass, PassRefusal> {
        parse_pass_answer(status, body.as_bytes(), NOW)
    }

    #[test]
    fn the_request_body_is_the_one_encoding_the_service_reads() {
        let token = AccessToken::parse("tok.en-1").unwrap();
        let body = pass_request_body(&token, &PeerId([0xab; 32]), NOW, &[0x0f; 64]);
        assert_eq!(
            body,
            format!(
                r#"{{"token":"tok.en-1","device_key":"{}","timestamp_ms":1800000000000,"signature":"{}"}}"#,
                "ab".repeat(32),
                "0f".repeat(64)
            )
        );
        let longest = AccessToken::parse(&"t".repeat(512)).unwrap();
        let body = pass_request_body(&longest, &PeerId([0; 32]), u64::MAX, &[0; 64]);
        assert!(body.len() <= 2048, "the service reads at most 2048 bytes");
    }

    #[test]
    fn a_pass_reads_from_a_good_answer() {
        let body = format!(
            r#"{{"pass":"{}","expires_at_ms":1800604800000}}"#,
            pass_hex()
        );
        assert_eq!(
            answer(200, &body),
            Ok(super::super::fixture().pass.unwrap())
        );
    }

    #[test]
    fn a_good_status_with_no_good_pass_is_unavailable() {
        let expired = parse_pass_answer(
            200,
            format!(r#"{{"pass":"{}"}}"#, pass_hex()).as_bytes(),
            1_800_604_800_000,
        );
        assert_eq!(expired, Err(PassRefusal::Unavailable));
        for body in [
            String::new(),
            "<html>".into(),
            "{}".into(),
            r#"{"pass":7}"#.into(),
            r#"{"pass":"00"}"#.into(),
            format!(r#"{{"pass":"{}"}}"#, "00".repeat(142)),
            format!(r#"{{"pass":"{}"}}"#, pass_hex().to_uppercase()),
            format!(
                r#"{{"pass":"{}","pad":"{}"}}"#,
                pass_hex(),
                "x".repeat(MAX_PASS_ANSWER_BYTES)
            ),
        ] {
            assert_eq!(
                answer(200, &body),
                Err(PassRefusal::Unavailable),
                "{body:.60}"
            );
        }
    }

    #[test]
    fn each_refusal_says_what_to_do() {
        use PassRefusal::*;
        let error = |code: &str| format!(r#"{{"error":"{code}"}}"#);
        for (status, code, want) in [
            (400, "stale_timestamp", ClockWrong),
            (502, "discord_unavailable", Unavailable),
            (500, "misconfigured", Unavailable),
            (503, "anything", Unavailable),
            (429, "rate_limited", Unavailable),
            (401, "discord_refused_token", SignInAgain),
            (403, "wrong_application", SignInAgain),
            (403, "missing_scope", SignInAgain),
            (400, "bad_request", Bug),
            (401, "bad_signature", Bug),
            (405, "method_not_allowed", Bug),
            (413, "body_too_large", Bug),
            (415, "unsupported_media_type", Bug),
            (404, "not_found", Bug),
        ] {
            assert_eq!(answer(status, &error(code)), Err(want), "{code}");
        }
        for (status, body) in [
            (502, "<html>"),
            (403, "<html>blocked</html>"),
            (302, ""),
            (429, ""),
        ] {
            assert_eq!(answer(status, body), Err(Unavailable), "{status}");
        }
    }
}

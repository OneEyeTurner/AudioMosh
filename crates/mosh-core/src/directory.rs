//! The friend directory, the pure half: what a device signs to check in or to leave, and how it
//! reads the answer. `docs/design/friend-directory.md` is the design and `services/api` the
//! service.
//!
//! The device key signs one of these, every integer big-endian:
//!
//! ```text
//!   check in, POST /v1/directory                  86 bytes
//!     b"audiomosh-directory-v1"                   22
//!     device public key                           32
//!     timestamp, ms since the Unix epoch, u64      8
//!     SHA-256 of the token                        32
//!
//!   leave, POST /v1/directory/remove              69 bytes, or 101 with a token
//!     b"audiomosh-directory-remove-v1"            29
//!     device public key                           32
//!     timestamp, ms since the Unix epoch, u64      8
//!     SHA-256 of the token                        32, only to remove the whole account
//! ```
//!
//! A check-in's answer names the caller's friends that have a listed device:
//!
//! ```json
//! { "expires_at_ms": 1800662400000,
//!   "friends": [ { "id": "80351110224678912", "devices": ["<64 hex>"] } ] }
//! ```
//!
//! `services/api/test/vectors/directory.json` holds the three messages and an answer for fixed
//! inputs, for the tests here and the service's to read, so the two sides cannot drift.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::friends::{self, FriendId, MAX_LISTED};
use crate::ids::PeerId;

const CHECK_IN_DOMAIN: &[u8] = b"audiomosh-directory-v1";
const REMOVE_DOMAIN: &[u8] = b"audiomosh-directory-remove-v1";

/// The most bytes read of the service's answer. [`MAX_ANSWERED`] devices, each under a friend of
/// its own with the longest id, take under 15 KiB.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// The most devices taken from one answer. The service sends no more.
pub const MAX_ANSWERED: usize = 128;

/// What the service answered a check-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// When the caller's own listing runs out, in ms since the Unix epoch.
    pub expires_at_ms: u64,
    /// The friends with a listed device, each once with at least one key and at most
    /// [`MAX_LISTED`], [`MAX_ANSWERED`] keys in all. For
    /// [`Friends::set_listed`](crate::friends::Friends::set_listed).
    pub friends: Vec<(FriendId, Vec<PeerId>)>,
}

fn message(domain: &[u8], device: &PeerId, timestamp_ms: u64, token: Option<&str>) -> Vec<u8> {
    let mut out = [domain, &device.0, &timestamp_ms.to_be_bytes()].concat();
    if let Some(token) = token {
        out.extend_from_slice(&Sha256::digest(token.as_bytes()));
    }
    out
}

/// The message a device signs with its own key to check in with `token`.
pub fn check_in_message(device: &PeerId, timestamp_ms: u64, token: &str) -> Vec<u8> {
    message(CHECK_IN_DOMAIN, device, timestamp_ms, Some(token))
}

/// The message a device signs with its own key to remove itself from the directory, or with the
/// `token` the request carries, every device of that account.
pub fn remove_message(device: &PeerId, timestamp_ms: u64, token: Option<&str>) -> Vec<u8> {
    message(REMOVE_DOMAIN, device, timestamp_ms, token)
}

/// Reads the service's answer to a check-in. None when the text is over [`MAX_ANSWER_BYTES`] or
/// is no JSON object with a number of ms in `expires_at_ms` and an array in `friends`, so that
/// nonsense does not empty the lists an earlier answer filled.
///
/// Inside `friends`, as in a friends file, what does not read is left out: an entry with no
/// readable id or no readable key, and a key that is not 64 lowercase hex characters. An id
/// counts once, and so does a key of one friend. A key past [`MAX_LISTED`] for one friend or
/// [`MAX_ANSWERED`] in all is left out too.
pub fn parse_answer(text: &str) -> Option<Answer> {
    if text.len() > MAX_ANSWER_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let expires_at_ms = value.get("expires_at_ms")?.as_u64()?;
    let mut listed: Vec<(FriendId, Vec<PeerId>)> = Vec::new();
    let mut room = MAX_ANSWERED;
    for entry in value.get("friends")?.as_array()? {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let id = entry.get("id").and_then(Value::as_str);
        let Some(id) = id.and_then(FriendId::parse) else {
            continue;
        };
        if listed.iter().any(|(seen, _)| *seen == id) {
            continue;
        }
        let keys = friends::keys(entry, "devices");
        let keys = friends::distinct(keys, MAX_LISTED.min(room), &[]);
        if !keys.is_empty() {
            room -= keys.len();
            listed.push((id, keys));
        }
    }
    Some(Answer {
        expires_at_ms,
        friends: listed,
    })
}

#[cfg(test)]
mod tests {
    use data_encoding::HEXLOWER;
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    #[derive(Deserialize)]
    struct Vectors {
        device_key: String,
        timestamp_ms: u64,
        token: String,
        check_in_message: String,
        remove_device_message: String,
        remove_account_message: String,
        answer: AnswerVector,
    }

    #[derive(Deserialize)]
    struct AnswerVector {
        body: String,
        expires_at_ms: u64,
        friends: Vec<FriendVector>,
    }

    #[derive(Deserialize)]
    struct FriendVector {
        id: String,
        devices: Vec<String>,
    }

    fn vectors() -> Vectors {
        let json = include_str!("../../../services/api/test/vectors/directory.json");
        serde_json::from_str(json).unwrap()
    }

    fn peer(hex: &str) -> PeerId {
        PeerId(HEXLOWER.decode(hex.as_bytes()).unwrap().try_into().unwrap())
    }

    fn hex_of(n: u8) -> String {
        HEXLOWER.encode(&[n; 32])
    }

    #[test]
    fn builds_the_messages_the_service_checks() {
        let v = vectors();
        let (device, at, token) = (peer(&v.device_key), v.timestamp_ms, v.token.as_str());
        for (got, want) in [
            (check_in_message(&device, at, token), v.check_in_message),
            (remove_message(&device, at, None), v.remove_device_message),
            (
                remove_message(&device, at, Some(token)),
                v.remove_account_message,
            ),
        ] {
            assert_eq!(HEXLOWER.encode(&got), want);
        }
    }

    #[test]
    fn reads_the_answer_the_service_writes() {
        let want = vectors().answer;
        let got = parse_answer(&want.body).unwrap();
        assert_eq!(got.expires_at_ms, want.expires_at_ms);
        let friends: Vec<(u64, Vec<PeerId>)> = want
            .friends
            .iter()
            .map(|f| {
                let keys = f.devices.iter().map(|k| peer(k)).collect();
                (f.id.parse().unwrap(), keys)
            })
            .collect();
        let got: Vec<_> = got
            .friends
            .into_iter()
            .map(|(id, keys)| (id.get(), keys))
            .collect();
        assert_eq!(got, friends);
    }

    #[test]
    fn an_answer_with_no_good_envelope_does_not_read() {
        for text in [
            "",
            "<html>",
            "[]",
            "{}",
            r#"{"error":"slow_down"}"#,
            r#"{"friends":[]}"#,
            r#"{"expires_at_ms":1}"#,
            r#"{"expires_at_ms":"1","friends":[]}"#,
            r#"{"expires_at_ms":-1,"friends":[]}"#,
            r#"{"expires_at_ms":1.5,"friends":[]}"#,
            r#"{"expires_at_ms":1,"friends":{}}"#,
        ] {
            assert_eq!(parse_answer(text), None, "{text}");
        }
        let body = |pad: usize| {
            let pad = " ".repeat(pad);
            format!(r#"{{"expires_at_ms":{NOW},"friends":[]{pad}}}"#)
        };
        let fill = MAX_ANSWER_BYTES - body(0).len();
        assert!(parse_answer(&body(fill)).is_some());
        assert_eq!(parse_answer(&body(fill + 1)), None);
    }

    #[test]
    fn a_bad_entry_of_an_answer_costs_only_itself() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(hex_of);
        let upper = "0A".repeat(32);
        let text = json!({ "expires_at_ms": NOW, "later": true, "friends": [
            7, null, {}, { "id": 5, "devices": [a] }, { "id": "0", "devices": [a] },
            { "id": "1" }, { "id": "2", "devices": "none" }, { "id": "3", "devices": [] },
            { "id": "4", "devices": ["zz", upper, 4, &a[2..], format!("{a}00")] },
            { "id": "5", "devices": [a, a, "zz", b, c, d, e], "extra": 1 },
            { "id": "5", "devices": [e] },
            { "id": "3", "devices": [a] },
        ]})
        .to_string();
        let got = parse_answer(&text).unwrap();
        let friends: Vec<_> = got
            .friends
            .iter()
            .map(|(id, keys)| (id.get(), keys.clone()))
            .collect();
        let key = |n| PeerId([n; 32]);
        assert_eq!(
            friends,
            [(5, vec![key(1), key(2), key(3), key(4)]), (3, vec![key(1)])]
        );
    }

    #[test]
    fn an_answer_gives_at_most_the_devices_the_service_sends() {
        let entries = |count: usize, devices: u8| {
            let friends: Vec<Value> = (0..count)
                .map(|i| {
                    let keys: Vec<String> = (0..devices).map(hex_of).collect();
                    json!({ "id": (u64::MAX - i as u64).to_string(), "devices": keys })
                })
                .collect();
            json!({ "expires_at_ms": u64::MAX, "friends": friends }).to_string()
        };
        let largest = entries(MAX_ANSWERED, 1);
        assert!(largest.len() < 15 * 1024, "{}", largest.len());
        assert_eq!(parse_answer(&largest).unwrap().friends.len(), MAX_ANSWERED);

        let devices = |answer: Answer| -> Vec<usize> {
            answer.friends.iter().map(|(_, keys)| keys.len()).collect()
        };
        let got = devices(parse_answer(&entries(MAX_ANSWERED + 1, 1)).unwrap());
        assert_eq!(got.len(), MAX_ANSWERED);
        // 42 friends of 3 keys leave room for 2 of the next friend's.
        let got = devices(parse_answer(&entries(44, 3)).unwrap());
        assert_eq!(got.iter().sum::<usize>(), MAX_ANSWERED);
        assert_eq!((got.len(), got[41], got[42]), (43, 3, 2));
    }
}

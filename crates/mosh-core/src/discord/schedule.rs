//! When to ask Discord and the pass service again. Time is an argument.

use crate::pass::Pass;

const MINUTE_MS: u64 = 60 * 1000;
const DAY_MS: u64 = 24 * 60 * MINUTE_MS;

/// An access token is refreshed in the last day of its 7.
pub const TOKEN_REFRESH_AHEAD_MS: u64 = DAY_MS;
/// A pass is renewed in the last day of its 7.
pub const PASS_RENEW_AHEAD_MS: u64 = DAY_MS;
/// The least time between two reads of the friends list.
pub const FRIENDS_GAP_MS: u64 = 5 * MINUTE_MS;
/// The longest wait between two tries of something that keeps failing.
const MAX_RETRY_MS: u64 = 60 * MINUTE_MS;

/// Whether to refresh an access token that expires at `expires_at_ms`.
pub fn token_due(expires_at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_add(TOKEN_REFRESH_AHEAD_MS) >= expires_at_ms
}

/// Whether `pass` is one that has not run out.
pub fn pass_in_date(pass: Option<&Pass>, now_ms: u64) -> bool {
    pass.is_some_and(|pass| now_ms < pass.expires_at_ms())
}

/// Whether to ask for a pass: there is none, or it is in its last day.
pub fn pass_due(pass: Option<&Pass>, now_ms: u64) -> bool {
    !pass_in_date(pass, now_ms.saturating_add(PASS_RENEW_AHEAD_MS))
}

/// Whether to read the friends list, last tried at `last_ms`. A clock that went back reads.
pub fn friends_due(last_ms: Option<u64>, now_ms: u64) -> bool {
    last_ms.is_none_or(|last| {
        now_ms
            .checked_sub(last)
            .is_none_or(|since| since >= FRIENDS_GAP_MS)
    })
}

/// Whether a wait until `after_ms` is over. No wait here is longer than an hour, so one that
/// looks longer means the clock was set back, and it is over too: the user who sets a wrong
/// clock right must not wait it out.
pub fn wait_over(after_ms: u64, now_ms: u64) -> bool {
    now_ms >= after_ms || after_ms - now_ms > MAX_RETRY_MS
}

/// How long to wait after the `failures`th failure in a row: 1 minute, then double, up to an
/// hour.
pub fn retry_after_ms(failures: u32) -> u64 {
    let doublings = failures.saturating_sub(1).min(16);
    (MINUTE_MS << doublings).min(MAX_RETRY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn a_token_is_refreshed_in_its_last_day() {
        assert!(!token_due(NOW + DAY_MS + 1, NOW));
        assert!(token_due(NOW + DAY_MS, NOW));
        assert!(token_due(NOW - 1, NOW));
        assert!(token_due(NOW, u64::MAX));
    }

    #[test]
    fn a_pass_is_renewed_when_missing_or_in_its_last_day() {
        let pass = super::super::fixture().pass.unwrap();
        let ends = pass.expires_at_ms();
        assert!(pass_due(None, NOW));
        assert!(!pass_due(Some(&pass), ends - DAY_MS - 1));
        assert!(pass_due(Some(&pass), ends - DAY_MS));
        assert!(pass_due(Some(&pass), ends + 1));
        assert!(pass_in_date(Some(&pass), ends - 1));
        assert!(!pass_in_date(Some(&pass), ends));
        assert!(!pass_in_date(None, NOW));
    }

    #[test]
    fn friends_are_read_at_most_once_in_five_minutes() {
        assert!(friends_due(None, NOW));
        assert!(!friends_due(Some(NOW), NOW));
        assert!(!friends_due(Some(NOW), NOW + FRIENDS_GAP_MS - 1));
        assert!(friends_due(Some(NOW), NOW + FRIENDS_GAP_MS));
        assert!(friends_due(Some(NOW), NOW - 1), "the clock went back");
    }

    #[test]
    fn a_wait_ends_on_time_or_when_the_clock_is_set_back() {
        assert!(!wait_over(NOW, NOW - 1));
        assert!(wait_over(NOW, NOW));
        assert!(!wait_over(NOW + MAX_RETRY_MS, NOW));
        assert!(wait_over(NOW + MAX_RETRY_MS + 1, NOW), "set back");
        assert!(wait_over(0, NOW));
    }

    #[test]
    fn retries_double_up_to_an_hour() {
        let minutes: Vec<u64> = (1..=9).map(|n| retry_after_ms(n) / MINUTE_MS).collect();
        assert_eq!(minutes, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(retry_after_ms(0), MINUTE_MS);
        assert_eq!(retry_after_ms(u32::MAX), MAX_RETRY_MS);
    }
}

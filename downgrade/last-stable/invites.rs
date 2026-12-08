// Runs inside the last stable release's invites.rs (downgrade/check.sh).
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_known_json() {
    let dir = copied("known.json");
    let devices = load_known(&dir.join("known.json"));
    let old: serde_json::Value = serde_json::from_str(&known_json(&devices)).unwrap();
    assert_kept("known.json", &old);
}

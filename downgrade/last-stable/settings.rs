// Runs inside the last stable release's settings.rs (downgrade/check.sh).
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_settings_json() {
    let dir = copied("settings.json");
    let path = dir.join("settings.json");
    let unused_alien_seed = [0; AVATAR_BYTES];
    let store = SettingsStore::load(Some(path.clone()), 1_800_000_000, unused_alien_seed);
    assert_eq!(store.take_notice(), None, "it reported the file as corrupt");
    assert!(path.exists(), "it set the file aside");
    assert_kept("settings.json", &serde_json::to_value(store.get()).unwrap());
}

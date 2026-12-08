// Runs inside the last stable release's tools/mod.rs (downgrade/check.sh). A manifest it cannot
// read counts as nothing installed.
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_tools_json() {
    let dir = copied(MANIFEST);
    assert_kept(MANIFEST, &serde_json::to_value(read_manifest(&dir)).unwrap());
}

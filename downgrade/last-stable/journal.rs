// Runs inside the last stable release's handoff/journal.rs (downgrade/check.sh). A journal it
// cannot read is set aside, and the mutes in it stay on.
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_handoff_json() {
    let dir = copied("handoff.json");
    let path = dir.join("handoff.json");
    let journal = Journal::open(&path);
    assert!(path.exists(), "it set the journal aside");
    let file = File {
        version: VERSION,
        mutes: journal.leftovers().into_iter().map(|(id, muted)| Entry { id, muted }).collect(),
    };
    assert_kept("handoff.json", &serde_json::to_value(file).unwrap());
}

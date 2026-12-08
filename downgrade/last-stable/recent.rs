// Runs inside the last stable release's recent.rs (downgrade/check.sh).
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

/// When the fixtures were written: recent.rs's tests' NOW.
const NOW: u64 = 1_800_000_000_000;

#[test]
fn last_stable_reads_rooms_json_and_resume_json() {
    let dir = copied("rooms.json");
    std::fs::copy(fixture("resume.json"), dir.join("resume.json")).unwrap();
    let recent = Recent::open(Some(dir.join("rooms.json")), Some(dir.join("resume.json")), NOW);
    assert_kept("rooms.json", &serde_json::to_value(recent.list(NOW)).unwrap());
    let resume = recent.take_resume(NOW).expect("it dropped resume.json");
    assert_kept("resume.json", &serde_json::to_value(resume).unwrap());
}

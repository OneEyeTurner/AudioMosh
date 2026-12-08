// Runs inside the last stable release's library.rs (downgrade/check.sh).
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_library_json() {
    let dir = copied(FILE);
    let path = dir.join(FILE);
    let library = Library::open(Some(path.clone()), Some(dir.join(DIR)), 1_800_000_000, true, || {});
    assert_eq!(library.take_notice(), None, "it kept the index aside");
    assert!(path.exists(), "it moved the index aside");
    let old = encode(&library.0.lock().entries).unwrap();
    assert_kept(FILE, &serde_json::from_slice(&old).unwrap());
}

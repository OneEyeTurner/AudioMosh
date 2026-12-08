// Runs inside the last stable release's net.rs (downgrade/check.sh). A key it cannot read stops
// the app, and replacing it would give this device a new identity.

#[test]
fn last_stable_reads_identity_key() {
    let fixture = std::path::Path::new(env!("MOSH_DOWNGRADE_DIR")).join("fixtures/identity.key");
    let dir = std::env::temp_dir().join(format!("mosh-downgrade-identity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("identity.key");
    std::fs::copy(&fixture, &path).unwrap();
    let key = super::load_or_create_identity(&path).expect("it cannot read identity.key");
    assert_eq!(key.to_bytes().as_slice(), std::fs::read(&fixture).unwrap().as_slice());
}

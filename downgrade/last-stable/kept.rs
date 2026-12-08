// Shared by the modules beside it, with include!. They run inside the last stable release's own
// code: downgrade/check.sh adds each one to the loader it tests.

#[allow(dead_code)]
/// A fixture's path. check.sh sets MOSH_DOWNGRADE_DIR to the `downgrade` folder of the build
/// under test.
fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("MOSH_DOWNGRADE_DIR")).join("fixtures").join(name)
}

#[allow(dead_code)]
/// A folder of the test's own, with the fixture `name` copied in, because loaders move or delete
/// what they read.
fn copied(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mosh-downgrade-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(fixture(name), dir.join(name)).unwrap();
    dir
}

/// Fails unless `old`, what the last stable release writes back for what it read, keeps the
/// fixture `name`: each value it writes is the fixture's, in the same place. Fields only the
/// fixture has are the newer build's additions, which the old release may ignore.
fn assert_kept(name: &str, old: &serde_json::Value) {
    fn walk(old: &serde_json::Value, new: &serde_json::Value, at: &str) -> Result<(), String> {
        use serde_json::Value;
        match (old, new) {
            (Value::Object(o), Value::Object(n)) => o.iter().try_for_each(|(k, v)| match n.get(k) {
                Some(nv) => walk(v, nv, &format!("{at}.{k}")),
                None => Err(format!("{at}.{k}: the old release writes {v}, the file has no such field")),
            }),
            (Value::Array(o), Value::Array(n)) if o.len() == n.len() => o
                .iter()
                .zip(n)
                .enumerate()
                .try_for_each(|(i, (ov, nv))| walk(ov, nv, &format!("{at}[{i}]"))),
            _ if old == new => Ok(()),
            _ => Err(format!("{at}: the old release read {old}, the file says {new}")),
        }
    }
    let new: serde_json::Value = serde_json::from_slice(&std::fs::read(fixture(name)).unwrap()).unwrap();
    if let Err(e) = walk(old, &new, "") {
        panic!("the last stable release loses part of {name}: {e}");
    }
}

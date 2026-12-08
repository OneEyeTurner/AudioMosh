//! Test-only: the files this crate writes for the app, kept in `downgrade/fixtures`.

use std::path::Path;

/// Checks `bytes`, a file this build writes, against `downgrade/fixtures/<name>`, which
/// `downgrade/check.sh` loads with the last stable release's own code. A dev build may go back to
/// stable, so whatever it writes must load there (ARCHITECTURE.md, Persisted files).
/// `MOSH_WRITE_FIXTURES=1` writes the fixture instead; run `downgrade/check.sh` after. It only
/// replaces one that exists: the last stable release reads a file only under the name it knows.
pub fn fixture(name: &str, bytes: &[u8]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../downgrade/fixtures")
        .join(name);
    if std::env::var_os("MOSH_WRITE_FIXTURES").is_some_and(|v| v == "1") {
        assert!(
            path.is_file(),
            "no downgrade/fixtures/{name}. The last stable release reads a file only under the \
             name it knows, so persisted files keep their names. A file it never read needs no \
             fixture."
        );
        std::fs::write(&path, bytes).unwrap();
        return;
    }
    let want = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}. A file keeps its name. A file the last stable release reads for the \
                 first time gets an empty fixture by hand, then MOSH_WRITE_FIXTURES=1 fills it.",
            path.display()
        )
    });
    assert!(
        bytes == want.as_slice(),
        "this build writes {name} unlike downgrade/fixtures/{name}. Persisted formats only add \
         fields. Write it again with MOSH_WRITE_FIXTURES=1, then run downgrade/check.sh."
    );
}

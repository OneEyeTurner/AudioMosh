//! Where the app keeps its files, and how it writes them.

use std::path::{Path, PathBuf};

/// The identity key `MOSH_IDENTITY` names, if set. The override works in every build, so two
/// instances can run on one machine: iroh refuses to connect an endpoint to itself.
pub fn identity_override() -> Option<PathBuf> {
    std::env::var_os("MOSH_IDENTITY")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// Whether this instance may delete files of the app's folders that its own index does not name.
/// A debug build without `MOSH_IDENTITY` shares the release app's folders but not its
/// single-instance lock, so a file the other instance is writing may not be in this index yet.
pub fn owns_app_folders() -> bool {
    !cfg!(debug_assertions) || identity_override().is_some()
}

/// `<MOSH_IDENTITY>.<name>` beside an overridden identity key, so two instances on one machine
/// keep their own files, else `<name>` in `folder`, one of the app's folders.
pub fn beside_identity<E>(folder: Result<PathBuf, E>, name: &str) -> Option<PathBuf> {
    match identity_override() {
        Some(key) => {
            let mut p = key.into_os_string();
            p.push(format!(".{name}"));
            Some(p.into())
        }
        None => folder.ok().map(|d| d.join(name)),
    }
}

/// Writes `bytes` through a temporary file, flushed to disk, and a rename, so a crash or a power
/// loss leaves the old file or the new one. The temporary name carries the process id, so two
/// instances never write the same one. Two writers in one process must take turns. On unix only
/// its user may read the file: a favorite's link can carry a token in its query, and the other
/// files name rooms and devices.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write(path, bytes, false)
}

/// [`write_atomic`] in a folder only the user may open: on unix a missing folder is made 0700,
/// for the library, whose folder beside the index holds the saved downloads.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write(path, bytes, true)
}

fn write(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        if private {
            mosh_engine::fetch::make_private_dir(dir)?;
        } else {
            std::fs::create_dir_all(dir)?;
        }
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Checks `bytes`, a file this build writes, against `downgrade/fixtures/<name>`, which
/// `downgrade/check.sh` loads with the last stable release's own code. A dev build may go back to
/// stable, so whatever it writes must load there (ARCHITECTURE.md, Persisted files).
/// `MOSH_WRITE_FIXTURES=1` writes the fixture instead; run `downgrade/check.sh` after. It only
/// replaces one that exists: the last stable release reads a file only under the name it knows.
#[cfg(test)]
pub fn downgrade_fixture(name: &str, bytes: &[u8]) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("mosh-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub").join("x.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["x.json"]);
        // A write that cannot rename over a folder fails and cleans up after itself.
        std::fs::create_dir(dir.join("sub").join("d")).unwrap();
        std::fs::write(dir.join("sub").join("d").join("keep"), b"").unwrap();
        assert!(write_atomic(&dir.join("sub").join("d"), b"x").is_err());
        let left = std::fs::read_dir(dir.join("sub")).unwrap().count();
        assert_eq!(left, 2, "x.json and d, no temporary file");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

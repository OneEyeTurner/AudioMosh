//! Installs and updates from a folder that stands in for GitHub. No network.

use std::io::Write;

use super::release::{DAY_MS, HOUR_MS, WEEK_MS, platform};
use super::*;

/// The file whose digest every yt-dlp line of `testdata/SHA2-256SUMS` lists. GnuPG signed that
/// list with `testdata/test.key`, whose private half was not kept. The file runs the script
/// `MOSH_FAKE_YTDLP` names in its place, so a test gives it answers without a new signature.
const FAKE_YTDLP: &[u8] = include_bytes!("testdata/yt-dlp");
const SUMS: &[u8] = include_bytes!("testdata/SHA2-256SUMS");
const SUMS_SIG: &[u8] = include_bytes!("testdata/SHA2-256SUMS.sig");
const TEST_KEY: &str = include_str!("testdata/test.key");
const T0: u64 = 1_800_000_000_000;

fn linux() -> Platform {
    platform("linux", "x86_64", "gnu").unwrap()
}

fn sha(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

/// Bytes that do not compress, so the zip is as large as the program and downloads in many
/// chunks.
fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn zip_of(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut out);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    z.start_file(name, opts).unwrap();
    z.write_all(data).unwrap();
    z.finish().unwrap();
    out.into_inner()
}

/// A stand-in for both GitHub release pages.
struct Releases {
    root: tempfile::TempDir,
    p: Platform,
}

impl Releases {
    fn new(p: Platform) -> Releases {
        let r = Releases {
            root: tempfile::tempdir().unwrap(),
            p,
        };
        std::fs::create_dir(r.root.path().join("yt-dlp")).unwrap();
        std::fs::create_dir(r.root.path().join("deno")).unwrap();
        std::fs::write(r.root.path().join("trusted.key"), TEST_KEY).unwrap();
        r.ytdlp("2026.12.06", FAKE_YTDLP);
        r.deno("v2.9.8", b"fake deno 2.9.8");
        r
    }

    fn source(&self) -> Source {
        Source::Dir(self.root.path().to_owned())
    }

    fn put(&self, repo: &str, file: impl AsRef<str>, data: impl AsRef<[u8]>) {
        std::fs::write(self.root.path().join(repo).join(file.as_ref()), data).unwrap();
    }

    fn ytdlp(&self, tag: &str, build: &[u8]) {
        self.put("yt-dlp", "latest", tag);
        self.put("yt-dlp", "SHA2-256SUMS", SUMS);
        self.put("yt-dlp", "SHA2-256SUMS.sig", SUMS_SIG);
        self.put("yt-dlp", self.p.ytdlp, build);
    }

    fn deno(&self, tag: &str, program: &[u8]) {
        let zip = zip_of(self.p.deno_file(), program);
        self.put("deno", "latest", tag);
        self.put(
            "deno",
            self.p.deno_zip_sum(),
            format!("{}  {}\n", sha(&zip), self.p.deno_zip()),
        );
        self.put(
            "deno",
            self.p.deno_sum(),
            format!("{}  {}\n", sha(program), self.p.deno_file()),
        );
        self.put("deno", self.p.deno_zip(), zip);
    }

    fn tools(&self, dir: &Path) -> Tools {
        Tools::for_platform(dir.to_owned(), self.source(), Some(self.p))
    }
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(TEMP_PREFIX))
                .collect()
        })
        .unwrap_or_default()
}

fn versions(y: &str, d: &str) -> Option<Versions> {
    Some(Versions {
        ytdlp: y.into(),
        deno: d.into(),
    })
}

#[tokio::test]
async fn install_puts_both_checked_programs_in_place() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("tools");
    let tools = rel.tools(&dir);
    assert_eq!(
        tools.status(),
        Status {
            supported: true,
            installed: None,
            checked_ms: None
        }
    );
    assert!(tools.program().await.is_none());
    let mut steps = Vec::new();
    let v = tools
        .install(T0, |p| {
            if steps.last() != Some(&p.step) {
                steps.push(p.step);
            }
        })
        .await
        .unwrap();
    assert_eq!(Some(v), versions("2026.12.06", "v2.9.8"));
    assert_eq!(steps, [Step::YtDlp, Step::Deno, Step::Install]);
    assert_eq!(std::fs::read(dir.join("yt-dlp")).unwrap(), FAKE_YTDLP);
    assert_eq!(std::fs::read(dir.join("deno")).unwrap(), b"fake deno 2.9.8");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in ["yt-dlp", "deno"] {
            let mode = std::fs::metadata(dir.join(f)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755, "{f}");
        }
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert!(leftovers(&dir).is_empty());
    let status = tools.status();
    assert_eq!(status.installed, versions("2026.12.06", "v2.9.8"));
    assert_eq!(status.checked_ms, Some(T0));
    let m = tools.program().await.unwrap();
    assert_eq!((m.ytdlp, m.deno), (dir.join("yt-dlp"), dir.join("deno")));
    // A new instance reads the same from the manifest.
    let again = rel.tools(&dir);
    assert_eq!(again.status(), status);
    let manifest = read_manifest(&dir);
    assert_eq!(manifest.ytdlp.unwrap().sha256, sha(FAKE_YTDLP));
    assert_eq!(manifest.ytdlp_due, Some(T0 + DAY_MS));
    assert_eq!(manifest.deno_due, Some(T0 + WEEK_MS));
}

#[tokio::test]
async fn windows_programs_get_exe_names() {
    let rel = Releases::new(platform("windows", "x86_64", "msvc").unwrap());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    assert_eq!(
        std::fs::read(home.path().join("yt-dlp.exe")).unwrap(),
        FAKE_YTDLP
    );
    assert!(home.path().join("deno.exe").is_file());
}

/// Runs an install that must fail, and checks that it left no program and no temporary file.
async fn refused(rel: &Releases) -> ToolsError {
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    let e = tools.install(T0, |_| {}).await.unwrap_err();
    for f in ["yt-dlp", "deno", MANIFEST] {
        assert!(!home.path().join(f).exists(), "{f} after {e}");
    }
    assert!(leftovers(home.path()).is_empty(), "{e}");
    assert_eq!(tools.status().installed, None);
    e
}

#[tokio::test]
async fn a_checksum_mismatch_installs_nothing() {
    let rel = Releases::new(linux());
    rel.put("yt-dlp", rel.p.ytdlp, b"#!/bin/sh\necho evil\n");
    assert!(matches!(
        refused(&rel).await,
        ToolsError::Mismatch("yt-dlp")
    ));

    let rel = Releases::new(linux());
    rel.put("deno", rel.p.deno_zip(), zip_of("deno", b"evil"));
    assert!(matches!(refused(&rel).await, ToolsError::Mismatch("Deno")));

    // The zip matches its checksum, the program in it does not match its own.
    let rel = Releases::new(linux());
    rel.put(
        "deno",
        rel.p.deno_sum(),
        format!("{}  deno\n", sha(b"other")),
    );
    assert!(matches!(refused(&rel).await, ToolsError::Mismatch("Deno")));

    let rel = Releases::new(linux());
    rel.put(
        "deno",
        rel.p.deno_zip_sum(),
        format!("{}  deno-other.zip\n", sha(b"x")),
    );
    assert!(matches!(
        refused(&rel).await,
        ToolsError::Release("Deno", _)
    ));

    let rel = Releases::new(linux());
    let zip = zip_of("bin/deno", b"fake deno 2.9.8");
    rel.put(
        "deno",
        rel.p.deno_zip_sum(),
        format!("{}  {}\n", sha(&zip), rel.p.deno_zip()),
    );
    rel.put("deno", rel.p.deno_zip(), zip);
    assert!(
        matches!(refused(&rel).await, ToolsError::Release("Deno", _)),
        "no program at the top"
    );

    // A list that does not name this platform's build.
    let rel = Releases::new(platform("linux", "aarch64", "gnu").unwrap());
    let sums = String::from_utf8(SUMS.to_vec()).unwrap();
    assert!(
        sums.contains("yt-dlp_linux_aarch64"),
        "the fixture lists it"
    );
    rel.put(
        "yt-dlp",
        "SHA2-256SUMS",
        sums.replace("yt-dlp_linux_aarch64", "yt-dlp_linux_aarch65"),
    );
    assert!(
        matches!(refused(&rel).await, ToolsError::Signature),
        "the list is signed as is"
    );
}

#[tokio::test]
async fn checksums_must_carry_the_trusted_signature() {
    let rel = Releases::new(linux());
    std::fs::write(rel.root.path().join("trusted.key"), pgp::YTDLP_KEY).unwrap();
    assert!(
        matches!(refused(&rel).await, ToolsError::Signature),
        "signed by another key"
    );

    let rel = Releases::new(linux());
    let mut sums = SUMS.to_vec();
    sums.extend_from_slice(
        b"0000000000000000000000000000000000000000000000000000000000000000  extra\n",
    );
    rel.put("yt-dlp", "SHA2-256SUMS", sums);
    assert!(
        matches!(refused(&rel).await, ToolsError::Signature),
        "a line added"
    );

    let rel = Releases::new(linux());
    std::fs::remove_file(rel.root.path().join("yt-dlp/SHA2-256SUMS.sig")).unwrap();
    assert!(
        matches!(refused(&rel).await, ToolsError::Status(404, _)),
        "unsigned"
    );
}

#[tokio::test]
async fn a_release_without_the_program_checksum_still_checks_the_zip() {
    let rel = Releases::new(linux());
    std::fs::remove_file(rel.root.path().join("deno").join(rel.p.deno_sum())).unwrap();
    let home = tempfile::tempdir().unwrap();
    let v = rel.tools(home.path()).install(T0, |_| {}).await.unwrap();
    assert_eq!(v.deno, "v2.9.8");
}

#[tokio::test]
async fn an_oversized_download_is_refused() {
    let rel = Releases::new(linux());
    rel.put(
        "yt-dlp",
        "SHA2-256SUMS.sig",
        vec![0u8; pgp::MAX_SIG as usize + 1],
    );
    assert!(matches!(refused(&rel).await, ToolsError::TooLarge(_)));
}

#[tokio::test]
async fn a_cancelled_install_leaves_nothing() {
    let rel = Releases::new(linux());
    rel.deno("v2.9.8", &noise(4 << 20, 7));
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let install = tools.install(T0, move |p| {
        if p.step == Step::Deno && p.bytes > 0 {
            tx.take().map(|t| t.send(()));
        }
    });
    tokio::select! {
        r = install => panic!("the install ended first: {r:?}"),
        _ = rx => {}
    }
    for f in ["yt-dlp", "deno", MANIFEST] {
        assert!(!home.path().join(f).exists(), "{f}");
    }
    assert!(
        leftovers(home.path()).is_empty(),
        "{:?}",
        leftovers(home.path())
    );
    assert_eq!(tools.status().installed, None);
}

#[tokio::test]
async fn cancel_stops_an_install_until_files_move_and_not_after() {
    let rel = Releases::new(linux());
    rel.deno("v2.9.8", &noise(4 << 20, 7));
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    // Cancelled while Deno downloads: nothing stays.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let r = tools
        .install_until(
            T0,
            move |p| {
                if p.step == Step::Deno && p.bytes > 0 {
                    tx.take().map(|t| t.send(()));
                }
            },
            async {
                let _ = rx.await;
            },
        )
        .await;
    assert!(matches!(r, Err(ToolsError::Cancelled)), "{r:?}");
    for f in ["yt-dlp", "deno", MANIFEST] {
        assert!(!home.path().join(f).exists(), "{f}");
    }
    assert!(leftovers(home.path()).is_empty());
    // Once files start to move, a cancel is too late: the install finishes and says so, so the
    // caller never believes it stopped.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (mut tx, mut installs) = (Some(tx), 0);
    let v = tools
        .install_until(
            T0,
            move |p| {
                // The first Install step unpacks Deno, the second moves the files.
                installs += u32::from(p.step == Step::Install);
                if installs == 2 {
                    tx.take().map(|t| t.send(()));
                }
            },
            async {
                let _ = rx.await;
            },
        )
        .await
        .unwrap();
    assert_eq!(Some(v), versions("2026.12.06", "v2.9.8"));
    assert_eq!(tools.status().installed, versions("2026.12.06", "v2.9.8"));
}

#[tokio::test]
async fn a_failed_swap_keeps_the_copy_and_tries_again_within_the_hour() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    rel.ytdlp("2026.12.07", FAKE_YTDLP);
    let p = tools.platform.unwrap();
    let staged = tools
        .stage_ytdlp(p, "2026.12.07", &mut |_: Progress| {})
        .await
        .unwrap();
    // Something holds the old program's name, as a scanner or a dying yt-dlp.exe can on
    // Windows. A folder in its place stands in for it on every system.
    let at = home.path().join("yt-dlp");
    std::fs::remove_file(&at).unwrap();
    std::fs::create_dir(&at).unwrap();
    std::fs::write(at.join("busy"), b"").unwrap();
    let now = T0 + DAY_MS;
    let staged = vec![(Repo::YtDlp, staged, "2026.12.07".to_owned())];
    let (written, error) = tools.commit(staged, tools.manifest(), now).await;
    assert!(error.is_some());
    assert_eq!(written.ytdlp.as_ref().unwrap().version, "2026.12.06");
    assert_eq!(written.ytdlp_due, Some(now + HOUR_MS));
    assert_eq!(tools.manifest(), written);
    assert_eq!(read_manifest(home.path()), written);
    assert!(leftovers(home.path()).is_empty());
}

#[tokio::test]
async fn an_update_whose_ytdlp_cannot_move_still_moves_deno() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    rel.ytdlp("2026.12.07", FAKE_YTDLP);
    rel.deno("v2.9.9", b"fake deno 2.9.9");
    // Once both are checked, something takes yt-dlp's name, as a locked yt-dlp.exe would.
    let at = home.path().join("yt-dlp");
    let mut taken = false;
    let now = T0 + WEEK_MS;
    let r = tools
        .update(now, true, move |p| {
            if p.step == Step::Install && !taken {
                taken = true;
                std::fs::remove_file(&at).unwrap();
                std::fs::create_dir(&at).unwrap();
                std::fs::write(at.join("busy"), b"").unwrap();
            }
        })
        .await
        .unwrap();
    assert!(matches!(r.ytdlp, Outcome::Failed(_)), "{r:?}");
    assert_eq!(
        r.deno,
        Outcome::Updated {
            from: "v2.9.8".into(),
            to: "v2.9.9".into()
        }
    );
    let m = read_manifest(home.path());
    assert_eq!(m.ytdlp.as_ref().unwrap().version, "2026.12.06");
    assert_eq!(m.ytdlp_due, Some(now + HOUR_MS));
    assert_eq!(m.deno.as_ref().unwrap().version, "v2.9.9");
    assert_eq!(m.deno_due, Some(now + WEEK_MS));
    assert_eq!(
        std::fs::read(home.path().join("deno")).unwrap(),
        b"fake deno 2.9.9"
    );
    assert_eq!(tools.manifest(), m);
    assert!(leftovers(home.path()).is_empty());
}

#[tokio::test]
async fn a_caller_that_stops_waiting_mid_swap_still_sees_the_programs() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    let p = tools.platform.unwrap();
    tools.prepare_dir().await.unwrap();
    let ytdlp = tools
        .stage_ytdlp(p, "2026.12.06", &mut |_: Progress| {})
        .await
        .unwrap();
    let deno = tools
        .stage_deno(p, "v2.9.8", &mut |_: Progress| {})
        .await
        .unwrap();
    let staged = vec![
        (Repo::YtDlp, ytdlp, "2026.12.06".to_owned()),
        (Repo::Deno, deno, "v2.9.8".to_owned()),
    ];
    // One poll starts the swap on a blocking thread, then the caller goes away.
    let swap = tools.commit(staged, Manifest::default(), T0);
    let _ = tokio::time::timeout(Duration::ZERO, swap).await;
    // The swap holds the files until it has recorded what moved.
    drop(tools.files.write().await);
    assert_eq!(tools.status().installed, versions("2026.12.06", "v2.9.8"));
    assert_eq!(read_manifest(home.path()), tools.manifest());
}

#[tokio::test]
async fn a_check_that_finds_nothing_new_does_not_wait_for_a_fetch() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    let fetch = tools.program().await.unwrap();
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        tools.update(T0 + WEEK_MS, true, |_| {}),
    )
    .await
    .expect("the check waited for the fetch")
    .unwrap();
    assert!(
        matches!(
            (&r.ytdlp, &r.deno),
            (Outcome::Current(_), Outcome::Current(_))
        ),
        "{r:?}"
    );
    assert_eq!(read_manifest(home.path()).deno_due, Some(T0 + 2 * WEEK_MS));
    assert_eq!(tools.manifest().deno_due, Some(T0 + 2 * WEEK_MS));
    drop(fetch);
}

#[tokio::test]
async fn updates_run_once_a_day_for_ytdlp_and_once_a_week_for_deno() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    rel.ytdlp("2026.12.07", FAKE_YTDLP);
    rel.deno("v2.9.9", b"fake deno 2.9.9");
    assert!(!tools.update_due(T0 + HOUR_MS));
    let r = tools.update(T0 + HOUR_MS, false, |_| {}).await.unwrap();
    assert_eq!(r, UpdateReport::skipped());

    assert!(tools.update_due(T0 + DAY_MS));
    let r = tools.update(T0 + DAY_MS, false, |_| {}).await.unwrap();
    assert_eq!(
        r,
        UpdateReport {
            ytdlp: Outcome::Updated {
                from: "2026.12.06".into(),
                to: "2026.12.07".into()
            },
            deno: Outcome::NotDue,
        }
    );
    assert_eq!(tools.status().installed, versions("2026.12.07", "v2.9.8"));
    assert_eq!(tools.status().checked_ms, Some(T0 + DAY_MS));

    let r = tools.update(T0 + WEEK_MS, false, |_| {}).await.unwrap();
    assert_eq!(r.ytdlp, Outcome::Current("2026.12.07".into()));
    assert_eq!(
        r.deno,
        Outcome::Updated {
            from: "v2.9.8".into(),
            to: "v2.9.9".into()
        }
    );
    assert_eq!(
        std::fs::read(home.path().join("deno")).unwrap(),
        b"fake deno 2.9.9"
    );
    assert!(leftovers(home.path()).is_empty());

    // An older latest release is no update.
    rel.deno("v2.9.1", b"old");
    let r = tools.update(T0 + 3 * WEEK_MS, false, |_| {}).await.unwrap();
    assert_eq!(r.deno, Outcome::Current("v2.9.9".into()));
    assert_eq!(
        std::fs::read(home.path().join("deno")).unwrap(),
        b"fake deno 2.9.9"
    );
}

#[tokio::test]
async fn a_failed_update_keeps_the_working_copy_and_retries_within_the_hour() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    rel.ytdlp("2026.12.07", b"#!/bin/sh\necho tampered\n");
    let t = T0 + DAY_MS;
    let r = tools.update(t, false, |_| {}).await.unwrap();
    assert!(
        matches!(&r.ytdlp, Outcome::Failed(e) if e.contains("checksum")),
        "{r:?}"
    );
    assert_eq!(
        std::fs::read(home.path().join("yt-dlp")).unwrap(),
        FAKE_YTDLP
    );
    assert_eq!(tools.status().installed, versions("2026.12.06", "v2.9.8"));
    assert!(leftovers(home.path()).is_empty());
    assert!(!tools.update_due(t + HOUR_MS - 1));
    assert!(tools.update_due(t + HOUR_MS));
    rel.ytdlp("2026.12.07", FAKE_YTDLP);
    let r = tools.update(t + HOUR_MS, false, |_| {}).await.unwrap();
    assert!(matches!(r.ytdlp, Outcome::Updated { .. }));
}

#[tokio::test]
async fn files_never_change_while_a_fetch_runs_them() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = Arc::new(rel.tools(home.path()));
    tools.install(T0, |_| {}).await.unwrap();
    rel.deno("v2.9.9", b"fake deno 2.9.9");

    let fetch = tools.program().await.unwrap();
    // A timed check waits for the fetch to end before it downloads anything.
    let r = tools.update(T0 + WEEK_MS, false, |_| {}).await.unwrap();
    assert_eq!(r, UpdateReport::skipped());
    // "Update now" downloads and checks, but swaps only after the fetch.
    let update = tokio::spawn({
        let tools = tools.clone();
        async move { tools.update(T0 + WEEK_MS, true, |_| {}).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!update.is_finished());
    assert_eq!(
        std::fs::read(home.path().join("deno")).unwrap(),
        b"fake deno 2.9.8"
    );
    let remove = tokio::spawn({
        let tools = tools.clone();
        async move { tools.remove().await }
    });
    drop(fetch);
    let r = update.await.unwrap().unwrap();
    assert!(matches!(r.deno, Outcome::Updated { .. }), "{r:?}");
    remove.await.unwrap().unwrap();
    assert!(!home.path().exists());
    assert_eq!(tools.status().installed, None);
}

#[tokio::test]
async fn remove_deletes_the_folder_and_update_needs_an_install() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("tools");
    let tools = rel.tools(&dir);
    assert!(matches!(
        tools.update(T0, true, |_| {}).await,
        Err(ToolsError::NotInstalled)
    ));
    tools.remove().await.unwrap();
    tools.install(T0, |_| {}).await.unwrap();
    tools.remove().await.unwrap();
    assert!(!dir.exists());
    assert_eq!(tools.status().installed, None);
    assert!(!tools.update_due(T0 + WEEK_MS), "nothing to update");
}

#[tokio::test]
async fn a_missing_program_or_a_broken_manifest_reads_as_not_installed() {
    let rel = Releases::new(linux());
    let home = tempfile::tempdir().unwrap();
    let tools = rel.tools(home.path());
    tools.install(T0, |_| {}).await.unwrap();
    std::fs::remove_file(home.path().join("deno")).unwrap();
    assert_eq!(tools.status().installed, None);
    assert!(tools.program().await.is_none());
    tools.install(T0, |_| {}).await.unwrap();
    std::fs::write(home.path().join(MANIFEST), "{not json").unwrap();
    assert_eq!(rel.tools(home.path()).status().installed, None);
}

#[test]
fn unsupported_systems_install_nothing() {
    let home = tempfile::tempdir().unwrap();
    let tools = Tools::for_platform(
        home.path().to_owned(),
        Source::GitHub { proxy: false },
        None,
    );
    assert!(!tools.status().supported);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    assert!(matches!(
        rt.block_on(tools.install(T0, |_| {})),
        Err(ToolsError::Unsupported)
    ));
}

#[test]
fn old_temporary_files_are_swept() {
    let home = tempfile::tempdir().unwrap();
    let file = |name: &str, age_s: u64| {
        let p = home.path().join(name);
        let f = std::fs::File::create(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age_s))
            .unwrap();
        p
    };
    let old = file(".download-abc", 2 * 3600);
    let fresh = file(".download-def", 60);
    let other = file("yt-dlp", 2 * 3600);
    let _ = Tools::for_platform(
        home.path().to_owned(),
        Source::GitHub { proxy: false },
        Some(linux()),
    );
    assert!(!old.exists());
    assert!(fresh.exists() && other.exists());
}

mod fetching {
    use super::*;
    use crate::fetch::ytdlp::Program;
    use crate::fetch::{FetchOptions, YtDlp};

    async fn installed() -> (Releases, tempfile::TempDir, Arc<Tools>) {
        let rel = Releases::new(release::current().unwrap_or_else(linux));
        let home = tempfile::tempdir().unwrap();
        let tools = Arc::new(rel.tools(home.path()));
        tools.install(T0, |_| {}).await.unwrap();
        (rel, home, tools)
    }

    #[tokio::test]
    async fn a_ytdlp_the_user_installed_wins_over_the_managed_one() {
        let (_rel, home, tools) = installed().await;
        let opts = FetchOptions {
            managed: Some(tools.clone()),
            ..FetchOptions::default()
        };
        let mine = PathBuf::from("/opt/mine/yt-dlp");
        let p = Program::choose_with(&opts, Some(mine.clone()))
            .await
            .unwrap();
        assert_eq!((p.path.as_path(), p.deno()), (mine.as_path(), None));
        let p = Program::choose_with(&opts, None).await.unwrap();
        let platform = tools.platform.unwrap();
        assert_eq!(p.path, home.path().join(platform.ytdlp_file()));
        assert_eq!(
            p.deno(),
            Some(home.path().join(platform.deno_file()).as_path())
        );
        // While it runs, no swap: the fetch holds the files.
        assert!(tools.files.try_write().is_err());
        drop(p);
        assert!(tools.files.try_write().is_ok());
        let none = FetchOptions::default();
        assert!(
            Program::choose_with(&none, None).await.is_none(),
            "nothing installed"
        );
        let off = FetchOptions {
            ytdlp: YtDlp::Off,
            ..opts.clone()
        };
        assert!(Program::choose_with(&off, Some(mine)).await.is_none());
    }

    /// The fake build prints a line on stdout, where yt-dlp writes the media.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_a_page_runs_the_managed_ytdlp() {
        use crate::fetch::{MediaUrl, fetch};
        let (_rel, _home, tools) = installed().await;
        let opts = FetchOptions {
            ytdlp: YtDlp::Managed,
            managed: Some(tools),
            proxy: false,
            ..FetchOptions::default()
        };
        let url = MediaUrl::parse("https://www.youtube.com/watch?v=abc").unwrap();
        let f = fetch(&url, &opts, |_| {}).await.unwrap();
        assert_eq!(
            std::fs::read(f.path()).unwrap(),
            b"fake yt-dlp for AudioMosh tests\n"
        );
    }
}

#[test]
fn the_last_stable_release_reads_the_manifest_this_build_writes() {
    let dir = tempfile::tempdir().unwrap();
    let program = |version: &str, byte: u8| Program {
        version: version.into(),
        sha256: sha(&[byte]),
    };
    let m = Manifest {
        ytdlp: Some(program("2026.12.06", 1)),
        deno: Some(program("2.9.8", 2)),
        ytdlp_due: Some(1_800_000_000_000),
        deno_due: Some(1_800_000_600_000),
        checked: Some(1_799_999_000_000),
    };
    write_manifest(dir.path(), &m).unwrap();
    crate::downgrade::fixture(MANIFEST, &std::fs::read(dir.path().join(MANIFEST)).unwrap());
}

//! Installs the real yt-dlp and Deno from GitHub. Needs the internet, so it is ignored by default:
//!
//! `cargo test -p mosh-engine --test tools_live -- --ignored --nocapture`
//!
//! It plays no sound and leaves nothing behind: the folder is a temporary one.

use std::time::{SystemTime, UNIX_EPOCH};

use mosh_engine::tools::{Source, Tools};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn version_of(program: &std::path::Path) -> String {
    let out = std::process::Command::new(program)
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} --version failed",
        program.display()
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
#[ignore = "downloads about 80 MB from GitHub"]
async fn the_real_releases_download_verify_and_run() {
    let home = tempfile::tempdir().unwrap();
    let tools = Tools::open(home.path().join("tools"), Source::GitHub { proxy: true });
    assert!(tools.status().supported, "no build for this OS and CPU");
    let mut last = None;
    let v = tools
        .install(now_ms(), |p| {
            if last != Some(p.step) {
                eprintln!("{:?} {:?}", p.step, p.total);
                last = Some(p.step);
            }
        })
        .await
        .unwrap();
    eprintln!("installed yt-dlp {} and Deno {}", v.ytdlp, v.deno);
    let m = tools.program().await.unwrap();
    // yt-dlp prints its version as its tag; Deno prints `deno 2.9.8 (...)` for tag v2.9.8.
    assert_eq!(version_of(&m.ytdlp), v.ytdlp);
    let deno = version_of(&m.deno);
    assert!(
        deno.starts_with(&format!("deno {}", v.deno.trim_start_matches('v'))),
        "{deno}"
    );
    drop(m);
    let r = tools.update(now_ms(), true, |_| {}).await.unwrap();
    eprintln!("{r:?}");
    tools.remove().await.unwrap();
    assert!(!home.path().join("tools").exists());
}

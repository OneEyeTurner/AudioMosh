//! Test hooks that exist only in debug builds. P8's verification drives the real window with them.
//!
//! - `MOSH_E2E_SCRIPT=<file>`: after the page loads, run the file's JavaScript in the webview.
//! - `e2e_report(line)`: prints `E2E <line>`. The line `EXIT <code>` exits the app with that code.
//! - `MOSH_E2E_OUTPUT=wav:<path>|none`: replaces the output the UI picks (see `commands::output`).
//! - `e2e_invite_link(approval)`: the host makes an invite with no expiry and returns its ticket,
//!   for the `mosh` peer. The release UI never sees a ticket; links go to the clipboard.
//! - `MOSH_E2E_TOOLS=<dir>`: "Enable YouTube links" installs from this folder, laid out as
//!   `mosh_engine::tools::Source::Dir` describes, instead of GitHub, and fetches ignore any
//!   yt-dlp the user installed. The proof journey installs fakes this way without the network.
//!   `search_thumbnail` then reads `<dir>/thumbs/<video id>.jpg` instead of fetching the
//!   thumbnail from YouTube.
//! - `MOSH_E2E_ROLL=<n>`: every choice this member's alien makes draws `n` instead of a random
//!   value. 0 always quips and always answers, so the proof journey's bubbles come every run.
//! - `MOSH_E2E_OS=<linux|macos|windows>`: `app_info` tells the UI it runs on that OS, so a Linux
//!   run can show what macOS shows. `discord_share` still checks this machine.
//! - `app_info` reports `e2e: true` while `MOSH_E2E_SCRIPT` is set, and only then does the sky take
//!   the script's `mosh-e2e:swarm` and `mosh-e2e:move` events (journey T).

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use mosh_engine::Output;
use tauri::webview::{PageLoadEvent, PageLoadPayload};
use tauri::{AppHandle, Webview};

pub fn on_page_load(webview: &Webview, payload: &PageLoadPayload<'_>) {
    static RAN: AtomicBool = AtomicBool::new(false);
    if payload.event() != PageLoadEvent::Finished || RAN.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(path) = std::env::var_os("MOSH_E2E_SCRIPT") else {
        return;
    };
    match std::fs::read_to_string(&path) {
        Ok(js) => {
            if let Err(e) = webview.eval(js) {
                eprintln!("E2E could not run the script: {e}");
            }
        }
        Err(e) => eprintln!("E2E could not read {}: {e}", path.to_string_lossy()),
    }
}

#[tauri::command]
pub fn e2e_report(app: AppHandle, line: String) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "E2E {line}");
    let _ = out.flush();
    if let Some(code) = line.strip_prefix("EXIT ") {
        app.exit(code.trim().parse().unwrap_or(1));
    }
}

/// `MOSH_E2E_OUTPUT`, when set. Any value but `none` or `wav:<path>` is an error, so a typo never
/// plays on a real device.
pub fn output_override() -> Result<Option<Output>, String> {
    let Some(spec) = std::env::var_os("MOSH_E2E_OUTPUT") else {
        return Ok(None);
    };
    let spec = spec.to_string_lossy();
    match spec.split_once(':') {
        None if spec == "none" => Ok(Some(Output::None)),
        Some(("wav", p)) if !p.is_empty() => Ok(Some(Output::Wav(p.into()))),
        _ => Err("MOSH_E2E_OUTPUT must be none or wav:<path>".into()),
    }
}

/// A ticket for the verify run, which must hand it to its `mosh` peer: the page no longer sees
/// one. Debug builds register it, and it answers only while an e2e script runs, so a plain
/// `tauri dev` page cannot take a ticket either.
#[tauri::command]
pub async fn e2e_invite_link(
    state: tauri::State<'_, crate::commands::AppState>,
    approval: bool,
) -> Result<String, String> {
    if std::env::var_os("MOSH_E2E_SCRIPT").is_none_or(|s| s.is_empty()) {
        return Err("Only an e2e run may ask for a ticket.".into());
    }
    let session = crate::commands::current_session(&state).await?;
    let policy = mosh_core::invite::InvitePolicy {
        approval,
        ..mosh_core::invite::InvitePolicy::OPEN
    };
    let (_, ticket) = session
        .room()
        .invite(policy, None)
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(ticket.to_string())
}

/// `MOSH_E2E_TOOLS`, when set to an absolute folder.
pub fn tools_override() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("MOSH_E2E_TOOLS")?);
    if !dir.is_absolute() {
        eprintln!("E2E MOSH_E2E_TOOLS must be an absolute folder; ignoring it");
        return None;
    }
    Some(dir)
}

/// `MOSH_E2E_ROLL`, when set to a number.
pub fn roll_override() -> Option<u32> {
    std::env::var("MOSH_E2E_ROLL").ok()?.trim().parse().ok()
}

/// `MOSH_E2E_OS`, when set to an OS the app ships for.
pub fn os_override() -> Option<&'static str> {
    match std::env::var("MOSH_E2E_OS").ok()?.as_str() {
        "linux" => Some("linux"),
        "macos" => Some("macos"),
        "windows" => Some("windows"),
        _ => {
            eprintln!("E2E MOSH_E2E_OS must be linux, macos or windows; ignoring it");
            None
        }
    }
}

//! Test hooks that exist only in debug builds. P8's verification drives the real window with them.
//!
//! - `MOSH_E2E_SCRIPT=<file>`: after the page loads, run the file's JavaScript in the webview.
//! - `e2e_report(line)`: prints `E2E <line>`. The line `EXIT <code>` exits the app with that code.
//! - `MOSH_E2E_OUTPUT=wav:<path>|none`: replaces the output the UI picks (see `commands::output`).
//! - `MOSH_E2E_TOOLS=<dir>`: "Enable YouTube links" installs from this folder, laid out as
//!   `mosh_engine::tools::Source::Dir` describes, instead of GitHub, and fetches ignore any
//!   yt-dlp the user installed. The proof journey installs fakes this way without the network.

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

/// `MOSH_E2E_TOOLS`, when set to an absolute folder.
pub fn tools_override() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("MOSH_E2E_TOOLS")?);
    if !dir.is_absolute() {
        eprintln!("E2E MOSH_E2E_TOOLS must be an absolute folder; ignoring it");
        return None;
    }
    Some(dir)
}

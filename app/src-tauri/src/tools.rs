//! YouTube links: the yt-dlp and Deno that AudioMosh installs when the user clicks "Enable
//! YouTube links" (`mosh_engine::tools`), the commands for the queue panel and Settings, and the
//! update check that runs while the links are in use.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mosh_engine::fetch::{FetchOptions, YtDlp, find_ytdlp};
use mosh_engine::tools::{Outcome, Progress, Source, Step, Tools, ToolsError, UpdateReport};
use serde::Serialize;
use tauri::async_runtime::{spawn, spawn_blocking};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex, oneshot};

use crate::commands::Res;

/// The install's progress bar moves this often, not at every chunk.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

pub struct ManagedTools {
    /// None when the app has no data folder to install into.
    tools: Option<Arc<Tools>>,
    /// Which yt-dlp fetches look for: the user's own first, then AudioMosh's.
    choice: YtDlp,
    /// An install runs. Set for the whole install, so a second one never starts.
    installing: AtomicBool,
    /// Stops the install in progress.
    cancel: Mutex<Option<oneshot::Sender<()>>>,
    /// A timed update check is running.
    updating: Arc<AtomicBool>,
}

/// Beside the identity key when `MOSH_IDENTITY` names one, so two instances keep their own,
/// else under the app's local data folder, which AudioMosh and AudioMosh Dev each have.
fn dir(app: &AppHandle) -> Option<PathBuf> {
    if let Some(mut p) = std::env::var_os("MOSH_IDENTITY").filter(|p| !p.is_empty()) {
        p.push(".tools");
        return Some(p.into());
    }
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|d| d.join("tools"))
}

impl ManagedTools {
    pub fn open(app: &AppHandle) -> ManagedTools {
        let (source, choice) = source();
        let tools = dir(app).map(|d| Arc::new(Tools::open(d, source)));
        if tools.is_none() {
            eprintln!("mosh: no data folder, so YouTube links cannot be set up");
        }
        ManagedTools {
            tools,
            choice,
            installing: AtomicBool::new(false),
            cancel: Mutex::new(None),
            updating: Arc::new(AtomicBool::new(false)),
        }
    }

    /// What a link fetch uses.
    pub fn fetch_options(&self) -> FetchOptions {
        FetchOptions {
            ytdlp: self.choice.clone(),
            managed: self.tools.clone(),
            ..FetchOptions::default()
        }
    }

    fn tools(&self) -> Res<&Arc<Tools>> {
        self.tools
            .as_ref()
            .ok_or_else(|| "AudioMosh has no folder to install yt-dlp into.".into())
    }

    /// Starts a timed update check when one is due, the links use AudioMosh's copy, and no check
    /// runs yet. The engine waits while a fetch runs the programs.
    pub fn check_for_updates(&self, app: &AppHandle) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        if self.updating.swap(true, Ordering::AcqRel) {
            return;
        }
        let (choice, flag, app) = (self.choice.clone(), self.updating.clone(), app.clone());
        spawn(async move {
            let t = tools.clone();
            let due = spawn_blocking(move || {
                let mine = matches!(choice, YtDlp::Find) && find_ytdlp().is_some();
                !mine && t.update_due(now_ms())
            })
            .await
            .unwrap_or(false);
            if due {
                match tools.update(now_ms(), false, |_| {}).await {
                    Ok(r) => {
                        log(&r);
                        if changed(&r) {
                            let _ = app.emit("tools://changed", ());
                        }
                    }
                    Err(e) => eprintln!("mosh: YouTube links update: {e:?}"),
                }
            }
            flag.store(false, Ordering::Release);
        });
    }
}

/// The source of release files, and which yt-dlp fetches use. Debug builds take a folder that
/// stands in for GitHub from `MOSH_E2E_TOOLS`, and then ignore any yt-dlp the user installed, so
/// the e2e journey shows the same panel on every machine.
fn source() -> (Source, YtDlp) {
    #[cfg(debug_assertions)]
    if let Some(dir) = crate::e2e::tools_override() {
        return (Source::Dir(dir), YtDlp::Managed);
    }
    (Source::GitHub { proxy: true }, YtDlp::Find)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Deno's tags start with `v`, yt-dlp's do not. Shown without it, the two read alike.
fn shown(tag: &str) -> String {
    tag.strip_prefix('v').unwrap_or(tag).to_owned()
}

fn changed(r: &UpdateReport) -> bool {
    [&r.ytdlp, &r.deno]
        .iter()
        .any(|o| matches!(o, Outcome::Updated { .. }))
}

fn log(r: &UpdateReport) {
    for (name, o) in [("yt-dlp", &r.ytdlp), ("Deno", &r.deno)] {
        match o {
            Outcome::Updated { from, to } => eprintln!("mosh: updated {name} from {from} to {to}"),
            Outcome::Failed(e) => {
                eprintln!("mosh: {name} update failed, keeping the installed copy: {e}")
            }
            Outcome::Current(_) | Outcome::NotDue => {}
        }
    }
}

/// One sentence for "Update now", and whether it reports a failure.
pub(crate) fn update_message(r: &UpdateReport) -> (String, bool) {
    let mut parts = Vec::new();
    let mut failed = false;
    let mut current = Vec::new();
    for (name, o) in [("yt-dlp", &r.ytdlp), ("Deno", &r.deno)] {
        match o {
            Outcome::Updated { to, .. } => parts.push(format!("Updated {name} to {}.", shown(to))),
            Outcome::Failed(e) => {
                failed = true;
                let end = if e.ends_with('.') { "" } else { "." };
                parts.push(format!("{name} kept its installed version: {e}{end}"));
            }
            Outcome::Current(v) => current.push(format!("{name} {}", shown(v))),
            Outcome::NotDue => {}
        }
    }
    match current.len() {
        0 => {}
        1 => parts.push(format!("{} is the latest.", current[0])),
        _ => parts.push(format!("{} are the latest.", current.join(" and "))),
    }
    (parts.join(" "), failed)
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VersionsView {
    ytdlp: String,
    deno: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ToolsView {
    /// Links to web pages work: a yt-dlp is installed, the user's or AudioMosh's.
    ytdlp: bool,
    /// The user installed yt-dlp, which wins over AudioMosh's.
    system: bool,
    /// AudioMosh can install yt-dlp and Deno for this OS and CPU.
    supported: bool,
    /// AudioMosh's own copies, when installed.
    managed: Option<VersionsView>,
    /// The last update check that reached GitHub, Unix ms.
    checked_at: Option<u64>,
}

/// Looks at the disk, so call it off the async threads.
fn view_of(tools: Option<&Tools>, choice: &YtDlp) -> ToolsView {
    let system = matches!(choice, YtDlp::Find) && find_ytdlp().is_some();
    let status = tools.map(Tools::status);
    let managed = status.as_ref().and_then(|s| s.installed.clone());
    ToolsView {
        ytdlp: system || managed.is_some(),
        system,
        supported: status.as_ref().is_some_and(|s| s.supported),
        managed: managed.map(|v| VersionsView {
            ytdlp: v.ytdlp,
            deno: shown(&v.deno),
        }),
        checked_at: status.and_then(|s| s.checked_ms),
    }
}

async fn view(tools: &ManagedTools) -> Res<ToolsView> {
    let (t, choice) = (tools.tools.clone(), tools.choice.clone());
    spawn_blocking(move || view_of(t.as_deref(), &choice))
        .await
        .map_err(|e| e.to_string())
}

/// For Settings.
#[tauri::command]
pub async fn tools_status(tools: State<'_, ManagedTools>) -> Res<ToolsView> {
    view(&tools).await
}

/// For the queue panel's paste box: whether links to pages can be queued, looked up at each call
/// so installing yt-dlp needs no restart. The panel showing in a room counts as using YouTube
/// links, so it also starts a timed update check when one is due.
#[tauri::command]
pub async fn url_support(app: AppHandle, tools: State<'_, ManagedTools>) -> Res<ToolsView> {
    let v = view(&tools).await?;
    if v.managed.is_some() && !v.system {
        tools.check_for_updates(&app);
    }
    Ok(v)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProgressView {
    step: &'static str,
    bytes: u64,
    total: Option<u64>,
}

fn step_name(s: Step) -> &'static str {
    match s {
        Step::YtDlp => "ytdlp",
        Step::Deno => "deno",
        Step::Install => "install",
    }
}

/// Downloads, checks and installs yt-dlp and Deno, with `tools://progress` events. Returns None
/// when `cancel_tools` stopped it, which leaves nothing behind. A cancel that comes once files
/// move is too late, and the install reports that it finished.
#[tauri::command]
pub async fn install_tools(
    app: AppHandle,
    tools: State<'_, ManagedTools>,
) -> Res<Option<ToolsView>> {
    let t = tools.tools()?.clone();
    if tools.installing.swap(true, Ordering::AcqRel) {
        return Err("yt-dlp is already being installed.".into());
    }
    let _installing = Clear(&tools.installing);
    let (tx, cancelled) = oneshot::channel();
    *tools.cancel.lock().await = Some(tx);
    let mut last: Option<(Instant, Step)> = None;
    let progress = |p: Progress| {
        let now = Instant::now();
        let due = last
            .is_none_or(|(at, step)| step != p.step || now.duration_since(at) >= PROGRESS_EVERY);
        if due {
            last = Some((now, p.step));
            let _ = app.emit(
                "tools://progress",
                ProgressView {
                    step: step_name(p.step),
                    bytes: p.bytes,
                    total: p.total,
                },
            );
        }
    };
    // The sender only goes away unsent once this install is over.
    let cancel = async {
        if cancelled.await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    let result = t.install_until(now_ms(), progress, cancel).await;
    tools.cancel.lock().await.take();
    match result {
        Ok(_) => Ok(Some(view(&tools).await?)),
        Err(ToolsError::Cancelled) => Ok(None),
        Err(e) => {
            eprintln!("mosh: installing yt-dlp and Deno: {e:?}");
            Err(e.to_string())
        }
    }
}

/// Clears the flag when the install ends, however it ends.
struct Clear<'a>(&'a AtomicBool);

impl Drop for Clear<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[tauri::command]
pub async fn cancel_tools(tools: State<'_, ManagedTools>) -> Res<()> {
    if let Some(tx) = tools.cancel.lock().await.take() {
        let _ = tx.send(());
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    tools: ToolsView,
    message: String,
    failed: bool,
}

/// "Update now": checks both programs at once, whenever they were last checked. It waits for a
/// running link fetch before it swaps anything.
#[tauri::command]
pub async fn update_tools(app: AppHandle, tools: State<'_, ManagedTools>) -> Res<UpdateView> {
    let t = tools.tools()?.clone();
    let r = t
        .update(now_ms(), true, |_| {})
        .await
        .map_err(|e| e.to_string())?;
    log(&r);
    if changed(&r) {
        let _ = app.emit("tools://changed", ());
    }
    let (message, failed) = update_message(&r);
    Ok(UpdateView {
        tools: view(&tools).await?,
        message,
        failed,
    })
}

/// Deletes AudioMosh's yt-dlp and Deno, once no link fetch runs them.
#[tauri::command]
pub async fn remove_tools(tools: State<'_, ManagedTools>) -> Res<ToolsView> {
    tools.tools()?.remove().await.map_err(|e| e.to_string())?;
    view(&tools).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(ytdlp: Outcome, deno: Outcome) -> (String, bool) {
        update_message(&UpdateReport { ytdlp, deno })
    }

    #[test]
    fn update_now_says_what_happened_in_one_sentence() {
        let cur = |v: &str| Outcome::Current(v.into());
        let up = |f: &str, t: &str| Outcome::Updated {
            from: f.into(),
            to: t.into(),
        };
        assert_eq!(
            report(cur("2026.12.06"), cur("v2.9.8")),
            (
                "yt-dlp 2026.12.06 and Deno 2.9.8 are the latest.".into(),
                false
            )
        );
        assert_eq!(
            report(up("2026.12.06", "2026.12.07"), cur("v2.9.8")),
            (
                "Updated yt-dlp to 2026.12.07. Deno 2.9.8 is the latest.".into(),
                false
            )
        );
        assert_eq!(
            report(up("2026.12.06", "2026.12.07"), up("v2.9.8", "v2.9.9")),
            (
                "Updated yt-dlp to 2026.12.07. Updated Deno to 2.9.9.".into(),
                false
            )
        );
        let (text, failed) = report(
            Outcome::Failed("Couldn't reach GitHub: offline".into()),
            cur("v2.9.8"),
        );
        assert!(failed);
        assert_eq!(
            text,
            "yt-dlp kept its installed version: Couldn't reach GitHub: offline. Deno 2.9.8 is the latest."
        );
        assert_eq!(
            report(Outcome::NotDue, Outcome::NotDue),
            (String::new(), false)
        );
    }

    #[test]
    fn versions_read_alike() {
        assert_eq!(shown("v2.9.8"), "2.9.8");
        assert_eq!(shown("2026.12.06"), "2026.12.06");
    }
}

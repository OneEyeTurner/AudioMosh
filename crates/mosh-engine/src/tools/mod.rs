//! The yt-dlp and Deno that AudioMosh installs, when the user asks, for links to web pages.
//!
//! "Enable YouTube links" downloads yt-dlp's standalone build and Deno, which yt-dlp needs for
//! YouTube, from their GitHub releases into a folder of the app's own. Every file is checked
//! against the SHA-256 checksums published in the same release before it can run, and yt-dlp's
//! checksum list must carry yt-dlp's OpenPGP signature. Files download to temporary files in
//! that folder and are renamed into place only once checked, so a crash or a cancel never
//! leaves half a program. A yt-dlp the user installed wins over this one (see
//! [`crate::fetch::YtDlp`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ring::digest;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{OwnedRwLockReadGuard, RwLock};

mod download;
mod pgp;
pub mod release;

pub use download::Source;
use download::{Staged, TEMP_PREFIX, small, temp_in, to_file};
use release::{
    Platform, Repo, due, every, hex, is_newer, next_due, parse_deno_sum, parse_sha256sums,
};

/// The standalone yt-dlp is about 35 MB.
const MAX_YTDLP: u64 = 128 * 1024 * 1024;
/// Deno's zip is about 45 MB, the program in it about 130 MB.
const MAX_DENO_ZIP: u64 = 256 * 1024 * 1024;
const MAX_DENO: u64 = 512 * 1024 * 1024;
/// yt-dlp's list holds about twenty lines, Deno's one.
const MAX_SUMS: u64 = 64 * 1024;
const MANIFEST: &str = "tools.json";
/// A temporary file this old belongs to no install that is still running.
const STALE_TEMP: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Error)]
pub enum ToolsError {
    #[error("AudioMosh cannot install yt-dlp on this system. Install it yourself.")]
    Unsupported,
    #[error("Couldn't reach GitHub: {0}")]
    Network(String),
    #[error("GitHub answered {0} for {1}.")]
    Status(u16, String),
    #[error("{0} is larger than expected, so it was not installed.")]
    TooLarge(String),
    #[error("The download from GitHub took too long.")]
    Timeout,
    #[error("The latest {0} release is not as expected: {1}.")]
    Release(&'static str, String),
    #[error("{0} did not match the checksum its release publishes, so it was not installed.")]
    Mismatch(&'static str),
    #[error("yt-dlp's checksums do not carry yt-dlp's signature, so nothing was installed.")]
    Signature,
    #[error("YouTube links are not set up.")]
    NotInstalled,
    #[error("Cancelled.")]
    Cancelled,
    /// Shows the kind only: the error itself can name a path, and the UI shows no paths.
    #[error("Cannot write AudioMosh's yt-dlp folder ({}).", .0.kind())]
    Io(#[from] std::io::Error),
}

/// A program's record in the manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Program {
    version: String,
    sha256: String,
}

/// `tools.json`: what is installed and when to look for newer releases. Times are Unix ms.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Manifest {
    ytdlp: Option<Program>,
    deno: Option<Program>,
    ytdlp_due: Option<u64>,
    deno_due: Option<u64>,
    /// The last check that reached GitHub.
    checked: Option<u64>,
}

impl Manifest {
    fn program(&mut self, repo: Repo) -> &mut Option<Program> {
        match repo {
            Repo::YtDlp => &mut self.ytdlp,
            Repo::Deno => &mut self.deno,
        }
    }

    fn due_at(&mut self, repo: Repo) -> &mut Option<u64> {
        match repo {
            Repo::YtDlp => &mut self.ytdlp_due,
            Repo::Deno => &mut self.deno_due,
        }
    }
}

/// The installed versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    pub ytdlp: String,
    pub deno: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// AudioMosh can install yt-dlp and Deno for this OS and CPU.
    pub supported: bool,
    /// Both programs are in place, with their versions.
    pub installed: Option<Versions>,
    /// The last update check that reached GitHub, Unix ms.
    pub checked_ms: Option<u64>,
}

/// What an install or update is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Downloading yt-dlp.
    YtDlp,
    /// Downloading Deno.
    Deno,
    /// Checking, unpacking and moving the files into place.
    Install,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    pub bytes: u64,
    pub total: Option<u64>,
}

/// One program's update check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Its check is not due yet.
    NotDue,
    /// The installed version is the latest.
    Current(String),
    Updated {
        from: String,
        to: String,
    },
    /// The check or the update failed, and the working copy stays.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateReport {
    pub ytdlp: Outcome,
    pub deno: Outcome,
}

impl UpdateReport {
    fn skipped() -> UpdateReport {
        UpdateReport {
            ytdlp: Outcome::NotDue,
            deno: Outcome::NotDue,
        }
    }
}

/// The managed programs while a fetch runs them. Holding it keeps updates and removal from
/// touching the files.
pub struct Managed {
    pub ytdlp: PathBuf,
    pub deno: PathBuf,
    _guard: OwnedRwLockReadGuard<()>,
}

/// The managed folder.
pub struct Tools {
    dir: PathBuf,
    source: Source,
    platform: Option<Platform>,
    /// Read by each fetch that runs the managed programs and written by each swap and removal,
    /// so files never change under a running yt-dlp.
    files: Arc<RwLock<()>>,
    /// One install, update or removal at a time.
    op: tokio::sync::Mutex<()>,
    /// Shared with the blocking task that moves files, which updates it as it writes the file.
    manifest: Arc<std::sync::Mutex<Manifest>>,
}

impl std::fmt::Debug for Tools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tools")
            .field("source", &self.source)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

fn read_manifest(dir: &Path) -> Manifest {
    let Ok(bytes) = std::fs::read(dir.join(MANIFEST)) else {
        return Manifest::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Writes the manifest through a temporary file and a rename.
fn write_manifest(dir: &Path, m: &Manifest) -> std::io::Result<()> {
    use std::io::Write;
    let mut temp = temp_in(dir)?;
    temp.write_all(&serde_json::to_vec_pretty(m).map_err(std::io::Error::other)?)?;
    temp.as_file().sync_all()?;
    persist(temp, &dir.join(MANIFEST))
}

/// Renames a checked file into place. Windows refuses to replace a program that is still
/// running, as a yt-dlp that a cancel just killed can be for a moment, and an antivirus
/// scanner may hold a new file, so it tries again for about two seconds.
fn persist(mut temp: tempfile::NamedTempFile, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match temp.persist(to) {
            Ok(_) => return Ok(()),
            Err(e) if tries < 10 => {
                temp = e.file;
                tries += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(e.error),
        }
    }
}

#[cfg(unix)]
fn make_executable(f: &std::fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    f.set_permissions(std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_: &std::fs::File) -> std::io::Result<()> {
    Ok(())
}

/// The installed versions, when both programs are recorded and present.
fn versions_in(dir: &Path, p: Platform, m: &Manifest) -> Option<Versions> {
    let (y, d) = (m.ytdlp.as_ref()?, m.deno.as_ref()?);
    (is_file(&dir.join(p.ytdlp_file())) && is_file(&dir.join(p.deno_file()))).then(|| Versions {
        ytdlp: y.version.clone(),
        deno: d.version.clone(),
    })
}

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

/// Deletes temporary files that a crash or a kill left in the folder.
fn sweep(dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if !e.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        let modified = e.metadata().and_then(|m| m.modified());
        let age = modified.ok().and_then(|t| now.duration_since(t).ok());
        if age.is_some_and(|a| a > STALE_TEMP) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Unpacks the program `name` from Deno's zip into a temporary file in `dir`, hashing it.
fn unzip(zip: &std::fs::File, name: &str, dir: &Path, max: u64) -> Result<Staged, ToolsError> {
    use std::io::{Read, Write};
    let bad = |why: &str| ToolsError::Release("Deno", format!("its zip {why}"));
    let mut archive = zip::ZipArchive::new(zip).map_err(|_| bad("cannot be read"))?;
    let mut entry = archive.by_name(name).map_err(|_| bad("holds no program"))?;
    if !entry.is_file() {
        return Err(bad("holds no program"));
    }
    if entry.size() > max {
        return Err(ToolsError::TooLarge("Deno".into()));
    }
    let mut temp = temp_in(dir)?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut buf = vec![0u8; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        // The zip reader checks the entry's CRC at its end.
        let n = entry.read(&mut buf).map_err(|_| bad("is damaged"))?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > max {
            return Err(ToolsError::TooLarge("Deno".into()));
        }
        hash.update(&buf[..n]);
        temp.write_all(&buf[..n])?;
    }
    temp.as_file().sync_all()?;
    let sha256 = hash
        .finish()
        .as_ref()
        .try_into()
        .expect("SHA-256 is 32 bytes");
    Ok(Staged { file: temp, sha256 })
}

fn set(shared: &std::sync::Mutex<Manifest>, m: Manifest) {
    *shared.lock().unwrap_or_else(|e| e.into_inner()) = m;
}

/// Writes the manifest and keeps the shared copy in step, whether or not the write worked.
fn record(dir: &Path, shared: &std::sync::Mutex<Manifest>, m: &Manifest) -> Option<ToolsError> {
    let error = write_manifest(dir, m).err().map(ToolsError::from);
    set(shared, m.clone());
    error
}

fn prepare_dir(dir: &Path) -> Result<(), ToolsError> {
    let mut mkdir = std::fs::DirBuilder::new();
    mkdir.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut mkdir, 0o700);
    mkdir.create(dir)?;
    sweep(dir, SystemTime::now());
    Ok(())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolsError> + Send + 'static,
) -> Result<T, ToolsError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ToolsError::Io(std::io::Error::other(e)))?
}

impl Tools {
    /// The managed folder at `dir`, for this build's OS and CPU. Reads its manifest, so it
    /// blocks on the file system briefly.
    pub fn open(dir: PathBuf, source: Source) -> Tools {
        Tools::for_platform(dir, source, release::current())
    }

    fn for_platform(dir: PathBuf, source: Source, platform: Option<Platform>) -> Tools {
        let manifest = read_manifest(&dir);
        sweep(&dir, SystemTime::now());
        Tools {
            dir,
            source,
            platform,
            files: Arc::new(RwLock::new(())),
            op: tokio::sync::Mutex::new(()),
            manifest: Arc::new(std::sync::Mutex::new(manifest)),
        }
    }

    fn manifest(&self) -> Manifest {
        self.manifest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_manifest(&self, m: Manifest) {
        set(&self.manifest, m);
    }

    fn paths(&self, p: Platform) -> (PathBuf, PathBuf) {
        (self.dir.join(p.ytdlp_file()), self.dir.join(p.deno_file()))
    }

    fn versions(&self, m: &Manifest) -> Option<Versions> {
        versions_in(&self.dir, self.platform?, m)
    }

    /// Looks at the files, so it blocks on the file system briefly.
    pub fn status(&self) -> Status {
        let m = self.manifest();
        Status {
            supported: self.platform.is_some(),
            installed: self.versions(&m),
            checked_ms: m.checked,
        }
    }

    /// The managed programs, when both are installed. Hold the result while they run.
    pub async fn program(&self) -> Option<Managed> {
        let guard = self.files.clone().read_owned().await;
        let (ytdlp, deno) = self.paths(self.platform?);
        let m = self.manifest();
        let present = tokio::task::spawn_blocking({
            let (y, d) = (ytdlp.clone(), deno.clone());
            move || is_file(&y) && is_file(&d)
        })
        .await
        .unwrap_or(false);
        (present && m.ytdlp.is_some() && m.deno.is_some()).then_some(Managed {
            ytdlp,
            deno,
            _guard: guard,
        })
    }

    fn keys(&self) -> Result<Vec<pgp::Key>, ToolsError> {
        let armored = match &self.source {
            Source::GitHub { .. } => pgp::YTDLP_KEY.to_owned(),
            Source::Dir(d) => std::fs::read_to_string(d.join("trusted.key"))?,
        };
        pgp::parse_keys(&armored).map_err(|_| ToolsError::Signature)
    }

    async fn prepare_dir(&self) -> Result<(), ToolsError> {
        let dir = self.dir.clone();
        blocking(move || prepare_dir(&dir)).await
    }

    /// Downloads yt-dlp's build for `p` from release `tag` and checks it: the checksum list must
    /// carry yt-dlp's signature, and the build must match its line in it.
    async fn stage_ytdlp(
        &self,
        p: Platform,
        tag: &str,
        progress: &mut (impl FnMut(Progress) + Send),
    ) -> Result<Staged, ToolsError> {
        let keys = self.keys()?;
        let sums = small(&self.source, Repo::YtDlp, tag, "SHA2-256SUMS", MAX_SUMS).await?;
        let sig = small(
            &self.source,
            Repo::YtDlp,
            tag,
            "SHA2-256SUMS.sig",
            pgp::MAX_SIG,
        )
        .await?;
        pgp::verify(&keys, &sums, &sig).map_err(|_| ToolsError::Signature)?;
        let want = std::str::from_utf8(&sums)
            .ok()
            .and_then(|t| parse_sha256sums(t, p.ytdlp))
            .ok_or_else(|| ToolsError::Release("yt-dlp", format!("it lists no {}", p.ytdlp)))?;
        let mut report = |bytes, total| {
            progress(Progress {
                step: Step::YtDlp,
                bytes,
                total,
            })
        };
        let staged = to_file(
            &self.source,
            Repo::YtDlp,
            tag,
            p.ytdlp,
            MAX_YTDLP,
            &self.dir,
            &mut report,
        )
        .await?;
        if staged.sha256 != want {
            return Err(ToolsError::Mismatch("yt-dlp"));
        }
        make_executable(staged.file.as_file())?;
        Ok(staged)
    }

    /// Downloads Deno's zip for `p` from release `tag`, checks it, unpacks the program and checks
    /// that too when the release publishes its checksum.
    async fn stage_deno(
        &self,
        p: Platform,
        tag: &str,
        progress: &mut (impl FnMut(Progress) + Send),
    ) -> Result<Staged, ToolsError> {
        let src = &self.source;
        let zip_name = p.deno_zip();
        let zip_sum = small(src, Repo::Deno, tag, &p.deno_zip_sum(), MAX_SUMS).await?;
        let zip_want = parse_deno_sum(&zip_sum, &zip_name).ok_or_else(|| {
            ToolsError::Release("Deno", format!("its checksum names no {zip_name}"))
        })?;
        let program_want = match small(src, Repo::Deno, tag, &p.deno_sum(), MAX_SUMS).await {
            Ok(sum) => Some(parse_deno_sum(&sum, p.deno_file()).ok_or_else(|| {
                ToolsError::Release("Deno", format!("its checksum names no {}", p.deno_file()))
            })?),
            Err(ToolsError::Status(404, _)) => None,
            Err(e) => return Err(e),
        };
        let mut report = |bytes, total| {
            progress(Progress {
                step: Step::Deno,
                bytes,
                total,
            })
        };
        let zip = to_file(
            src,
            Repo::Deno,
            tag,
            &zip_name,
            MAX_DENO_ZIP,
            &self.dir,
            &mut report,
        )
        .await?;
        if zip.sha256 != zip_want {
            return Err(ToolsError::Mismatch("Deno"));
        }
        progress(Progress {
            step: Step::Install,
            bytes: 0,
            total: None,
        });
        let (dir, name) = (self.dir.clone(), p.deno_file());
        let program = blocking(move || unzip(zip.file.as_file(), name, &dir, MAX_DENO)).await?;
        if program_want.is_some_and(|w| w != program.sha256) {
            return Err(ToolsError::Mismatch("Deno"));
        }
        make_executable(program.file.as_file())?;
        Ok(program)
    }

    /// Moves checked files into place and records them, while no fetch runs them. Runs to its end
    /// on a blocking thread even if the caller stops waiting, and records what moved in the file
    /// and in memory there, so the manifest always matches the files. Each program moves on its
    /// own: one that cannot (a locked file on Windows) keeps its copy and is due again within the
    /// hour, and the other still moves. Returns the manifest written and the first error.
    async fn commit(
        &self,
        staged: Vec<(Repo, Staged, String)>,
        mut m: Manifest,
        now_ms: u64,
    ) -> (Manifest, Option<ToolsError>) {
        let guard = self.files.clone().write_owned().await;
        let p = self.platform.expect("staged files have a platform");
        let (dir, shared) = (self.dir.clone(), self.manifest.clone());
        let (ytdlp, deno) = self.paths(p);
        let done = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let mut error = None;
            for (repo, s, tag) in staged {
                let to = if repo == Repo::YtDlp { &ytdlp } else { &deno };
                match persist(s.file, to) {
                    Ok(()) => {
                        *m.program(repo) = Some(Program {
                            version: tag,
                            sha256: hex(&s.sha256),
                        })
                    }
                    Err(e) => {
                        *m.due_at(repo) = Some(next_due(now_ms, false, every(repo)));
                        error.get_or_insert(ToolsError::from(e));
                    }
                }
            }
            let written = record(&dir, &shared, &m);
            (m, error.or(written))
        })
        .await;
        done.unwrap_or_else(|e| {
            (
                self.manifest(),
                Some(ToolsError::Io(std::io::Error::other(e))),
            )
        })
    }

    /// Downloads, checks and installs the latest yt-dlp and Deno. Dropping the future before it
    /// moves files into place leaves the folder as it was.
    pub async fn install(
        &self,
        now_ms: u64,
        progress: impl FnMut(Progress) + Send,
    ) -> Result<Versions, ToolsError> {
        self.install_until(now_ms, progress, std::future::pending())
            .await
    }

    /// [`Tools::install`], which stops with [`ToolsError::Cancelled`] when `cancel` finishes
    /// before files start to move. From then on it finishes, so a late cancel never leaves the
    /// programs installed while the caller believes they are not.
    pub async fn install_until(
        &self,
        now_ms: u64,
        mut progress: impl FnMut(Progress) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<Versions, ToolsError> {
        let p = self.platform.ok_or(ToolsError::Unsupported)?;
        // Waiting for another operation counts as staging, so a cancel stops that wait too.
        let staging = async {
            let op = self.op.lock().await;
            self.prepare_dir().await?;
            let ytdlp_tag = download::latest_tag(&self.source, Repo::YtDlp).await?;
            let ytdlp = self.stage_ytdlp(p, &ytdlp_tag, &mut progress).await?;
            let deno_tag = download::latest_tag(&self.source, Repo::Deno).await?;
            let deno = self.stage_deno(p, &deno_tag, &mut progress).await?;
            Ok::<_, ToolsError>((op, ytdlp_tag, ytdlp, deno_tag, deno))
        };
        let (_op, ytdlp_tag, ytdlp, deno_tag, deno) = tokio::select! {
            biased;
            () = cancel => return Err(ToolsError::Cancelled),
            staged = staging => staged?,
        };
        progress(Progress {
            step: Step::Install,
            bytes: 0,
            total: None,
        });
        let mut m = self.manifest();
        for repo in [Repo::YtDlp, Repo::Deno] {
            *m.due_at(repo) = Some(next_due(now_ms, true, every(repo)));
        }
        m.checked = Some(now_ms);
        let staged = vec![
            (Repo::YtDlp, ytdlp, ytdlp_tag),
            (Repo::Deno, deno, deno_tag),
        ];
        let (m, error) = self.commit(staged, m, now_ms).await;
        if let Some(e) = error {
            return Err(e);
        }
        let (dir, platform) = (self.dir.clone(), p);
        blocking(move || Ok(versions_in(&dir, platform, &m)))
            .await?
            .ok_or(ToolsError::NotInstalled)
    }

    /// Whether yt-dlp or Deno is due for an update check.
    pub fn update_due(&self, now_ms: u64) -> bool {
        let mut m = self.manifest();
        self.versions(&m).is_some()
            && [Repo::YtDlp, Repo::Deno]
                .into_iter()
                .any(|r| due(*m.due_at(r), now_ms, every(r)))
    }

    /// Checks GitHub for newer releases, and installs them with the same checks as an install.
    /// Unless `force`d, it checks yt-dlp at most once a day and Deno once a week, and does
    /// nothing while another install, update or removal runs or a fetch runs the programs. A
    /// failure keeps the working copy and is reported in its [`Outcome`].
    pub async fn update(
        &self,
        now_ms: u64,
        force: bool,
        mut progress: impl FnMut(Progress) + Send,
    ) -> Result<UpdateReport, ToolsError> {
        let _op = if force {
            self.op.lock().await
        } else {
            match self.op.try_lock() {
                Ok(g) => g,
                Err(_) => return Ok(UpdateReport::skipped()),
            }
        };
        // A fetch holds the files: let it finish before downloading anything.
        if !force && self.files.try_write().is_err() {
            return Ok(UpdateReport::skipped());
        }
        let p = self.platform.ok_or(ToolsError::Unsupported)?;
        let mut m = self.manifest();
        let (dir, now) = (self.dir.clone(), m.clone());
        if blocking(move || Ok(versions_in(&dir, p, &now)))
            .await?
            .is_none()
        {
            return Err(ToolsError::NotInstalled);
        }
        self.prepare_dir().await?;
        let mut outcomes = Vec::new();
        let mut staged = Vec::new();
        let mut reached = false;
        for repo in [Repo::YtDlp, Repo::Deno] {
            let installed = m.program(repo).clone().unwrap_or_default().version;
            if !force && !due(*m.due_at(repo), now_ms, every(repo)) {
                outcomes.push(Outcome::NotDue);
                continue;
            }
            let checked = async {
                let tag = download::latest_tag(&self.source, repo).await?;
                if !is_newer(&tag, &installed) {
                    return Ok(None);
                }
                let s = match repo {
                    Repo::YtDlp => self.stage_ytdlp(p, &tag, &mut progress).await?,
                    Repo::Deno => self.stage_deno(p, &tag, &mut progress).await?,
                };
                Ok::<_, ToolsError>(Some((s, tag)))
            }
            .await;
            *m.due_at(repo) = Some(next_due(now_ms, checked.is_ok(), every(repo)));
            outcomes.push(match checked {
                Ok(None) => {
                    reached = true;
                    Outcome::Current(installed)
                }
                Ok(Some((s, tag))) => {
                    reached = true;
                    staged.push((repo, s, tag.clone()));
                    Outcome::Updated {
                        from: installed,
                        to: tag,
                    }
                }
                Err(e) => Outcome::Failed(e.to_string()),
            });
        }
        if reached {
            m.checked = Some(now_ms);
        }
        if staged.is_empty() {
            // Only times changed: no file moves, so no need to wait for a fetch.
            if m != self.manifest() {
                let (dir, shared) = (self.dir.clone(), self.manifest.clone());
                if let Some(e) = blocking(move || Ok(record(&dir, &shared, &m))).await? {
                    eprintln!("mosh: YouTube links: {e:?}");
                }
            }
        } else {
            progress(Progress {
                step: Step::Install,
                bytes: 0,
                total: None,
            });
            if let (mut written, Some(e)) = self.commit(staged, m, now_ms).await {
                // A program that did not move keeps its working copy.
                let mut reported = false;
                for (repo, out) in [Repo::YtDlp, Repo::Deno]
                    .into_iter()
                    .zip(outcomes.iter_mut())
                {
                    if let Outcome::Updated { to, .. } = out
                        && written.program(repo).as_ref().map(|p| &p.version) != Some(to)
                    {
                        *out = Outcome::Failed(e.to_string());
                        reported = true;
                    }
                }
                if !reported {
                    // Both moved, but the manifest could not be written.
                    eprintln!("mosh: YouTube links: {e:?}");
                }
            }
        }
        let mut outcomes = outcomes.into_iter();
        Ok(UpdateReport {
            ytdlp: outcomes.next().unwrap_or(Outcome::NotDue),
            deno: outcomes.next().unwrap_or(Outcome::NotDue),
        })
    }

    /// Deletes the managed folder, once no fetch runs the programs.
    pub async fn remove(&self) -> Result<(), ToolsError> {
        let _op = self.op.lock().await;
        let guard = self.files.clone().write_owned().await;
        let dir = self.dir.clone();
        let removed = blocking(move || {
            let _guard = guard;
            let mut tries = 0;
            loop {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => return Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                    // Windows: a yt-dlp that a cancel just killed may still hold its file.
                    Err(_) if tries < 10 => {
                        tries += 1;
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        })
        .await;
        self.set_manifest(read_manifest(&self.dir));
        removed
    }
}

#[cfg(test)]
mod tests;

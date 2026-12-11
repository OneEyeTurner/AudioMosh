//! Audio from a URL that this member pasted, fetched on this member's machine only.
//!
//! A URL never goes on the wire. The member who pastes it downloads the media to a temporary
//! file, and the queue plays that file like a local one, so no other member's machine makes a
//! request because of someone else's input. Direct links to media files are downloaded with an
//! HTTP client. Links to web pages go through `yt-dlp`: one the user installed, found on `PATH`,
//! else the copy AudioMosh installed when asked ([`crate::tools`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use mosh_core::wire::{MAX_TITLE_CHARS, clean_text};
use percent_encoding::percent_decode_str;
use thiserror::Error;
use url::Url;

use crate::tools::Tools;

mod browser;
pub(crate) mod http;
pub mod search;
mod tree;
pub(crate) mod ytdlp;

pub use browser::Browser;
pub use ytdlp::{SignInFailure, find_ytdlp};

/// Longer URLs are not links a person pastes.
pub const MAX_URL_CHARS: usize = 4096;
/// 256 MiB holds over four hours of 128 kbps audio and keeps a server from filling the disk.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// A server that has not accepted the connection by then is down for our purposes.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A download that stalls this long fails instead of holding the paste box.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// A server that trickles bytes cannot hold a download longer than this.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Path extensions downloaded directly and decoded by `symphonia`.
const DIRECT: &[&str] = &["mp3", "ogg", "oga", "flac", "wav", "m4a", "mp4"];
/// Media that `symphonia` cannot decode: no Matroska demuxer or Opus decoder is built in.
const UNDECODABLE: &[&str] = &["webm", "opus", "mkv", "mka"];

/// How a URL is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The path names a media file, so the HTTP client downloads it.
    Direct,
    /// Anything else: `yt-dlp` resolves it. Without `yt-dlp`, the HTTP client tries it and keeps
    /// it only if the server says it is audio or video.
    Site,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UrlError {
    #[error("That is not a link. Paste a link that starts with https://.")]
    NotAUrl,
    #[error("Links are at most {MAX_URL_CHARS} characters.")]
    TooLong,
    #[error("Only http and https links can be queued.")]
    Scheme,
    #[error("Links with a user name or password are not supported.")]
    Credentials,
    #[error(
        "WebM and Opus links are not supported yet. Try an MP3, M4A, FLAC, Ogg Vorbis or WAV link."
    )]
    Undecodable,
}

/// A URL that may be queued: http or https, with a host and no credentials.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaUrl {
    url: Url,
    route: Route,
}

impl std::fmt::Debug for MediaUrl {
    // The query can carry a token, so not even debug output shows it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaUrl")
            .field("url", &self.redacted())
            .field("route", &self.route)
            .finish()
    }
}

impl MediaUrl {
    pub fn parse(input: &str) -> Result<MediaUrl, UrlError> {
        let input = input.trim();
        if input.chars().count() > MAX_URL_CHARS {
            return Err(UrlError::TooLong);
        }
        let url = Url::parse(input).map_err(|_| UrlError::NotAUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(UrlError::Scheme);
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(UrlError::NotAUrl);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(UrlError::Credentials);
        }
        let ext = extension(&url);
        if ext.as_deref().is_some_and(|e| UNDECODABLE.contains(&e)) {
            return Err(UrlError::Undecodable);
        }
        let route = match ext {
            Some(e) if DIRECT.contains(&e.as_str()) => Route::Direct,
            _ => Route::Site,
        };
        Ok(MediaUrl { url, route })
    }

    pub fn route(&self) -> Route {
        self.route
    }

    pub fn host(&self) -> &str {
        self.url.host_str().unwrap_or_default()
    }

    /// Scheme, host and path. The query and fragment can carry tokens, so logs and messages use
    /// this, never the full URL.
    pub fn redacted(&self) -> String {
        let mut u = self.url.clone();
        u.set_query(None);
        u.set_fragment(None);
        u.to_string()
    }

    /// The last path segment without its extension, else the host: a title for a file that
    /// carries no title tag.
    pub fn fallback_title(&self) -> String {
        let segment = self
            .url
            .path_segments()
            .and_then(|mut s| s.rfind(|s| !s.is_empty()))
            .map(|s| percent_decode_str(s).decode_utf8_lossy().into_owned())
            .unwrap_or_default();
        let stem = match segment.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => &segment,
        };
        Some(clean_text(stem, MAX_TITLE_CHARS))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| clean_text(self.host(), MAX_TITLE_CHARS))
    }

    fn as_str(&self) -> &str {
        self.url.as_str()
    }

    /// The URL without its fragment, which never reaches the server: what a favorite records as
    /// the track's source. It can carry a token in its query, so it stays on this machine and out
    /// of logs and messages.
    pub fn origin(&self) -> String {
        let mut u = self.url.clone();
        u.set_fragment(None);
        u.to_string()
    }

    /// The whole link, query included, for a store on this machine that finds it again. Never
    /// for a log or a message: use [`MediaUrl::redacted`].
    pub fn stored(&self) -> String {
        self.url.to_string()
    }

    /// What finds this link's download in a library again. A YouTube video is its id, whatever
    /// form the link takes, so a share link and a watch link match. Any other link is itself
    /// without its fragment. The key can hold the query, so it never goes in a log.
    pub fn library_key(&self) -> String {
        match youtube_id(&self.url) {
            Some(id) => format!("youtube:{id}"),
            None => {
                let mut u = self.url.clone();
                u.set_fragment(None);
                u.into()
            }
        }
    }

    /// The link is a YouTube video, in any of the forms [`youtube_id`] reads.
    pub(crate) fn is_youtube(&self) -> bool {
        youtube_id(&self.url).is_some()
    }

    /// Where the link's audio comes from, for a person to read: "YouTube" or the host.
    pub fn source_name(&self) -> String {
        if self.is_youtube() {
            "YouTube".into()
        } else {
            self.host().trim_start_matches("www.").to_owned()
        }
    }
}

/// The id of a YouTube video link: `watch?v=`, `/shorts/`, `/live/` and `/embed/` on youtube.com
/// and its `www.`, `m.` and `music.` hosts, and `youtu.be/<id>`. Ids are 11 characters of
/// letters, digits, `-` and `_`.
fn youtube_id(url: &Url) -> Option<String> {
    let host = url.host_str()?.to_ascii_lowercase();
    let mut segments = url.path_segments()?.filter(|s| !s.is_empty());
    let id = match host.as_str() {
        "youtu.be" | "www.youtu.be" => segments.next()?.to_owned(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            match segments.next()? {
                "watch" => url
                    .query_pairs()
                    .find(|(k, _)| k == "v")
                    .map(|(_, v)| v.into_owned())?,
                "shorts" | "live" | "embed" => segments.next()?.to_owned(),
                _ => return None,
            }
        }
        _ => return None,
    };
    is_video_id(&id).then_some(id)
}

fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn extension(url: &Url) -> Option<String> {
    let last = url.path_segments()?.next_back()?;
    let (_, ext) = last.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

/// Removes the query and fragment of every http(s) URL in `text`, such as one quoted in a
/// `yt-dlp` error, so a token in it never reaches a log or a message.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("http") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let is_url = from.starts_with("http://") || from.starts_with("https://");
        if !is_url {
            out.push_str("http");
            rest = &from[4..];
            continue;
        }
        let end = from
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')'))
            .unwrap_or(from.len());
        let (url, after) = from.split_at(end);
        match url.find(['?', '#']) {
            Some(q) => {
                out.push_str(&url[..q]);
                out.push_str("?…");
            }
            None => out.push_str(url),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Error)]
pub enum FetchError {
    #[error("Links to web pages need yt-dlp, which is not installed.")]
    NeedYtDlp,
    #[error("The file is larger than {} MB.", MAX_BYTES / (1024 * 1024))]
    TooLarge,
    #[error("Live streams cannot be queued.")]
    Live,
    #[error("That link is a playlist. Paste the link of one video or song.")]
    Playlist,
    #[error("The server answered {0}.")]
    Status(u16),
    #[error("The server sent a web page, not audio.")]
    NotMedia,
    #[error("The download took longer than {} minutes.", TOTAL_TIMEOUT.as_secs() / 60)]
    Timeout,
    #[error("Cannot download: {0}")]
    Network(String),
    #[error("The link gave no audio.")]
    Empty,
    #[error("The site offers only WebM or Opus audio, which AudioMosh cannot play yet.")]
    Undecodable,
    #[error("yt-dlp: {0}")]
    YtDlp(String),
    #[error(
        "YouTube asks for a sign-in for this video. Turn on Use my browser's YouTube sign-in in Settings, Library, YouTube links."
    )]
    NeedSignIn,
    #[error("{}", .0.text(*.1))]
    SignIn(SignInFailure, Browser),
    #[error("Cannot write the download: {0}")]
    Io(#[from] std::io::Error),
}

/// What a fetch reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// The title, once `yt-dlp` has named it.
    pub title: Option<String>,
    pub bytes: u64,
}

/// A downloaded track, kept in a temporary file that is deleted when the last handle drops.
pub struct Fetched {
    pub(crate) file: TempDownload,
    /// The media's own extension, a hint for the decoder: the temporary file has none.
    pub(crate) ext: Option<String>,
    /// The title from `yt-dlp`, already cleaned for the wire.
    pub(crate) title: Option<String>,
    /// The artist from `yt-dlp`, cleaned like the title.
    pub(crate) artist: Option<String>,
    /// For a file with no title tag.
    pub(crate) fallback_title: String,
    pub(crate) duration_ms: Option<u32>,
    /// The link it came from, as [`MediaUrl::origin`] gives it.
    pub(crate) origin: String,
}

impl std::fmt::Debug for Fetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fetched")
            .field("ext", &self.ext)
            .field("title", &self.title)
            .field("duration_ms", &self.duration_ms)
            .finish_non_exhaustive()
    }
}

impl Fetched {
    /// The download is media `symphonia` cannot decode, going by its extension.
    pub(crate) fn undecodable(&self) -> bool {
        self.ext
            .as_deref()
            .is_some_and(|e| UNDECODABLE.contains(&e))
    }

    pub fn path(&self) -> &std::path::Path {
        self.file.path()
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn duration_ms(&self) -> Option<u32> {
        self.duration_ms
    }

    pub fn artist(&self) -> Option<&str> {
        self.artist.as_deref()
    }

    /// The title from the link's file name, else its host.
    pub fn fallback_title(&self) -> &str {
        &self.fallback_title
    }

    /// Moves the download into `dir` under a random name with its media's own extension, so it
    /// outlives the queue. A rename moves it, or a copy, flushed to disk, when `dir` is on
    /// another drive. Gives the download back when it has no extension `symphonia` decodes, or
    /// the move fails: the caller then queues it as a temporary file. Blocks on the file system.
    pub fn keep_in(self, dir: &Path) -> Result<PathBuf, Box<(Fetched, std::io::Error)>> {
        let Some(ext) = media_ext(self.ext.as_deref(), &head(self.path())) else {
            let e = std::io::Error::new(std::io::ErrorKind::InvalidData, "no media extension");
            return Err(Box::new((self, e)));
        };
        if let Err(e) = make_private_dir(dir) {
            return Err(Box::new((self, e)));
        }
        let Fetched {
            file: TempDownload { lock, path },
            ext: hint,
            title,
            artist,
            fallback_title,
            duration_ms,
            origin,
        } = self;
        let mut file = Some(path);
        let placed = place_new(dir, ext, |dest| {
            let Some(temp) = file.take() else {
                return Err(std::io::ErrorKind::NotFound.into());
            };
            // A rename that never replaces a file. On Windows it also clears the temporary
            // attribute the cache file was made with.
            match temp.persist_noclobber(dest) {
                Ok(()) => Ok(()),
                Err(back) => {
                    let temp = file.insert(back.path);
                    if back.error.kind() == std::io::ErrorKind::AlreadyExists {
                        return Err(back.error);
                    }
                    // Another drive, or a file system that cannot rename into the folder.
                    copy_new(temp, dest)?;
                    // Dropping the temporary path deletes the original in the cache.
                    file = None;
                    Ok(())
                }
            }
        });
        match (placed, file) {
            (Ok(dest), _) => Ok(dest),
            (Err(failed), Some(path)) => {
                let back = Fetched {
                    file: TempDownload { lock, path },
                    ext: hint,
                    title,
                    artist,
                    fallback_title,
                    duration_ms,
                    origin,
                };
                Err(Box::new((back, failed)))
            }
            (Err(_), None) => unreachable!("a failed placement keeps the file"),
        }
    }
}

/// Places a new file in `dir` under a random name with `ext`, calling `place` with each name
/// until one takes. `place` must never replace a file: on `AlreadyExists` the next name is tried,
/// up to 8 more times. The file and its folder are flushed to disk before this returns.
fn place_new(
    dir: &Path,
    ext: &str,
    mut place: impl FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let mut tries = 0;
    loop {
        let dest = dir.join(format!("{:016x}.{ext}", rand::random::<u64>()));
        match place(&dest) {
            Ok(()) => {
                flush(&dest, dir);
                return Ok(dest);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 8 => tries += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Copies the download at `src` into `dir` under a random name with its media's own extension
/// (`ext` is the hint [`Fetched`] kept), so it outlives the queue. Unlike [`Fetched::keep_in`] it
/// leaves `src` alone: its playback thread may hold it open. Fails with `InvalidData` when it
/// has no extension `symphonia` decodes. Never replaces a file. Blocks on the file system.
pub fn copy_kept(src: &Path, ext: Option<&str>, dir: &Path) -> std::io::Result<PathBuf> {
    let Some(ext) = media_ext(ext, &head(src)) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no media extension",
        ));
    };
    make_private_dir(dir)?;
    place_new(dir, ext, |dest| copy_new(src, dest))
}

/// Flushes a kept file and the folder that names it to disk, so the index, flushed after it,
/// never names a file a power cut emptied. Best effort: the file is in place either way.
fn flush(file: &Path, dir: &Path) {
    // Windows flushes only a handle open for writing. Opening for write never truncates.
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(file) {
        let _ = f.sync_all();
    }
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// The first bytes of a file, enough to tell its format. Empty when it cannot be read.
fn head(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(16);
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(16).read_to_end(&mut buf);
    }
    buf
}

/// The extension a kept download takes: `ext` when it is one `symphonia` decodes, else what the
/// first bytes show. None for anything else.
pub fn media_ext(ext: Option<&str>, head: &[u8]) -> Option<&'static str> {
    if let Some(e) = ext {
        let e = e.to_ascii_lowercase();
        if let Some(known) = DIRECT.iter().find(|d| **d == e) {
            return Some(known);
        }
    }
    let mpeg_frame = head.len() >= 2 && head[0] == 0xff && head[1] & 0xe0 == 0xe0;
    if head.starts_with(b"ID3") || mpeg_frame {
        Some("mp3")
    } else if head.starts_with(b"fLaC") {
        Some("flac")
    } else if head.starts_with(b"OggS") {
        Some("ogg")
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE") {
        Some("wav")
    } else if head.get(4..8) == Some(b"ftyp") {
        Some("m4a")
    } else {
        None
    }
}

/// Whether `ext` names a format a kept download may have.
pub fn is_media_ext(ext: &str) -> bool {
    DIRECT.contains(&ext)
}

/// Makes `dir` and its parents, private to the user on Unix.
pub fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut mkdir = std::fs::DirBuilder::new();
    mkdir.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut mkdir, 0o700);
    mkdir.create(dir)
}

/// Copies `from` into `to`, a new file, flushed to disk. Refuses a `to` that exists, and a failed
/// copy leaves nothing at `to`.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let copied = (|| {
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    })();
    if let Err(e) = &copied
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        let _ = std::fs::remove_file(to);
    }
    copied
}

/// Which `yt-dlp` resolves links to web pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YtDlp {
    /// The one the user installed, looked up at each fetch with [`find_ytdlp`] so installing it
    /// needs no restart, else [`FetchOptions::managed`].
    Find,
    At(PathBuf),
    /// Only [`FetchOptions::managed`], whatever the user installed: for tests.
    Managed,
    /// As if it were not installed.
    Off,
}

/// How fetches run. [`FetchOptions::default`] is what the CLI uses. The app adds `managed`.
#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub ytdlp: YtDlp,
    /// The yt-dlp and Deno AudioMosh installed, used when the user installed no yt-dlp. A fetch
    /// that runs them holds them, so an update never swaps them mid-download.
    pub managed: Option<Arc<Tools>>,
    /// Honor `HTTP_PROXY` and friends for direct downloads.
    pub proxy: bool,
    pub max_bytes: u64,
    pub total_timeout: Duration,
    /// The browser whose cookies yt-dlp may read for a YouTube video that asks for a sign-in.
    /// `None` never reads any.
    pub sign_in: Option<Browser>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            ytdlp: YtDlp::Find,
            managed: None,
            proxy: true,
            max_bytes: MAX_BYTES,
            total_timeout: TOTAL_TIMEOUT,
            sign_in: None,
        }
    }
}

/// Downloads `url` to a temporary file. Dropping the future stops the download, kills `yt-dlp`
/// and deletes the file. `progress` hears about every chunk, so it should be cheap.
pub async fn fetch(
    url: &MediaUrl,
    opts: &FetchOptions,
    mut progress: impl FnMut(&Progress) + Send,
) -> Result<Fetched, FetchError> {
    let work = async {
        let ytdlp = match url.route {
            Route::Direct => None,
            Route::Site => ytdlp::Program::choose(opts).await,
        };
        match (url.route, ytdlp) {
            (Route::Direct, _) => http::download(url, opts, false, &mut progress).await,
            (Route::Site, Some(program)) => {
                ytdlp::download(&program, url, opts, &mut progress).await
            }
            (Route::Site, None) => http::download(url, opts, true, &mut progress).await,
        }
    };
    tokio::time::timeout(opts.total_timeout, work)
        .await
        .map_err(|_| FetchError::Timeout)?
}

const PREFIX: &str = "audiomosh-";
const SUFFIX: &str = ".part";
/// A download older than this is done: none runs that long. Its lock alone then says whether a
/// running instance still holds it.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);

/// A finished download's temporary file, deleted when this drops. Until then it holds a shared
/// lock on the file, so another launch's [`sweep_stale_downloads`] spares it however long its
/// queue entry waits.
pub(crate) struct TempDownload {
    /// None on a file system without locks, or when the file did not open (out of file
    /// descriptors, say): another launch can then sweep it once it is a day old. Declared first,
    /// so it unlocks before `path` deletes the file.
    lock: Option<std::fs::File>,
    path: tempfile::TempPath,
}

impl TempDownload {
    /// Locks the finished download at `path`. On a file system without locks it stays unlocked,
    /// and the sweep spares it, as it spares any file it cannot lock.
    pub(crate) fn new(path: tempfile::TempPath) -> Self {
        let lock = std::fs::File::open(&path)
            .ok()
            .filter(|f| f.try_lock_shared().is_ok());
        Self { lock, path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Where downloads wait for their turn: a per-user cache folder. The shared temp folder is RAM
/// on many Linux systems, and other users can list it.
pub fn downloads_dir() -> PathBuf {
    let var = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Caches").join("AudioMosh"))
    } else if cfg!(windows) {
        var("LOCALAPPDATA").map(|l| l.join("AudioMosh"))
    } else {
        let cache = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")));
        cache.map(|c| c.join("audiomosh"))
    };
    base.map_or_else(
        || std::env::temp_dir().join("audiomosh-downloads"),
        |b| b.join("downloads"),
    )
}

/// A download's file, named so a leftover is recognizable and [`sweep_stale_downloads`] finds it.
fn temp_file() -> std::io::Result<tempfile::NamedTempFile> {
    let dir = downloads_dir();
    let mut file = tempfile::Builder::new();
    file.prefix(PREFIX).suffix(SUFFIX);
    match make_private_dir(&dir) {
        Ok(()) => file.tempfile_in(&dir),
        // A read-only home still has a temp folder.
        Err(_) => file.tempfile(),
    }
}

/// Deletes downloads a crash or a kill left behind. A running instance locks each of its
/// downloads until it deletes it, when its entry leaves the queue, so only files older than a day
/// that nobody locks go, and another instance's queue keeps its files however long they wait.
/// Blocks on the file system, so run it off the async threads.
pub fn sweep_stale_downloads() {
    let now = SystemTime::now();
    sweep(&downloads_dir(), now);
    // Where downloads go when the cache folder cannot be made.
    sweep(&std::env::temp_dir(), now);
}

fn sweep(dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(PREFIX) || !name.ends_with(SUFFIX) {
            continue;
        }
        // Another user can plant a FIFO or a link in the shared temp folder: opening a FIFO
        // blocks, and a link leads elsewhere. The metadata does not follow links.
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified();
        let age = modified.ok().and_then(|t| now.duration_since(t).ok());
        // A held download carries a shared lock. Delete only under an exclusive one.
        if age.is_some_and(|a| a > STALE)
            && let Ok(f) = open_to_lock(&e.path())
            && f.try_lock().is_ok()
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Opens a file the sweep found, for its lock. On Unix it neither waits on a FIFO nor follows a
/// link swapped in since the sweep looked.
fn open_to_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NONBLOCK | OFlags::NOFOLLOW).bits() as i32);
    }
    options.open(path)
}

/// macOS's own ceiling on a soft limit on open files is `kern.maxfilesperproc`, even when the hard
/// limit is unlimited, and its `setrlimit` man page asks for at most `OPEN_MAX`, this value.
#[cfg(unix)]
const OPEN_FILES: u64 = 10240;

/// Raises the soft limit on open files toward the hard one, to at most 10240. Each held download
/// keeps its file open, and macOS gives an app started from Finder 256. Never lowers the limit,
/// and keeps it when the OS refuses. Windows has no such limit, so it does nothing there.
pub fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let Rlimit { current, maximum } = getrlimit(Resource::Nofile);
        let target = maximum.map_or(OPEN_FILES, |hard| hard.min(OPEN_FILES));
        if current.is_some_and(|soft| soft < target) {
            let _ = setrlimit(
                Resource::Nofile,
                Rlimit {
                    current: Some(target),
                    maximum,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_downloads_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, age_h: u64| {
            let p = dir.path().join(name);
            let f = std::fs::File::create(&p).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age_h * 3600))
                .unwrap();
            p
        };
        let old = file("audiomosh-abc.part", 25);
        let fresh = file("audiomosh-def.part", 1);
        let other = file("notes.part", 48);
        sweep(dir.path(), SystemTime::now());
        assert!(!old.exists());
        assert!(fresh.exists() && other.exists());
    }

    #[test]
    fn a_held_download_outlives_the_sweep_until_its_lock_goes() {
        let dir = tempfile::tempdir().unwrap();
        let held = fetched(dir.path(), b"fLaC", None).file;
        assert!(held.lock.is_some(), "this file system takes locks");
        let path = held.path().to_owned();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(25 * 3600))
            .unwrap();
        sweep(dir.path(), SystemTime::now());
        assert!(path.exists(), "a running queue still holds it");
        // A crash lets go of the lock and leaves the file.
        let TempDownload { lock, path: temp } = held;
        drop(lock);
        let left = temp.keep().unwrap();
        sweep(dir.path(), SystemTime::now());
        assert!(!left.exists());
    }

    /// Another user can plant these in the shared temp folder, with an old time.
    #[cfg(unix)]
    #[test]
    fn the_sweep_passes_over_a_fifo_and_a_link() {
        use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, utimensat};
        let dir = tempfile::tempdir().unwrap();
        let stale = dir.path().join("audiomosh-abc.part");
        let fifo = dir.path().join("audiomosh-fifo.part");
        let link = dir.path().join("audiomosh-link.part");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        std::fs::File::create(&stale).unwrap();
        let day_ago = SystemTime::now() - Duration::from_secs(25 * 3600);
        let secs = day_ago.duration_since(SystemTime::UNIX_EPOCH).unwrap();
        let old = Timespec {
            tv_sec: secs.as_secs() as i64,
            tv_nsec: 0,
        };
        let times = Timestamps {
            last_access: old,
            last_modification: old,
        };
        for p in [&stale, &fifo, &link] {
            utimensat(CWD, p, &times, AtFlags::SYMLINK_NOFOLLOW).unwrap();
        }
        let (done, swept) = std::sync::mpsc::channel();
        let swept_dir = dir.path().to_owned();
        std::thread::spawn(move || {
            sweep(&swept_dir, SystemTime::now());
            let _ = done.send(());
        });
        swept
            .recv_timeout(Duration::from_secs(10))
            .expect("the sweep returns");
        assert!(!stale.exists(), "the sweep ran");
        assert!(fifo.exists() && link.symlink_metadata().is_ok());
    }

    /// The sweep checks a file's type before it opens it, and the file can be swapped meanwhile:
    /// the open itself must neither wait on a FIFO nor follow a link.
    #[cfg(unix)]
    #[test]
    fn opening_to_lock_neither_waits_on_a_fifo_nor_follows_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("audiomosh-fifo.part");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let (done, opened) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(open_to_lock(&fifo).is_ok());
        });
        let opened = opened.recv_timeout(Duration::from_secs(5));
        assert_eq!(opened, Ok(true), "the open waited on a FIFO no one writes");
        let file = dir.path().join("audiomosh-abc.part");
        let link = dir.path().join("audiomosh-link.part");
        std::fs::File::create(&file).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let err = open_to_lock(&link).expect_err("the open followed a link");
        assert_eq!(
            err.raw_os_error(),
            Some(rustix::io::Errno::LOOP.raw_os_error())
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_open_file_limit_only_rises() {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let soft = || getrlimit(Resource::Nofile).current.unwrap_or(u64::MAX);
        let start = getrlimit(Resource::Nofile);
        let maximum = start.maximum;
        let target = maximum.map_or(OPEN_FILES, |hard| hard.min(OPEN_FILES));
        let before = soft();
        raise_open_file_limit();
        assert!(soft() >= before.max(target), "{before} -> {}", soft());
        // Below the target, as on macOS from Finder.
        let low = Rlimit {
            current: Some(target - 1),
            maximum,
        };
        setrlimit(Resource::Nofile, low).unwrap();
        raise_open_file_limit();
        assert_eq!(soft(), target);
        // The other tests in this process start from the limit it had.
        setrlimit(Resource::Nofile, start).unwrap();
    }

    #[test]
    fn downloads_go_to_an_absolute_folder() {
        assert!(downloads_dir().is_absolute());
    }

    #[test]
    fn only_http_and_https_links_with_a_host_pass() {
        for ok in [
            "https://example.com/a.mp3",
            "http://192.168.1.10:8000/music/song.flac",
            "  https://www.youtube.com/watch?v=abc&list=x  ",
            "https://youtu.be/abc",
        ] {
            assert!(MediaUrl::parse(ok).is_ok(), "{ok}");
        }
        for (bad, why) in [
            ("file:///etc/passwd", UrlError::Scheme),
            ("ftp://example.com/a.mp3", UrlError::Scheme),
            ("javascript:alert(1)", UrlError::Scheme),
            ("data:audio/wav;base64,AAAA", UrlError::Scheme),
            ("/home/me/song.mp3", UrlError::NotAUrl),
            ("C:\\Music\\song.mp3", UrlError::Scheme),
            ("song.mp3", UrlError::NotAUrl),
            ("", UrlError::NotAUrl),
            ("https://", UrlError::NotAUrl),
            ("https://user:pw@example.com/a.mp3", UrlError::Credentials),
            ("https://user@example.com/a.mp3", UrlError::Credentials),
            ("https://example.com/v.webm", UrlError::Undecodable),
            ("https://example.com/v.OPUS?x=1", UrlError::Undecodable),
        ] {
            assert_eq!(MediaUrl::parse(bad), Err(why), "{bad}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_CHARS));
        assert_eq!(MediaUrl::parse(&long), Err(UrlError::TooLong));
    }

    #[test]
    fn a_media_file_path_goes_direct_and_a_page_goes_to_ytdlp() {
        let route = |s: &str| MediaUrl::parse(s).unwrap().route();
        assert_eq!(route("https://example.com/a/b.MP3?sig=1"), Route::Direct);
        assert_eq!(route("https://example.com/t.m4a#t=3"), Route::Direct);
        assert_eq!(route("https://example.com/v.mp4"), Route::Direct);
        assert_eq!(route("https://www.youtube.com/watch?v=abc"), Route::Site);
        assert_eq!(route("https://example.com/listen.mp3/"), Route::Site);
        assert_eq!(route("https://example.com/"), Route::Site);
        assert_eq!(route("https://example.com/a.mp3.html"), Route::Site);
    }

    #[test]
    fn redaction_drops_queries_and_fragments() {
        let u = MediaUrl::parse("https://cdn.example.com/a.mp3?token=s3cret#x").unwrap();
        assert_eq!(u.redacted(), "https://cdn.example.com/a.mp3");
        assert!(!format!("{u:?}").contains("s3cret"));
        let text = "ERROR: Unsupported URL: https://x.test/p?token=s3cret, see http://y.test/q#k and httpx";
        let clean = redact_urls(text);
        assert!(
            !clean.contains("s3cret") && !clean.contains("#k"),
            "{clean}"
        );
        assert!(clean.contains("https://x.test/p?…") && clean.contains("http://y.test/q?…"));
        assert!(clean.ends_with("and httpx"), "{clean}");
        assert_eq!(redact_urls("no links here"), "no links here");
    }

    #[test]
    fn an_origin_keeps_the_query_that_names_the_track_and_drops_the_fragment() {
        let origin = |s: &str| MediaUrl::parse(s).unwrap().origin();
        assert_eq!(
            origin("  https://www.YouTube.com/watch?v=abc#t=30 "),
            "https://www.youtube.com/watch?v=abc"
        );
        assert_eq!(
            origin("https://cdn.example.com/a.mp3"),
            "https://cdn.example.com/a.mp3"
        );
    }

    #[test]
    fn a_youtube_video_has_one_library_key_whatever_the_link() {
        let key = |s: &str| MediaUrl::parse(s).unwrap().library_key();
        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?feature=share&v=dQw4w9WgXcQ&list=PL1&t=30",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?si=x",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=token#t=1",
            "HTTPS://WWW.YOUTUBE.COM/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(key(link), "youtube:dQw4w9WgXcQ", "{link}");
        }
        // Not a video id: the link is its own key.
        for other in [
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ%22",
            "https://www.youtube.com/playlist?list=PL1",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com.evil.test/watch?v=dQw4w9WgXcQ",
        ] {
            assert!(!key(other).starts_with("youtube:"), "{other}");
        }
        // Any other link keeps its query, which can name the file, and drops its fragment.
        assert_eq!(
            key("https://cdn.example.com/a.mp3?id=7#t=3"),
            "https://cdn.example.com/a.mp3?id=7"
        );
        assert_ne!(
            key("https://cdn.example.com/a.mp3?id=7"),
            key("https://cdn.example.com/a.mp3?id=8")
        );
        assert_eq!(
            key("https://CDN.example.com:443/a.mp3"),
            key("https://cdn.example.com/a.mp3")
        );
    }

    #[test]
    fn a_source_is_named_without_the_link() {
        let name = |s: &str| MediaUrl::parse(s).unwrap().source_name();
        assert_eq!(name("https://youtu.be/dQw4w9WgXcQ?si=s3cret"), "YouTube");
        assert_eq!(
            name("https://www.example.com/a.mp3?token=s3cret"),
            "example.com"
        );
        assert_eq!(name("http://127.0.0.1:8000/a.wav"), "127.0.0.1");
    }

    #[test]
    fn a_kept_download_takes_its_own_extension_else_its_first_bytes() {
        assert_eq!(media_ext(Some("M4A"), b""), Some("m4a"));
        assert_eq!(media_ext(Some("mp3"), b"fLaC"), Some("mp3"));
        // An extension no decoder takes, or one that could climb out of a folder, is ignored.
        assert_eq!(media_ext(Some("webm"), b"\x1aE\xdf\xa3"), None);
        assert_eq!(media_ext(Some("../x"), b"OggS\0"), Some("ogg"));
        assert_eq!(media_ext(None, b"ID3\x04\0"), Some("mp3"));
        assert_eq!(media_ext(None, &[0xff, 0xfb, 0x90]), Some("mp3"));
        assert_eq!(media_ext(None, b"fLaC\0\0"), Some("flac"));
        assert_eq!(media_ext(None, b"RIFF\x24\0\0\0WAVEfmt "), Some("wav"));
        assert_eq!(media_ext(None, b"RIFF\x24\0\0\0AVI "), None);
        assert_eq!(media_ext(None, b"\0\0\0\x20ftypM4A "), Some("m4a"));
        assert_eq!(media_ext(None, b"<!doctype html>"), None);
        assert_eq!(media_ext(None, b""), None);
        assert!(is_media_ext("flac") && !is_media_ext("exe"));
    }

    fn fetched(dir: &Path, bytes: &[u8], ext: Option<&str>) -> Fetched {
        let mut f = tempfile::Builder::new()
            .prefix(PREFIX)
            .suffix(SUFFIX)
            .tempfile_in(dir)
            .unwrap();
        std::io::Write::write_all(&mut f, bytes).unwrap();
        Fetched {
            file: TempDownload::new(f.into_temp_path()),
            ext: ext.map(str::to_owned),
            title: None,
            artist: None,
            fallback_title: "x".into(),
            duration_ms: None,
            origin: "https://example.com/x".into(),
        }
    }

    #[test]
    fn a_kept_download_moves_out_of_the_cache_under_a_new_name() {
        let cache = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let dir = lib.path().join("library");
        let f = fetched(cache.path(), b"fLaC and the rest", None);
        let old = f.path().to_owned();
        let kept = f.keep_in(&dir).unwrap();
        assert!(!old.exists(), "the cache copy is gone");
        assert_eq!(kept.parent(), Some(dir.as_path()));
        assert_eq!(kept.extension().unwrap(), "flac");
        assert_eq!(std::fs::read(&kept).unwrap(), b"fLaC and the rest");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        // A download of no format AudioMosh knows comes back, still in the cache.
        let f = fetched(cache.path(), b"<html>", Some("html"));
        let old = f.path().to_owned();
        let (back, _) = *f.keep_in(&dir).unwrap_err();
        assert_eq!(back.path(), old);
        assert!(old.exists());
        drop(back);
        assert!(!old.exists(), "still temporary");
    }

    #[test]
    fn a_kept_copy_leaves_the_cache_file_and_never_replaces_a_file() {
        let cache = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let dir = lib.path().join("library");
        let f = fetched(cache.path(), b"fLaC and the rest", None);
        let a = copy_kept(f.path(), None, &dir).unwrap();
        let b = copy_kept(f.path(), None, &dir).unwrap();
        assert_ne!(a, b, "a second copy takes a new name");
        for kept in [&a, &b] {
            assert_eq!(kept.parent(), Some(dir.as_path()));
            assert_eq!(kept.extension().unwrap(), "flac");
            assert_eq!(std::fs::read(kept).unwrap(), b"fLaC and the rest");
        }
        assert!(f.path().exists(), "the cache file stays");
        // The hint wins over the bytes when it names a format.
        let mp3 = copy_kept(f.path(), Some("MP3"), &dir).unwrap();
        assert_eq!(mp3.extension().unwrap(), "mp3");
        // A download of no format AudioMosh knows is refused, and leaves nothing.
        let before = std::fs::read_dir(&dir).unwrap().count();
        let html = fetched(cache.path(), b"<html>", Some("html"));
        let e = copy_kept(html.path(), Some("html"), &dir).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
    }

    #[test]
    fn a_copy_never_replaces_a_file_and_leaves_nothing_when_it_fails() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "new").unwrap();
        copy_new(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "new");
        assert!(a.exists(), "a copy leaves the source to its owner");
        std::fs::write(&b, "old").unwrap();
        let e = copy_new(&a, &b).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "old");
        // A source that cannot be read leaves nothing behind.
        let c = dir.path().join("c");
        assert!(copy_new(&dir.path().join("missing"), &c).is_err());
        assert!(!c.exists());
    }

    #[test]
    fn a_fallback_title_comes_from_the_path_else_the_host() {
        let title = |s: &str| MediaUrl::parse(s).unwrap().fallback_title();
        assert_eq!(
            title("https://example.com/music/My%20Song.mp3?x=1"),
            "My Song"
        );
        assert_eq!(title("https://example.com/a.b.flac"), "a.b");
        assert_eq!(title("https://example.com/dir/"), "dir");
        assert_eq!(title("https://example.com/"), "example.com");
        assert_eq!(title("https://example.com/%E2%80%AE%07.mp3"), "example.com");
        let long = format!("https://example.com/{}.mp3", "é".repeat(200));
        let t = title(&long);
        assert_eq!(t.chars().count(), MAX_TITLE_CHARS);
        assert!(mosh_core::wire::valid_label(
            &t.chars()
                .take(mosh_core::wire::MAX_LABEL_CHARS)
                .collect::<String>()
        ));
    }
}

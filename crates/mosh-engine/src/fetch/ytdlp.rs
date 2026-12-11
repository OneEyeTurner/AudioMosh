//! Media behind web pages, through `yt-dlp`: one the user installed, else AudioMosh's own.
//!
//! One run gives both the metadata and the media. With `-o -` yt-dlp writes the media to stdout
//! and sends everything else, `--print` included, to stderr. The arguments are fixed, the URL is
//! one argument after `--`, and no shell runs.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use mosh_core::wire::{MAX_TITLE_CHARS, clean_text};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use super::tree::Tree;
use super::{
    Browser, FetchError, FetchOptions, Fetched, MediaUrl, Progress, TempDownload, UNDECODABLE,
    YtDlp, redact_urls, temp_file,
};
use crate::tools::Managed;

/// Prefixes the metadata line on stderr, so warnings and errors never pass for it.
const META: &str = "audiomosh-meta ";
/// Formats `symphonia` decodes, best first. YouTube offers AAC in M4A for nearly every video.
/// The last resort takes whatever there is, such as a link with no extension that the server
/// calls a stream of bytes, and leaves it to the decoder.
const FORMAT: &str = concat!(
    // Plain HTTP(S) first: an HLS stream written to stdout can be MPEG-TS, which nothing here reads.
    "ba[ext=m4a][protocol^=http]/ba[ext=mp3][protocol^=http]/ba[ext=ogg][acodec=vorbis][protocol^=http]/",
    "ba[ext=flac][protocol^=http]/ba[ext=wav][protocol^=http]/b[ext=mp4][protocol^=http]/",
    "ba[ext=m4a]/ba[ext=mp3]/ba[ext=ogg][acodec=vorbis]/ba[ext=flac]/ba[ext=wav]/b[ext=mp4]/b[ext=mp3]/ba/b",
);
/// A line longer than this is cut; yt-dlp's own lines are far shorter.
pub(super) const MAX_LINE: u64 = 16 * 1024;
const MAX_MESSAGE_CHARS: usize = 300;
/// What yt-dlp says when no format AudioMosh plays is offered. AudioMosh words this one itself.
const NO_FORMAT: &str = "Requested format is not available";

#[cfg(windows)]
const PROGRAM: &str = "yt-dlp.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "yt-dlp";

/// The yt-dlp a fetch runs.
pub(crate) struct Program {
    pub(crate) path: PathBuf,
    /// AudioMosh's own copy, with the Deno it runs YouTube's scripts on. Held for the fetch.
    managed: Option<Managed>,
}

impl Program {
    pub(super) async fn choose(opts: &FetchOptions) -> Option<Program> {
        let found = match opts.ytdlp {
            YtDlp::Find => find_ytdlp(),
            _ => None,
        };
        Program::choose_with(opts, found).await
    }

    /// The yt-dlp the user installed, `found` on `PATH` or in the usual folders, wins, as it did
    /// before AudioMosh could install one. Else AudioMosh's own, if it is installed.
    pub(crate) async fn choose_with(
        opts: &FetchOptions,
        found: Option<PathBuf>,
    ) -> Option<Program> {
        let managed = || async {
            let m = opts.managed.as_ref()?.program().await?;
            Some(Program {
                path: m.ytdlp.clone(),
                managed: Some(m),
            })
        };
        let user = |path| Program {
            path,
            managed: None,
        };
        match &opts.ytdlp {
            YtDlp::Off => None,
            YtDlp::At(p) => Some(user(p.clone())),
            YtDlp::Managed => managed().await,
            YtDlp::Find => match found {
                Some(p) => Some(user(p)),
                None => managed().await,
            },
        }
    }

    pub(crate) fn deno(&self) -> Option<&Path> {
        self.managed.as_ref().map(|m| m.deno.as_path())
    }
}

/// Makes yt-dlp run YouTube's scripts on `deno` and no other runtime. Nothing for a yt-dlp the
/// user installed, because one older than 2025.11 would refuse it.
pub(super) fn runtime_args(deno: Option<&Path>) -> Vec<OsString> {
    let Some(d) = deno else {
        return Vec::new();
    };
    // yt-dlp splits `deno:<path>` at the first colon, so a Windows drive letter stays whole.
    let mut spec = OsString::from("deno:");
    spec.push(d);
    vec!["--no-js-runtimes".into(), "--js-runtimes".into(), spec]
}

/// The fixed arguments, then `--` and the URL. With `deno`, yt-dlp runs YouTube's scripts on
/// that Deno and no other runtime, so it needs no Deno on `PATH`. A yt-dlp the user installed
/// gets no runtime option, because one older than 2025.11 would refuse it. With `cookies`,
/// yt-dlp reads that browser's cookies: its name is the only value it gets.
pub(super) fn args(url: &str, deno: Option<&Path>, cookies: Option<Browser>) -> Vec<OsString> {
    let meta = format!(
        "video:{META}%(.{{title,artist,duration,is_live,playlist_index,filesize,filesize_approx,ext}})j"
    );
    let runtime = runtime_args(deno);
    let cookies = cookies.into_iter().flat_map(|b| {
        [
            OsString::from("--cookies-from-browser"),
            OsString::from(b.arg()),
        ]
    });
    let fixed = [
        // The user's config could add post-processing or another output and break stdout.
        "--ignore-config",
        "--no-playlist",
        // A playlist link gives its first entry, which the metadata then refuses.
        "--playlist-items",
        "1",
        "--no-progress",
        "--socket-timeout",
        "20",
        "-f",
        FORMAT,
        "--no-simulate",
        "--print",
        &meta,
        "-o",
        "-",
    ]
    .map(OsString::from);
    fixed
        .into_iter()
        .chain(runtime)
        .chain(cookies)
        .chain(["--".into(), url.into()])
        .collect()
}

/// Folders a GUI app's `PATH` often lacks: a macOS app started from Finder gets only the
/// system folders, and Homebrew, pipx and winget install elsewhere.
fn extra_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    }
    if cfg!(unix) {
        dirs.extend(home.map(|h| h.join(".local/bin")));
    }
    if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        dirs.extend(local.map(|l| l.join("Microsoft").join("WinGet").join("Links")));
    }
    dirs
}

fn is_program(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

/// The first `name` in the absolute folders of `path`, then of `extra`. A relative `PATH` entry
/// would resolve against the current folder, which could hold anything, so it is skipped.
fn find_program(name: &str, path: Option<&OsStr>, extra: &[PathBuf]) -> Option<PathBuf> {
    let listed = path.map(std::env::split_paths).into_iter().flatten();
    listed
        .chain(extra.iter().cloned())
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| is_program(p))
}

/// The `yt-dlp` the user installed: on `PATH`, else in the usual install folders.
pub fn find_ytdlp() -> Option<PathBuf> {
    find_program(PROGRAM, std::env::var_os("PATH").as_deref(), &extra_dirs())
}

/// `PATH` for yt-dlp itself, so it finds Deno and ffmpeg where it was found.
fn child_path() -> Option<OsString> {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&current).chain(extra_dirs());
    std::env::join_paths(dirs).ok()
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Meta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration_ms: Option<u32>,
    pub live: bool,
    pub playlist: bool,
    pub size: Option<u64>,
    pub ext: Option<String>,
}

/// The `--print` line, read leniently: a site may leave out any field or give a number as a
/// float.
pub(super) fn parse_meta(line: &str) -> Option<Meta> {
    let json: Value = serde_json::from_str(line.strip_prefix(META)?.trim()).ok()?;
    let num = |k: &str| {
        json.get(k)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0)
    };
    let text = |k: &str| {
        json.get(k)
            .and_then(Value::as_str)
            .map(|t| clean_text(t, MAX_TITLE_CHARS))
            .filter(|t| !t.is_empty())
    };
    let ext = json
        .get("ext")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase);
    Some(Meta {
        title: text("title"),
        artist: text("artist"),
        duration_ms: num("duration").and_then(|s| u32::try_from((s * 1000.0) as u64).ok()),
        live: json.get("is_live").and_then(Value::as_bool) == Some(true),
        playlist: json.get("playlist_index").is_some_and(|v| !v.is_null()),
        size: num("filesize")
            .or_else(|| num("filesize_approx"))
            .map(|n| n as u64),
        ext,
    })
}

fn check(meta: &Meta, max_bytes: u64) -> Result<(), FetchError> {
    if meta.live {
        return Err(FetchError::Live);
    }
    if meta.playlist {
        return Err(FetchError::Playlist);
    }
    if meta.size.is_some_and(|n| n > max_bytes) {
        return Err(FetchError::TooLarge);
    }
    // The last-resort formats can be WebM or Opus. The metadata comes first, so stop now
    // rather than download the whole file and fail to open it.
    if meta
        .ext
        .as_deref()
        .is_some_and(|e| UNDECODABLE.contains(&e))
    {
        return Err(FetchError::Undecodable);
    }
    Ok(())
}

/// yt-dlp's last error, or warning, in words for the user, with every URL's query removed.
/// `with_deno` is set for AudioMosh's own copy, which always has Deno.
pub(super) fn message(
    error: Option<String>,
    warning: Option<String>,
    code: Option<i32>,
    with_deno: bool,
) -> String {
    let Some(line) = error.or(warning) else {
        return match code {
            Some(c) => format!("it stopped with exit code {c}"),
            None => "it was stopped".into(),
        };
    };
    if line.contains(NO_FORMAT) {
        let plays = "the site offers no format AudioMosh plays (M4A, MP3, Ogg Vorbis, FLAC or WAV)";
        return if with_deno {
            format!("{plays}.")
        } else {
            format!("{plays}. For YouTube, installing Deno lets yt-dlp see every format.")
        };
    }
    let line = line
        .trim_start_matches("ERROR:")
        .trim_start_matches("WARNING:")
        .trim();
    clean_text(&redact_urls(line), MAX_MESSAGE_CHARS)
}

/// What yt-dlp wrote on stderr, as far as a failure needs it.
#[derive(Debug, Default)]
pub(super) struct Said {
    /// The last `ERROR:` line.
    pub error: Option<String>,
    /// The last `WARNING:` line.
    pub warning: Option<String>,
    /// A line said a cookie could not be decrypted.
    pub undecrypted: bool,
    /// The metadata line came: yt-dlp found the video and went on to download it.
    pub found: bool,
}

/// Reads stderr to its end: sends the metadata line on, keeps the last error and warning.
pub(super) async fn read_stderr(stderr: impl AsyncRead + Unpin, meta: mpsc::Sender<Meta>) -> Said {
    let mut reader = BufReader::new(stderr);
    let mut said = Said::default();
    while let Some(line) = next_line(&mut reader).await {
        if let Some(m) = parse_meta(&line) {
            let _ = meta.try_send(m);
            said.found = true;
            continue;
        }
        let Some((level, rest)) = line
            .strip_prefix("ERROR:")
            .map(|r| (true, r))
            .or_else(|| line.strip_prefix("WARNING:").map(|r| (false, r)))
        else {
            continue;
        };
        // A `[youtube]` line is about the video. Any other line can come from the cookie store.
        if !rest.trim_start().starts_with("[youtube")
            && rest.to_ascii_lowercase().contains("decrypt")
        {
            said.undecrypted = true;
        }
        if level {
            said.error = Some(line);
        } else {
            said.warning = Some(line);
        }
    }
    said
}

/// The next line, cut at [`MAX_LINE`] bytes. A line longer than that is cut: its rest is dropped,
/// not read as a line of its own.
pub(super) async fn next_line(reader: &mut (impl AsyncBufRead + Unpin)) -> Option<String> {
    let mut buf = Vec::new();
    match reader.take(MAX_LINE).read_until(b'\n', &mut buf).await {
        Ok(0) | Err(_) => return None,
        Ok(_) => {}
    }
    if !buf.ends_with(b"\n") && buf.len() as u64 == MAX_LINE {
        skip_line(reader).await;
    }
    Some(String::from_utf8_lossy(&buf).trim_end().to_owned())
}

/// Drops input up to and including the next newline.
async fn skip_line(reader: &mut (impl AsyncBufRead + Unpin)) {
    loop {
        let Ok(chunk) = reader.fill_buf().await else {
            return;
        };
        if chunk.is_empty() {
            return;
        }
        let (n, found) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        reader.consume(n);
        if found {
            return;
        }
    }
}

/// Starts yt-dlp. A program that was just written, by `yt-dlp -U` or a test, can be busy for a
/// moment, so that is tried again.
pub(super) async fn spawn(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 5 => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            r => return r,
        }
    }
}

pub(super) fn command(program: &Program, args: Vec<OsString>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(&program.path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = child_path() {
        cmd.env("PATH", path);
    }
    // A console program started from a GUI app would open a console window.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    Tree::prepare(&mut cmd);
    cmd
}

/// Downloads `url`. A YouTube video that asks for a sign-in is tried again with the browser the
/// member picked, once, if they picked one. Cookies are never read on the first run.
pub(super) async fn download(
    program: &Program,
    url: &MediaUrl,
    opts: &FetchOptions,
    progress: &mut (impl FnMut(&Progress) + Send),
) -> Result<Fetched, FetchError> {
    match run(program, url, opts, None, progress).await {
        Err(FetchError::NeedSignIn) => match opts.sign_in {
            Some(browser) => run(program, url, opts, Some(browser), progress).await,
            None => Err(FetchError::NeedSignIn),
        },
        r => r,
    }
}

async fn run(
    program: &Program,
    url: &MediaUrl,
    opts: &FetchOptions,
    cookies: Option<Browser>,
    progress: &mut (impl FnMut(&Progress) + Send),
) -> Result<Fetched, FetchError> {
    let mut cmd = command(program, args(url.as_str(), program.deno(), cookies));
    let mut child = spawn(&mut cmd)
        .await
        .map_err(|e| FetchError::YtDlp(format!("cannot start it: {e}")))?;
    // Declared after `child`, so on an early return it ends the tree before `child` is dropped.
    let tree = Tree::new(child.id());
    let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(FetchError::YtDlp("no output pipes".into()));
    };
    let (meta_tx, mut meta_rx) = mpsc::channel(1);
    // Ends on its own once yt-dlp exits or is killed and the pipe closes.
    let stderr_task = tokio::spawn(read_stderr(stderr, meta_tx));
    let file = temp_file()?;
    let mut out = tokio::fs::File::from_std(file.as_file().try_clone()?);
    let mut buf = vec![0u8; 64 * 1024];
    let (mut bytes, mut meta, mut meta_open) = (0u64, None::<Meta>, true);
    loop {
        tokio::select! {
            m = meta_rx.recv(), if meta_open => match m {
                Some(m) => {
                    check(&m, opts.max_bytes)?;
                    progress(&Progress { title: m.title.clone(), bytes });
                    meta = Some(m);
                }
                None => meta_open = false,
            },
            n = stdout.read(&mut buf) => {
                let n = n?;
                if n == 0 {
                    break;
                }
                bytes += n as u64;
                if bytes > opts.max_bytes {
                    return Err(FetchError::TooLarge);
                }
                out.write_all(&buf[..n]).await?;
                let title = meta.as_ref().and_then(|m| m.title.clone());
                progress(&Progress { title, bytes });
            }
        }
    }
    out.flush().await?;
    drop(out);
    let status = child.wait().await?;
    tree.exited();
    let said = stderr_task.await.unwrap_or_default();
    // A short download can end before its metadata line was read. Its title still reaches the
    // progress callback, as it would have during the download.
    if let Ok(m) = meta_rx.try_recv() {
        check(&m, opts.max_bytes)?;
        progress(&Progress {
            title: m.title.clone(),
            bytes,
        });
        meta = Some(m);
    }
    if !status.success() || bytes == 0 {
        if status.success() && said.error.is_none() {
            return Err(FetchError::Empty);
        }
        return Err(failure(
            said,
            status.code(),
            program.deno().is_some(),
            url.is_youtube(),
            cookies,
        ));
    }
    let meta = meta.unwrap_or_default();
    Ok(Fetched {
        file: TempDownload::new(file.into_temp_path()),
        ext: meta.ext,
        title: meta.title,
        artist: meta.artist,
        fallback_title: url.fallback_title(),
        origin: url.origin(),
        duration_ms: meta.duration_ms,
    })
}

/// Why a download with the browser's sign-in failed. The member reads only these words: on
/// such a run yt-dlp's own text can name the account or the path of the cookie store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFailure {
    CookiesUnread,
    NotSignedIn,
    Refused,
    /// The sign-in worked and the download then failed.
    Download,
}

impl SignInFailure {
    pub fn text(self, browser: Browser) -> String {
        let b = browser.label();
        match self {
            SignInFailure::CookiesUnread if browser == Browser::Firefox => format!(
                "yt-dlp could not read {b}'s cookies. Check that {b} is installed and has been opened on this computer, or pick another browser in Settings, Library, YouTube links."
            ),
            SignInFailure::CookiesUnread => format!(
                "yt-dlp could not read {b}'s cookies. A browser can lock or encrypt them, as Chrome often does on Windows. Pick Firefox in Settings, Library, YouTube links, and sign in to YouTube there."
            ),
            SignInFailure::NotSignedIn => format!(
                "YouTube still asks for a sign-in. Sign in to YouTube in {b} with an account that may watch this video, then add the link again."
            ),
            SignInFailure::Refused => format!(
                "YouTube did not play this video for your account in {b}. The account may not be allowed to watch it."
            ),
            SignInFailure::Download => format!(
                "{b}'s sign-in worked, but the download did not finish. Add the link again."
            ),
        }
    }
}

/// The error for a run that failed, from what yt-dlp wrote.
fn failure(
    said: Said,
    code: Option<i32>,
    with_deno: bool,
    youtube: bool,
    cookies: Option<Browser>,
) -> FetchError {
    let error = said
        .error
        .as_deref()
        .map(|e| e.trim_start_matches("ERROR:").trim());
    let plain = |said: Said| FetchError::YtDlp(message(said.error, said.warning, code, with_deno));
    if error.is_some_and(|e| e.contains(NO_FORMAT)) {
        return plain(said);
    }
    let asks = error.is_some_and(|e| {
        let e = e.to_ascii_lowercase();
        e.contains("sign in") || e.contains("--cookies")
    });
    let Some(browser) = cookies else {
        return if youtube && asks {
            FetchError::NeedSignIn
        } else {
            plain(said)
        };
    };
    let why = if said.found {
        SignInFailure::Download
    } else if error.is_none_or(|e| !e.starts_with("[youtube")) || (asks && said.undecrypted) {
        SignInFailure::CookiesUnread
    } else if asks {
        SignInFailure::NotSignedIn
    } else {
        SignInFailure::Refused
    };
    FetchError::SignIn(why, browser)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(a: Vec<OsString>) -> Vec<String> {
        a.into_iter().map(|s| s.into_string().unwrap()).collect()
    }

    #[test]
    fn the_url_is_one_argument_after_the_fixed_ones() {
        let url = "https://www.youtube.com/watch?v=a&list=b;rm -rf ~";
        let a = strings(args(url, None, None));
        assert_eq!(a[a.len() - 2..], ["--".to_string(), url.to_string()]);
        assert_eq!(a.iter().filter(|s| *s == "--").count(), 1);
        for flag in ["--ignore-config", "--no-playlist", "--no-simulate"] {
            assert!(a.iter().any(|s| s == flag), "{flag}");
        }
        assert!(
            !a.iter().any(|s| s.contains("js-runtimes")),
            "a user's yt-dlp may predate it"
        );
        let o = a.iter().position(|s| s == "-o").unwrap();
        assert_eq!(a[o + 1], "-", "media goes to stdout");
        let f = a.iter().position(|s| s == "-f").unwrap();
        assert!(
            a[f + 1].starts_with("ba[ext=m4a][protocol^=http]/"),
            "{}",
            a[f + 1]
        );
        assert!(a[f + 1].ends_with("/ba/b"), "{}", a[f + 1]);
        let p = a.iter().position(|s| s == "--print").unwrap();
        assert!(
            a[p + 1].starts_with("video:audiomosh-meta %(.{title,"),
            "{}",
            a[p + 1]
        );
    }

    #[test]
    fn the_managed_ytdlp_runs_scripts_on_the_managed_deno_only() {
        let url = "https://youtu.be/abc";
        let deno =
            Path::new(r"C:\Users\Ada Lovelace\AppData\Local\dev.audiomosh.desktop\tools\deno.exe");
        let a = strings(args(url, Some(deno), None));
        let without = strings(args(url, None, None));
        assert_eq!(a.len(), without.len() + 3);
        let r = a.iter().position(|s| s == "--no-js-runtimes").unwrap();
        assert_eq!(a[r + 1], "--js-runtimes");
        assert_eq!(
            a[r + 2],
            format!("deno:{}", deno.display()),
            "one argument, spaces and all"
        );
        assert_eq!(
            a[a.len() - 2..],
            ["--".to_string(), url.to_string()],
            "the URL stays last"
        );
        assert!(r < a.len() - 2);
    }

    #[test]
    fn metadata_is_read_leniently_and_titles_are_cleaned() {
        let m = parse_meta(&format!(
            r#"{META}{{"title": "Song\u202e\u0007 name", "artist": " The\u0007 Band ", "duration": 212.5, "ext": "M4A", "filesize": 3500000}}"#
        ))
        .unwrap();
        assert_eq!(
            m,
            Meta {
                title: Some("Song name".into()),
                artist: Some("The Band".into()),
                duration_ms: Some(212_500),
                live: false,
                playlist: false,
                size: Some(3_500_000),
                ext: Some("m4a".into()),
            }
        );
        let long = format!(r#"{META}{{"title": "{}"}}"#, "é".repeat(300));
        let t = parse_meta(&long).unwrap().title.unwrap();
        assert_eq!(t.chars().count(), MAX_TITLE_CHARS);
        let label: String = t.chars().take(mosh_core::wire::MAX_LABEL_CHARS).collect();
        assert!(mosh_core::wire::valid_label(&label));
        let odd = parse_meta(&format!(
            r#"{META}{{"title": "\u2028", "duration": null, "is_live": true, "playlist_index": 1, "filesize_approx": 9e9, "ext": "../x"}}"#
        ))
        .unwrap();
        assert_eq!((odd.title, odd.artist), (None, None));
        assert_eq!(
            (odd.live, odd.playlist, odd.size),
            (true, true, Some(9_000_000_000))
        );
        assert_eq!((odd.duration_ms, odd.ext), (None, None));
        assert_eq!(parse_meta(r#"{"title": "x"}"#), None, "no marker");
        assert_eq!(parse_meta("WARNING: audiomosh-meta {}"), None);
        assert_eq!(parse_meta(&format!("{META}not json")), None);
    }

    #[test]
    fn live_playlists_and_big_files_are_refused() {
        let ok = Meta::default();
        assert!(check(&ok, 10).is_ok());
        let live = Meta {
            live: true,
            ..Meta::default()
        };
        assert!(matches!(check(&live, 10), Err(FetchError::Live)));
        let list = Meta {
            playlist: true,
            ..Meta::default()
        };
        assert!(matches!(check(&list, 10), Err(FetchError::Playlist)));
        let big = Meta {
            size: Some(11),
            ..Meta::default()
        };
        assert!(matches!(check(&big, 10), Err(FetchError::TooLarge)));
        let webm = Meta {
            ext: Some("webm".into()),
            ..Meta::default()
        };
        assert!(matches!(check(&webm, 10), Err(FetchError::Undecodable)));
    }

    #[tokio::test]
    async fn a_long_stderr_line_is_cut_and_its_rest_dropped() {
        let mut input = vec![b'x'; MAX_LINE as usize + 100];
        input.extend_from_slice(b"ERROR: not a line of its own\n");
        input.extend_from_slice(b"WARNING: a real one\n");
        input.extend_from_slice(META.as_bytes());
        input.extend_from_slice(b"{\"title\": \"T\"}\n");
        let (tx, mut rx) = mpsc::channel(1);
        let said = read_stderr(&input[..], tx).await;
        assert_eq!(said.error, None);
        assert_eq!(said.warning.as_deref(), Some("WARNING: a real one"));
        assert_eq!(rx.recv().await.unwrap().title.as_deref(), Some("T"));
    }

    #[tokio::test]
    async fn a_long_last_line_still_counts() {
        let mut input = b"ERROR: ".to_vec();
        input.resize(MAX_LINE as usize + 100, b'x');
        let (tx, _rx) = mpsc::channel(1);
        let said = read_stderr(&input[..], tx).await;
        assert!(said.error.is_some_and(|e| e.starts_with("ERROR: xxx")));
    }

    #[test]
    fn messages_hide_queries_and_explain_missing_formats() {
        let e = message(
            Some("ERROR: Unsupported URL: https://x.test/p?token=s3cret".into()),
            None,
            Some(1),
            false,
        );
        assert_eq!(e, "Unsupported URL: https://x.test/p?…");
        let missing = Some("ERROR: [youtube] a: Requested format is not available".to_owned());
        let f = message(missing.clone(), None, Some(1), false);
        assert!(f.contains("installing Deno"), "{f}");
        // AudioMosh's own copy runs with Deno, so the hint would mislead.
        let f = message(missing, None, Some(1), true);
        assert!(
            f.starts_with("the site offers no format") && !f.contains("Deno"),
            "{f}"
        );
        assert_eq!(
            message(None, None, Some(2), false),
            "it stopped with exit code 2"
        );
        assert_eq!(
            message(None, Some("WARNING: slow".into()), Some(1), false),
            "slow"
        );
    }

    const ASKS_AGE: &str = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm your age. This video may be inappropriate for some users. Use --cookies-from-browser or --cookies for the authentication. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp  for how to manually pass cookies.";
    const ASKS_BOT: &str = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm you\u{2019}re not a bot. Use --cookies-from-browser or --cookies for the authentication.";
    const NO_DB: &str =
        "ERROR: could not find firefox cookies database in /home/alice/.mozilla/firefox";
    const PRIVATE: &str = "ERROR: [youtube] dQw4w9WgXcQ: Video unavailable. This video is private";

    fn said(error: Option<&str>, warning: Option<&str>, undecrypted: bool) -> Said {
        Said {
            error: error.map(String::from),
            warning: warning.map(String::from),
            undecrypted,
            found: false,
        }
    }

    fn failed(s: Said, youtube: bool, cookies: Option<Browser>) -> FetchError {
        failure(s, Some(1), false, youtube, cookies)
    }

    #[test]
    fn the_browser_is_two_adjacent_arguments_before_the_url() {
        let url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let without = strings(args(url, None, None));
        assert!(!without.iter().any(|s| s.contains("cookies")));
        for b in Browser::ALL {
            let a = strings(args(url, None, Some(b)));
            assert_eq!(a.len(), without.len() + 2);
            assert_eq!(
                a.iter().filter(|s| *s == "--cookies-from-browser").count(),
                1
            );
            let c = a
                .iter()
                .position(|s| s == "--cookies-from-browser")
                .unwrap();
            assert_eq!(a[c + 1], b.arg());
            assert_eq!(a.iter().filter(|s| *s == "--").count(), 1);
            assert_eq!(a[a.len() - 2..], ["--".to_string(), url.to_string()]);
            assert!(c + 1 < a.len() - 2, "before the --");
        }
    }

    #[test]
    fn a_failure_is_told_from_yt_dlps_own_lines() {
        let ff = Some(Browser::Firefox);
        // No browser: a YouTube sign-in line asks for the switch, any other line is yt-dlp's.
        for line in [ASKS_AGE, ASKS_BOT] {
            assert!(matches!(
                failed(said(Some(line), None, false), true, None),
                FetchError::NeedSignIn
            ));
        }
        assert!(matches!(
            failed(said(Some(ASKS_AGE), None, false), false, None),
            FetchError::YtDlp(_)
        ));
        assert!(matches!(
            failed(said(Some(PRIVATE), None, false), true, None),
            FetchError::YtDlp(_)
        ));
        assert!(matches!(
            failed(said(None, None, false), true, None),
            FetchError::YtDlp(_)
        ));
        let format =
            "ERROR: [youtube] a: Requested format is not available. Use --list-formats. Sign in";
        for c in [None, ff] {
            let FetchError::YtDlp(m) = failed(said(Some(format), None, false), true, c) else {
                panic!("expected yt-dlp's own text");
            };
            assert!(m.starts_with("the site offers no format"), "{m}");
        }
        // With a browser: never yt-dlp's text.
        let got = |s| failed(s, true, ff);
        for line in [
            NO_DB,
            "ERROR: could not find chrome cookies database in \"/home/alice/.config/google-chrome\"",
            "ERROR: Could not copy Chrome cookie database. See  https://github.com/yt-dlp/yt-dlp/issues/7271  for more info",
            "ERROR: Failed to decrypt with DPAPI. See  https://github.com/yt-dlp/yt-dlp/issues/10927  for more info",
            "ERROR: [Errno 1] Operation not permitted: '/Users/alice/Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies'",
        ] {
            assert!(
                matches!(
                    got(said(Some(line), None, false)),
                    FetchError::SignIn(SignInFailure::CookiesUnread, Browser::Firefox)
                ),
                "{line}"
            );
        }
        assert!(matches!(
            got(said(None, None, false)),
            FetchError::SignIn(SignInFailure::CookiesUnread, _)
        ));
        let warn = "WARNING: cannot decrypt v10 cookies: no key found";
        assert!(matches!(
            got(said(Some(ASKS_AGE), Some(warn), true)),
            FetchError::SignIn(SignInFailure::CookiesUnread, _)
        ));
        assert!(matches!(
            got(said(Some(ASKS_AGE), None, false)),
            FetchError::SignIn(SignInFailure::NotSignedIn, _)
        ));
        assert!(matches!(
            got(said(Some(PRIVATE), None, false)),
            FetchError::SignIn(SignInFailure::Refused, _)
        ));
        assert!(matches!(
            failed(said(Some(PRIVATE), None, true), true, Some(Browser::Chrome)),
            FetchError::SignIn(SignInFailure::Refused, Browser::Chrome)
        ));
        // Once yt-dlp found the video, the cookies were read: the download is what failed.
        let cut = "ERROR: unable to download video data: HTTP Error 403: Forbidden";
        for line in [Some(cut), Some(ASKS_AGE), None] {
            let found = Said {
                found: true,
                ..said(line, None, true)
            };
            assert!(
                matches!(
                    got(found),
                    FetchError::SignIn(SignInFailure::Download, Browser::Firefox)
                ),
                "{line:?}"
            );
        }
        let found = Said {
            found: true,
            ..said(Some(cut), None, false)
        };
        assert!(matches!(failed(found, true, None), FetchError::YtDlp(_)));
    }

    #[test]
    fn a_sign_in_text_names_the_browser_and_holds_no_path_or_link() {
        for b in Browser::ALL {
            for why in [
                SignInFailure::CookiesUnread,
                SignInFailure::NotSignedIn,
                SignInFailure::Refused,
                SignInFailure::Download,
            ] {
                let t = why.text(b);
                for bad in ["/", "\\", "--", "http"] {
                    assert!(!t.contains(bad), "{t}");
                }
                assert!(t.contains(b.label()), "{t}");
                assert_eq!(FetchError::SignIn(why, b).to_string(), t);
            }
        }
    }

    #[tokio::test]
    async fn only_a_line_about_the_cookie_store_marks_cookies_undecrypted() {
        let read = |text: &'static str| async move {
            let (tx, _rx) = mpsc::channel(1);
            read_stderr(text.as_bytes(), tx).await
        };
        for line in [
            "WARNING: cannot decrypt v10 cookies: no key found\n",
            "WARNING: cannot decrypt v11 cookies: no key found\n",
            "WARNING: failed to decrypt cookie (AES-GCM) because the MAC check failed. Possibly the key is wrong?\n",
            "ERROR: Failed to decrypt with DPAPI. See  https://github.com/yt-dlp/yt-dlp/issues/10927\n",
        ] {
            assert!(read(line).await.undecrypted, "{line}");
        }
        for line in [
            "WARNING: [youtube] x: Some formats are hidden. Cannot decrypt the signature\n",
            "ERROR: [youtube] x: decrypt failed\n",
            "WARNING: slow\n",
        ] {
            let said = read(line).await;
            assert!(!said.undecrypted && !said.found, "{line}");
        }
        assert!(read("audiomosh-meta {\"title\": \"T\"}\n").await.found);
    }

    #[test]
    fn a_program_is_found_only_in_absolute_folders() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let prog = bin.join(PROGRAM);
        std::fs::write(&prog, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                find_program(PROGRAM, Some(bin.as_os_str()), &[]),
                None,
                "not executable"
            );
            std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([PathBuf::from("bin"), bin.clone()]).unwrap();
        assert_eq!(find_program(PROGRAM, Some(&path), &[]), Some(prog.clone()));
        let relative = std::env::join_paths([PathBuf::from("bin")]).unwrap();
        assert_eq!(find_program(PROGRAM, Some(&relative), &[]), None);
        assert_eq!(
            find_program(PROGRAM, None, std::slice::from_ref(&bin)),
            Some(prog)
        );
        assert_eq!(find_program(PROGRAM, None, &[]), None);
    }
}

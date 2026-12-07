//! Release files, from GitHub only: HTTPS to github.com for the two repositories, and redirects
//! only to the hosts GitHub serves release files from.

use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::header::{CONTENT_LENGTH, LOCATION};
use reqwest::redirect::{Action, Attempt, Policy};
use ring::digest;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::ToolsError;
use super::release::{Repo, valid_tag};
use crate::fetch::http::{net_text, tls_client};

/// Where the downloads start.
const GITHUB: &str = "github.com";
/// Where github.com sends release downloads. `objects.` served them until 2025.
const ASSET_HOSTS: &[&str] = &[
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const MAX_REDIRECTS: usize = 5;
/// Finding the latest release is one small request.
const TAG_TIMEOUT: Duration = Duration::from_secs(30);
/// One file, at most. The largest, Deno's zip, is about 45 MB.
pub(super) const FILE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Names a temporary file in the managed folder, so a leftover from a crash is found again.
pub(super) const TEMP_PREFIX: &str = ".download-";

/// Where release files come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// GitHub. `proxy` honors `HTTPS_PROXY` and friends.
    GitHub { proxy: bool },
    /// A folder that stands in for GitHub, for tests and the debug-only e2e hook: `<repo>/latest`
    /// holds the tag, `<repo>/<file>` each release file, where `<repo>` is `yt-dlp` or `deno`,
    /// and `trusted.key` the key that signs its yt-dlp checksums. A release build never uses it.
    Dir(PathBuf),
}

fn dir_name(repo: Repo) -> &'static str {
    match repo {
        Repo::YtDlp => "yt-dlp",
        Repo::Deno => "deno",
    }
}

/// True for the URLs a release download may visit: HTTPS, the default port, github.com or a
/// release file host, and on github.com only this repository's release downloads.
fn allowed(url: &Url, repo: Repo) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() {
        return false;
    }
    if host == GITHUB {
        return url
            .path()
            .starts_with(&format!("/{}/releases/download/", repo.slug()));
    }
    ASSET_HOSTS.contains(&host)
}

fn release_url(repo: Repo, tag: &str, file: &str) -> Result<Url, ToolsError> {
    let url = format!(
        "https://{GITHUB}/{}/releases/download/{tag}/{file}",
        repo.slug()
    );
    Url::parse(&url).map_err(|_| ToolsError::Release(repo.name(), "bad file name".into()))
}

fn network(e: reqwest::Error) -> ToolsError {
    if e.is_timeout() {
        ToolsError::Timeout
    } else {
        ToolsError::Network(net_text(e))
    }
}

/// The tag of the latest release. github.com answers `/releases/latest` with a redirect to
/// `/releases/tag/<tag>`, which names it without the rate-limited API.
pub(super) async fn latest_tag(source: &Source, repo: Repo) -> Result<String, ToolsError> {
    let tag = match source {
        Source::Dir(dir) => {
            let path = dir.join(dir_name(repo)).join("latest");
            tokio::fs::read_to_string(&path).await?.trim().to_owned()
        }
        Source::GitHub { proxy } => {
            let client = tls_client(*proxy, Policy::none()).map_err(ToolsError::Network)?;
            let page = format!("https://{GITHUB}/{}/releases/latest", repo.slug());
            let resp = tokio::time::timeout(TAG_TIMEOUT, client.get(&page).send())
                .await
                .map_err(|_| ToolsError::Timeout)?
                .map_err(network)?;
            if !resp.status().is_redirection() {
                return Err(ToolsError::Status(resp.status().as_u16(), page));
            }
            let to = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|l| Url::parse(&page).ok()?.join(l).ok());
            tag_of(to.as_ref(), repo)
                .ok_or_else(|| ToolsError::Release(repo.name(), "no latest release".into()))?
        }
    };
    if !valid_tag(&tag) {
        return Err(ToolsError::Release(
            repo.name(),
            "the latest release is not a plain version".into(),
        ));
    }
    Ok(tag)
}

/// The tag in `https://github.com/<repo>/releases/tag/<tag>`.
fn tag_of(url: Option<&Url>, repo: Repo) -> Option<String> {
    let url = url?;
    if url.scheme() != "https" || url.host_str() != Some(GITHUB) || url.port().is_some() {
        return None;
    }
    let prefix = format!("/{}/releases/tag/", repo.slug());
    let tag = url.path().strip_prefix(&prefix)?;
    valid_tag(tag).then(|| tag.to_owned())
}

/// A response body, or a file standing in for one.
enum Body {
    Http(reqwest::Response),
    File(tokio::fs::File, Vec<u8>),
}

impl Body {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ToolsError> {
        match self {
            Body::Http(r) => Ok(r.chunk().await.map_err(network)?.map(|b| b.to_vec())),
            Body::File(f, buf) => {
                let n = f.read(buf).await?;
                Ok((n > 0).then(|| buf[..n].to_vec()))
            }
        }
    }
}

/// Opens a release file and returns its body and declared size.
async fn open(
    source: &Source,
    repo: Repo,
    tag: &str,
    file: &str,
) -> Result<(Body, Option<u64>), ToolsError> {
    // A file name from the release tables: no folders, nothing to escape.
    if file.is_empty()
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        || file.starts_with('.')
        || !valid_tag(tag)
    {
        return Err(ToolsError::Release(repo.name(), "bad file name".into()));
    }
    match source {
        Source::Dir(dir) => {
            let path = dir.join(dir_name(repo)).join(file);
            match tokio::fs::File::open(&path).await {
                Ok(f) => {
                    let len = f.metadata().await?.len();
                    Ok((Body::File(f, vec![0; 64 * 1024]), Some(len)))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Err(ToolsError::Status(404, file.to_owned()))
                }
                Err(e) => Err(e.into()),
            }
        }
        Source::GitHub { proxy } => {
            let url = release_url(repo, tag, file)?;
            let policy = Policy::custom(move |a: Attempt<'_>| -> Action {
                if a.previous().len() > MAX_REDIRECTS {
                    a.error("too many redirects")
                } else if allowed(a.url(), repo) {
                    a.follow()
                } else {
                    a.error("GitHub redirected outside its release file hosts")
                }
            });
            let client = tls_client(*proxy, policy).map_err(ToolsError::Network)?;
            let resp = client.get(url).send().await.map_err(network)?;
            // The policy refuses every other host, so a redirect handed back goes nowhere.
            if !resp.status().is_success() || !allowed(resp.url(), repo) {
                return Err(ToolsError::Status(resp.status().as_u16(), file.to_owned()));
            }
            let len = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()?.parse().ok());
            Ok((Body::Http(resp), len))
        }
    }
}

/// A small release file, such as a checksum list, in memory.
pub(super) async fn small(
    source: &Source,
    repo: Repo,
    tag: &str,
    file: &str,
    max: u64,
) -> Result<Vec<u8>, ToolsError> {
    let work = async {
        let (mut body, len) = open(source, repo, tag, file).await?;
        if len.is_some_and(|n| n > max) {
            return Err(ToolsError::TooLarge(file.to_owned()));
        }
        let mut out = Vec::new();
        while let Some(chunk) = body.chunk().await? {
            out.extend_from_slice(&chunk);
            if out.len() as u64 > max {
                return Err(ToolsError::TooLarge(file.to_owned()));
            }
        }
        Ok(out)
    };
    tokio::time::timeout(TAG_TIMEOUT, work)
        .await
        .map_err(|_| ToolsError::Timeout)?
}

/// A downloaded or unpacked file, verified or not yet, in a temporary file in the managed
/// folder. Dropping it deletes the file, so a failed check or a cancel leaves nothing.
pub(super) struct Staged {
    pub file: tempfile::NamedTempFile,
    pub sha256: [u8; 32],
}

pub(super) fn temp_in(dir: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempfile_in(dir)
}

/// A release file, streamed to a temporary file in `dir` and hashed on the way. `progress`
/// hears the bytes so far and the declared size.
pub(super) async fn to_file(
    source: &Source,
    repo: Repo,
    tag: &str,
    file: &str,
    max: u64,
    dir: &Path,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<Staged, ToolsError> {
    let work = async {
        let (mut body, len) = open(source, repo, tag, file).await?;
        if len.is_some_and(|n| n > max) {
            return Err(ToolsError::TooLarge(file.to_owned()));
        }
        let temp = temp_in(dir)?;
        let mut out = tokio::fs::File::from_std(temp.as_file().try_clone()?);
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut bytes = 0u64;
        progress(0, len);
        while let Some(chunk) = body.chunk().await? {
            bytes += chunk.len() as u64;
            if bytes > max {
                return Err(ToolsError::TooLarge(file.to_owned()));
            }
            hash.update(&chunk);
            out.write_all(&chunk).await?;
            progress(bytes, len);
        }
        out.flush().await?;
        out.sync_all().await?;
        let sha256 = hash
            .finish()
            .as_ref()
            .try_into()
            .expect("SHA-256 is 32 bytes");
        Ok(Staged { file: temp, sha256 })
    };
    tokio::time::timeout(FILE_TIMEOUT, work)
        .await
        .map_err(|_| ToolsError::Timeout)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn downloads_stay_on_github_release_hosts() {
        let y = Repo::YtDlp;
        assert!(allowed(
            &url("https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp_linux"),
            y
        ));
        assert!(allowed(
            &url(
                "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sig=x"
            ),
            y
        ));
        assert!(allowed(&url("https://objects.githubusercontent.com/x"), y));
        for bad in [
            "http://github.com/yt-dlp/yt-dlp/releases/download/1/yt-dlp_linux",
            "https://github.com:8443/yt-dlp/yt-dlp/releases/download/1/yt-dlp_linux",
            "https://github.com/denoland/deno/releases/download/v1/deno.zip",
            "https://github.com/evil/yt-dlp/releases/download/1/yt-dlp_linux",
            "https://github.com/yt-dlp/yt-dlp/archive/main.zip",
            "https://raw.githubusercontent.com/yt-dlp/yt-dlp/master/yt-dlp",
            "https://release-assets.githubusercontent.com.evil.test/x",
            "https://evil.test/github.com/yt-dlp/yt-dlp/releases/download/1/x",
            "https://user@release-assets.githubusercontent.com/x",
            "file:///etc/passwd",
        ] {
            assert!(!allowed(&url(bad), y), "{bad}");
        }
        assert!(allowed(
            &url(
                "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-unknown-linux-gnu.zip"
            ),
            Repo::Deno
        ));
    }

    #[test]
    fn the_latest_tag_comes_from_the_release_redirect() {
        let y = Repo::YtDlp;
        let tag = |s: &str| tag_of(Some(&url(s)), y);
        assert_eq!(
            tag("https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.06").as_deref(),
            Some("2026.12.06")
        );
        assert_eq!(
            tag_of(
                Some(&url("https://github.com/denoland/deno/releases/tag/v2.9.8")),
                Repo::Deno
            )
            .as_deref(),
            Some("v2.9.8")
        );
        assert_eq!(tag("https://github.com/yt-dlp/yt-dlp/releases"), None);
        assert_eq!(
            tag("https://github.com/yt-dlp/yt-dlp/releases/tag/nightly"),
            None
        );
        assert_eq!(
            tag("https://github.com/yt-dlp/yt-dlp/releases/tag/1/../../x"),
            None
        );
        assert_eq!(
            tag("https://evil.test/yt-dlp/yt-dlp/releases/tag/2026.12.06"),
            None
        );
        assert_eq!(
            tag("http://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.06"),
            None
        );
        assert_eq!(tag_of(None, y), None);
    }

    #[test]
    fn release_urls_are_built_from_fixed_parts() {
        assert_eq!(
            release_url(Repo::Deno, "v2.9.8", "deno-x86_64-pc-windows-msvc.zip")
                .unwrap()
                .as_str(),
            "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip"
        );
    }

    #[tokio::test]
    async fn a_folder_source_refuses_paths_and_reports_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let src = Source::Dir(dir.path().to_owned());
        std::fs::create_dir(dir.path().join("yt-dlp")).unwrap();
        std::fs::write(dir.path().join("yt-dlp/latest"), "2026.12.06\n").unwrap();
        std::fs::write(dir.path().join("yt-dlp/SHA2-256SUMS"), "x".repeat(10)).unwrap();
        assert_eq!(latest_tag(&src, Repo::YtDlp).await.unwrap(), "2026.12.06");
        for bad in ["../latest", "a/b", ".hidden", "", "x y"] {
            let r = small(&src, Repo::YtDlp, "2026.12.06", bad, 100).await;
            assert!(matches!(r, Err(ToolsError::Release(..))), "{bad}");
        }
        let r = small(&src, Repo::YtDlp, "2026.12.06", "nope", 100).await;
        assert!(matches!(r, Err(ToolsError::Status(404, _))));
        let r = small(&src, Repo::YtDlp, "2026.12.06", "SHA2-256SUMS", 9).await;
        assert!(matches!(r, Err(ToolsError::TooLarge(_))));
        let out = tempfile::tempdir().unwrap();
        let mut seen = Vec::new();
        let s = to_file(
            &src,
            Repo::YtDlp,
            "2026.12.06",
            "SHA2-256SUMS",
            100,
            out.path(),
            &mut |b, t| seen.push((b, t)),
        )
        .await
        .unwrap();
        assert_eq!(seen.last(), Some(&(10, Some(10))));
        assert_eq!(
            super::super::release::hex(&s.sha256),
            super::super::release::hex(digest::digest(&digest::SHA256, b"xxxxxxxxxx").as_ref())
        );
        let r = to_file(
            &src,
            Repo::YtDlp,
            "2026.12.06",
            "SHA2-256SUMS",
            9,
            out.path(),
            &mut |_, _| {},
        )
        .await;
        assert!(matches!(r, Err(ToolsError::TooLarge(_))));
        drop(s);
        assert_eq!(
            std::fs::read_dir(out.path()).unwrap().count(),
            0,
            "temp files are gone"
        );
        std::fs::write(dir.path().join("yt-dlp/latest"), "v2.6.0-rc.1").unwrap();
        assert!(matches!(
            latest_tag(&src, Repo::YtDlp).await,
            Err(ToolsError::Release(..))
        ));
    }
}

//! Direct downloads of media files over http and https.

use std::sync::Arc;

use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, LOCATION};
use tokio::io::AsyncWriteExt;

use super::{
    CONNECT_TIMEOUT, FetchError, FetchOptions, Fetched, MediaUrl, Progress, READ_TIMEOUT,
    TempDownload, extension, temp_file,
};

/// A chain longer than this is a loop or a tracker, not a file.
const MAX_REDIRECTS: usize = 5;
const NOT_HTTP: &str = "the server redirected to a link that is not http or https";

fn client(opts: &FetchOptions) -> Result<reqwest::Client, FetchError> {
    tls_client(opts.proxy, reqwest::redirect::Policy::custom(redirect)).map_err(FetchError::Network)
}

/// An HTTP/1.1 client over `rustls` with the platform's certificate verifier, the client every
/// download in the engine uses. `proxy` honors `HTTPS_PROXY` and friends.
pub(crate) fn tls_client(
    proxy: bool,
    redirect: reqwest::redirect::Policy,
) -> Result<reqwest::Client, String> {
    // The provider iroh uses. Its post-quantum successor needs aws-lc-rs and a C toolchain.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|b| {
            use rustls_platform_verifier::BuilderVerifierExt;
            b.with_platform_verifier()
        })
        .map_err(|e| format!("TLS setup: {e}"))?
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut b = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .user_agent(concat!("AudioMosh/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT);
    if !proxy {
        b = b.no_proxy();
    }
    b.build().map_err(|e| e.to_string())
}

/// Follows a redirect only to http or https, and never from https down to http, at most
/// `MAX_REDIRECTS` times. reqwest alone would hand back a redirect to `file:` as the response.
fn redirect(attempt: reqwest::redirect::Attempt<'_>) -> reqwest::redirect::Action {
    let to = attempt.url().scheme();
    let secure = attempt.previous().iter().any(|u| u.scheme() == "https");
    if attempt.previous().len() > MAX_REDIRECTS {
        attempt.error("too many redirects")
    } else if to != "http" && to != "https" {
        attempt.error(NOT_HTTP)
    } else if secure && to == "http" {
        attempt.error("the server redirected from https to plain http")
    } else {
        attempt.follow()
    }
}

/// A server that sends a page instead of media. Without a content type, give it the benefit of
/// the doubt: the decoder refuses what is not audio.
fn is_media(headers: &HeaderMap) -> bool {
    let Some(t) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let t = t.trim().to_ascii_lowercase();
    t.starts_with("audio/")
        || t.starts_with("video/")
        || t.starts_with("application/ogg")
        || t.starts_with("application/octet-stream")
}

/// The error and its causes without the URL: reqwest quotes it, query and all.
fn net_err(e: reqwest::Error) -> FetchError {
    FetchError::Network(net_text(e))
}

/// [`net_err`]'s words, for other callers.
pub(crate) fn net_text(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut text = e.to_string();
    let mut cause = std::error::Error::source(&e);
    while let Some(c) = cause {
        text = format!("{text}: {c}");
        cause = c.source();
    }
    super::redact_urls(&text)
}

/// Downloads `url` to a temporary file, at most `opts.max_bytes`. With `need_media`, a response
/// that is not audio or video fails with [`FetchError::NotMedia`], or
/// [`FetchError::NeedYtDlp`] when it is a web page.
pub(super) async fn download(
    url: &MediaUrl,
    opts: &FetchOptions,
    need_media: bool,
    progress: &mut (impl FnMut(&Progress) + Send),
) -> Result<Fetched, FetchError> {
    let mut resp = client(opts)?
        .get(url.as_str())
        .send()
        .await
        .map_err(net_err)?;
    let status = resp.status();
    // reqwest follows every redirect it can. One it hands back points outside http(s), or
    // nowhere.
    if status.is_redirection() {
        let why = if resp.headers().contains_key(LOCATION) {
            NOT_HTTP
        } else {
            "the server answered with a redirect that goes nowhere"
        };
        return Err(FetchError::Network(why.into()));
    }
    if !status.is_success() {
        return Err(FetchError::Status(status.as_u16()));
    }
    if need_media && !is_media(resp.headers()) {
        let html = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.to_ascii_lowercase().contains("html"));
        return Err(if html {
            FetchError::NeedYtDlp
        } else {
            FetchError::NotMedia
        });
    }
    let declared = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|n| n > opts.max_bytes) {
        return Err(FetchError::TooLarge);
    }
    // After redirects, the final URL names the file.
    let ext = extension(resp.url()).or_else(|| extension(&url.url));
    let file = temp_file()?;
    let mut out = tokio::fs::File::from_std(file.as_file().try_clone()?);
    let mut bytes = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(net_err)? {
        bytes += chunk.len() as u64;
        if bytes > opts.max_bytes {
            return Err(FetchError::TooLarge);
        }
        out.write_all(&chunk).await?;
        progress(&Progress { title: None, bytes });
    }
    if bytes == 0 {
        return Err(FetchError::Empty);
    }
    out.flush().await?;
    drop(out);
    Ok(Fetched {
        file: TempDownload::new(file.into_temp_path()),
        ext,
        title: None,
        artist: None,
        fallback_title: url.fallback_title(),
        origin: url.origin(),
        duration_ms: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn audio_video_and_untyped_responses_count_as_media() {
        let typed = |t: &str| {
            let mut h = HeaderMap::new();
            h.insert(CONTENT_TYPE, HeaderValue::from_str(t).unwrap());
            is_media(&h)
        };
        assert!(is_media(&HeaderMap::new()));
        for t in [
            "audio/mpeg",
            "Audio/Ogg",
            "video/mp4",
            "application/ogg",
            "application/octet-stream",
        ] {
            assert!(typed(t), "{t}");
        }
        for t in ["text/html; charset=utf-8", "application/json", "image/png"] {
            assert!(!typed(t), "{t}");
        }
    }
}

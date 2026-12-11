//! The browsers yt-dlp can read a YouTube sign-in from.

use serde::{Deserialize, Serialize};

/// A browser yt-dlp reads cookies from. Its name is the whole value of
/// `--cookies-from-browser`. yt-dlp also takes a keyring, a profile path and a container in
/// that value, so it is only ever one of these names, never text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Browser {
    Firefox,
    Brave,
    Chrome,
    Chromium,
    Edge,
    Opera,
    Safari,
    Vivaldi,
    Whale,
}

impl Browser {
    pub const ALL: [Browser; 9] = [
        Browser::Firefox,
        Browser::Brave,
        Browser::Chrome,
        Browser::Chromium,
        Browser::Edge,
        Browser::Opera,
        Browser::Safari,
        Browser::Vivaldi,
        Browser::Whale,
    ];

    /// yt-dlp's name for it.
    pub fn arg(self) -> &'static str {
        match self {
            Browser::Firefox => "firefox",
            Browser::Brave => "brave",
            Browser::Chrome => "chrome",
            Browser::Chromium => "chromium",
            Browser::Edge => "edge",
            Browser::Opera => "opera",
            Browser::Safari => "safari",
            Browser::Vivaldi => "vivaldi",
            Browser::Whale => "whale",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Browser::Firefox => "Firefox",
            Browser::Brave => "Brave",
            Browser::Chrome => "Chrome",
            Browser::Chromium => "Chromium",
            Browser::Edge => "Edge",
            Browser::Opera => "Opera",
            Browser::Safari => "Safari",
            Browser::Vivaldi => "Vivaldi",
            Browser::Whale => "Whale",
        }
    }

    /// yt-dlp reads it on this OS: Safari on macOS only.
    pub fn here(self) -> bool {
        self != Browser::Safari || cfg!(target_os = "macos")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_name_is_yt_dlps_name_and_holds_no_separator() {
        for b in Browser::ALL {
            let json = serde_json::to_string(&b).unwrap();
            assert_eq!(json, format!("\"{}\"", b.arg()));
            assert_eq!(serde_json::from_str::<Browser>(&json).unwrap(), b);
            assert!(b.arg().bytes().all(|c| c.is_ascii_lowercase()), "{b:?}");
        }
        assert_eq!(Browser::ALL[0], Browser::Firefox);
    }

    #[test]
    fn only_safari_depends_on_the_os() {
        for b in Browser::ALL.into_iter().filter(|b| *b != Browser::Safari) {
            assert!(b.here());
        }
        assert_eq!(Browser::Safari.here(), cfg!(target_os = "macos"));
    }
}

//! The pages Settings links to. The UI names a page, never a URL, so it cannot open anything
//! else, and it gets no permission for the opener plugin's own commands.

use serde::Deserialize;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::commands::Res;
use crate::update::Channel;

const REPO: &str = "https://github.com/OneEyeTurner/AudioMosh";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    /// Where this channel's builds are published.
    Releases,
    /// The newest release of AudioMosh, where AudioMosh Dev's testers go to move.
    Latest,
    Repo,
}

pub fn url(page: Page, channel: Channel) -> String {
    match (page, channel) {
        (Page::Repo, _) => REPO.to_owned(),
        (Page::Latest, _) => format!("{REPO}/releases/latest"),
        (Page::Releases, Channel::Prod) => format!("{REPO}/releases"),
        (Page::Releases, Channel::Dev) => format!("{REPO}/releases/tag/dev"),
    }
}

/// Opens `page` in the default browser.
#[tauri::command]
pub fn open_page(app: AppHandle, page: Page) -> Res<()> {
    let url = url(page, Channel::of(&app.config().identifier));
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("AudioMosh could not open your browser: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_channel_links_to_its_own_releases() {
        assert_eq!(
            url(Page::Releases, Channel::Prod),
            "https://github.com/OneEyeTurner/AudioMosh/releases"
        );
        assert_eq!(
            url(Page::Releases, Channel::Dev),
            "https://github.com/OneEyeTurner/AudioMosh/releases/tag/dev"
        );
        assert_eq!(
            url(Page::Latest, Channel::Dev),
            "https://github.com/OneEyeTurner/AudioMosh/releases/latest"
        );
        assert_eq!(
            url(Page::Repo, Channel::Dev),
            "https://github.com/OneEyeTurner/AudioMosh"
        );
    }
}

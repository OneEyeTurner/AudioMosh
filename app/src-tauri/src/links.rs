//! The pages Settings links to. The UI names a page, never a URL, so it cannot open anything
//! else, and it gets no permission for the opener plugin's own commands.

use serde::Deserialize;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::commands::Res;
use crate::settings::SettingsStore;
use crate::update::Channel;

const REPO: &str = "https://github.com/OneEyeTurner/AudioMosh";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    /// Where the builds of the channel the user follows are published.
    Releases,
    Repo,
}

pub fn url(page: Page, channel: Channel) -> String {
    match (page, channel) {
        (Page::Repo, _) => REPO.to_owned(),
        (Page::Releases, Channel::Stable) => format!("{REPO}/releases"),
        (Page::Releases, Channel::Dev) => format!("{REPO}/releases/tag/dev"),
    }
}

/// Opens `page` in the default browser.
#[tauri::command]
pub fn open_page(app: AppHandle, settings: State<'_, SettingsStore>, page: Page) -> Res<()> {
    let url = url(page, settings.get().update_channel);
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
            url(Page::Releases, Channel::Stable),
            "https://github.com/OneEyeTurner/AudioMosh/releases"
        );
        assert_eq!(
            url(Page::Releases, Channel::Dev),
            "https://github.com/OneEyeTurner/AudioMosh/releases/tag/dev"
        );
        assert_eq!(
            url(Page::Repo, Channel::Dev),
            "https://github.com/OneEyeTurner/AudioMosh"
        );
    }
}

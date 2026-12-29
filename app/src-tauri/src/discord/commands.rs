//! The Tauri glue: the commands, and the task that keeps the account up in the background. The
//! page hears `discord-account` when a sign-in ends and when the account changes on its own.

use std::time::Duration;

use mosh_engine::discord::Config;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use super::{DiscordAccount, DiscordStore, Files, Pictures, unix_ms};
use crate::commands::{Res, identity_path};
use crate::friends::Rail;
use crate::presence::DISCORD_APP_ID;
use crate::settings::SettingsStore;

/// How often the task looks for something due.
const TICK: Duration = Duration::from_secs(60);

/// Loads the account and starts its upkeep. The settings are managed by now.
pub fn setup(app: &AppHandle) {
    let page = app.clone();
    app.manage(DiscordStore::load(
        Config::production(DISCORD_APP_ID),
        Files::of(app),
        Pictures::open(app),
        identity_path(app).ok(),
        app.state::<SettingsStore>().get().friends_find_me,
        move |account| {
            let _ = page.emit("discord-account", account);
            friends_changed(&page);
        },
    ));
    friends_changed(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let store = app.state::<DiscordStore>();
        loop {
            store.upkeep(unix_ms()).await;
            store.tell_changes(unix_ms());
            // A friends list can change with nothing the page shows changing.
            friends_changed(&app);
            tokio::time::sleep(TICK).await;
        }
    });
}

/// The setting "List this device for Discord friends" was saved. The friend directory hears of a
/// change in the background.
pub fn find_me(app: &AppHandle, on: bool) {
    let Some(store) = app.try_state::<DiscordStore>() else {
        return;
    };
    if !store.set_find_me(on) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let store = app.state::<DiscordStore>();
        store.apply_find_me(unix_ms()).await;
        store.tell_changes(unix_ms());
        friends_changed(&app);
    });
}

/// The account, its pass or its friends list may have changed: the gate, the rail and the
/// profile hear it.
fn friends_changed(app: &AppHandle) {
    crate::friends_door::sync(app);
    crate::presence::sync(app);
    Rail::sync(app);
}

#[tauri::command]
pub fn discord_account(store: State<'_, DiscordStore>) -> DiscordAccount {
    store.show(unix_ms())
}

/// Resolves when the sign-in ends.
#[tauri::command]
pub async fn discord_sign_in(
    app: AppHandle,
    store: State<'_, DiscordStore>,
) -> Res<DiscordAccount> {
    let open = |url: &str| {
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    };
    let account = store.sign_in(open).await;
    friends_changed(&app);
    account
}

#[tauri::command]
pub fn discord_cancel_sign_in(store: State<'_, DiscordStore>) {
    store.cancel_sign_in();
}

#[tauri::command]
pub async fn discord_sign_out(
    app: AppHandle,
    store: State<'_, DiscordStore>,
) -> Res<DiscordAccount> {
    let account = store.sign_out().await;
    friends_changed(&app);
    Ok(account)
}

#[tauri::command]
pub async fn discord_refresh(
    app: AppHandle,
    store: State<'_, DiscordStore>,
) -> Res<DiscordAccount> {
    // A refresh can sign the account out, or change its list, and tell the page only by its
    // answer. The gate must hear of it now, not at the next tick.
    let account = store.refresh(unix_ms()).await;
    friends_changed(&app);
    Ok(account)
}

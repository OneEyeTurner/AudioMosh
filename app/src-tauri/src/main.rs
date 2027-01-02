// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chatter;
mod commands;
mod discord;
#[cfg(debug_assertions)]
mod e2e;
mod favorites;
mod files;
mod friends;
mod friends_door;
mod handoff;
mod hearing;
mod invite_link;
mod invites;
mod lasers;
mod latency;
mod levels;
mod library;
mod links;
mod log;
mod member_invite;
mod network;
mod playing;
mod presence;
mod progress;
mod recent;
mod search;
mod settings;
mod silencing;
mod tools;
mod update;
mod view;

use std::time::Duration;

use tauri::{Manager, RunEvent};

const EXIT_WAIT: Duration = Duration::from_secs(3);
/// Discord clears the presence on its own once the app's connection closes, so the explicit clear
/// gets less time than the room.
const PRESENCE_WAIT: Duration = Duration::from_secs(1);

/// `invoke_handler` replaces any earlier handler, so debug builds add their hooks to this one list.
macro_rules! handler {
    ($($extra:path),*) => {
        tauri::generate_handler![
            commands::app_info,
            commands::discord_share,
            commands::list_apps,
            commands::list_input_devices,
            commands::list_output_devices,
            commands::current_room,
            commands::host_room,
            commands::join_room,
            commands::join_invite,
            commands::rejoin_room,
            commands::join_friend_room,
            commands::join_friend_invite,
            recent::recent_rooms,
            recent::take_resume,
            recent::prepare_restart,
            invite_link::pending_invite,
            invite_link::choose_invite,
            invite_link::forget_invite,
            invite_link::before_relaunch,
            commands::cancel_join,
            friends::friends_view,
            friends::invites::friend_invites,
            friends::invites::invitable_friends,
            friends::invites::invite_friend,
            friends::invites::dismiss_friend_invite,
            friends::invites::check_friend_invite,
            friends::invites::invite_friends_open,
            friends::invites::mute_friend_invites,
            friends::invites::muted_invites,
            friends::invites::unmute_friend_invites,
            invites::copy_member_link,
            invites::copy_invite,
            invites::copy_invite_again,
            invites::revoke_invite,
            invites::revoke_all_invites,
            invites::set_invite_approval,
            invites::admit_knock,
            invites::deny_knock,
            invites::forget_known,
            invites::invite_gate,
            commands::leave_room,
            commands::share,
            commands::stop_share,
            commands::set_stage_level,
            commands::set_nudge,
            commands::set_output,
            commands::room_intent,
            commands::press,
            commands::kick,
            commands::transfer_host,
            commands::stats,
            commands::enqueue_files,
            update::update_info,
            update::check_update,
            handoff::set_handoff,
            playing::set_show_playing,
            progress::seek_queue,
            levels::set_stage_levels,
            lasers::set_menu,
            commands::enqueue_url,
            commands::cancel_url,
            library::library_list,
            library::library_add_files,
            library::library_remove,
            library::library_queue,
            library::keep_queued,
            tools::url_support,
            tools::tools_status,
            tools::install_tools,
            tools::cancel_tools,
            tools::update_tools,
            tools::remove_tools,
            search::search_youtube,
            search::cancel_search,
            search::search_thumbnail,
            settings::get_settings,
            settings::set_settings,
            settings::reset_settings,
            favorites::favorites,
            favorites::add_favorite,
            favorites::add_library_favorite,
            favorites::remove_favorites,
            favorites::set_loves_current,
            favorites::favorite_covers,
            favorites::queue_favorite,
            favorites::open_favorite_link,
            favorites::copy_favorites,
            favorites::undo_remove_favorites,
            favorites::forget_removed_favorites,
            links::open_page,
            log::show_log,
            silencing::test_silencing,
            silencing::stop_silencing_test,
            silencing::answer_silencing_test,
            silencing::crash_while_silencing,
            silencing::answer_silencing_crash,
            discord::commands::discord_account,
            discord::commands::discord_sign_in,
            discord::commands::discord_cancel_sign_in,
            discord::commands::discord_sign_out,
            discord::commands::discord_refresh,
            presence::discord_join_refused,
            chatter::say,
            chatter::react,
            chatter::temper_preview,
            $($extra),*
        ]
    };
}

fn main() {
    // A queued download keeps its file open, and the queue holds up to 200.
    mosh_engine::fetch::raise_open_file_limit();
    // Downloads of pasted links that a crash or a kill left behind.
    std::thread::spawn(mosh_engine::fetch::sweep_stale_downloads);
    let builder = tauri::Builder::default();
    // First, so a second instance hands its link to this one and exits before anything else runs.
    // On macOS, Launch Services keeps one instance and sends links as `RunEvent::Opened`. A
    // second instance with its own `MOSH_IDENTITY` is a test peer and runs on its own. A debug
    // build shares the release app's identifier, so it stays out: it would swallow the release
    // app's launches, or take its links.
    #[cfg(all(not(debug_assertions), any(target_os = "windows", target_os = "linux")))]
    let builder = match files::identity_override() {
        None => builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            invite_link::from_args(app, &args);
        })),
        Some(_) => builder,
    };
    let builder = builder
        .manage(invite_link::Links::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .manage(commands::AppState::default())
        .manage(commands::Joining::default())
        .manage(invites::ForgetKnown::default())
        .manage(friends_door::FriendsDoor::default())
        .manage(member_invite::MemberInvites::default())
        .manage(levels::Wanted::default())
        .manage(lasers::OpenMenu::default())
        .manage(search::Searches::default())
        // Rust writes invite links to the clipboard. The webview has no clipboard permission.
        .plugin(tauri_plugin_clipboard_manager::init())
        // Off until setup reads the user's setting, and without a task in a build that has no
        // Discord application id. Managed here, before any command can ask for it.
        .manage(presence::Presence::start())
        .setup(|app| {
            log::setup(app.handle());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let store =
                settings::SettingsStore::load(settings::path(app.handle()), now, rand::random());
            {
                let s = store.get();
                app.state::<friends_door::FriendsDoor>()
                    .set_walk_in(s.friends_walk_in);
                app.state::<member_invite::MemberInvites>()
                    .set(s.member_invites);
            }
            app.manage(store);
            // The account is not loaded yet; `discord::commands::setup` syncs again once it is.
            presence::sync(app.handle());
            presence::setup(app.handle());
            app.manage(favorites::Favorites::load(
                favorites::path(app.handle()),
                favorites::covers_path(app.handle()),
                now,
                files::owns_app_folders(),
            ));
            // Friends' rooms the user chose in Discord fill the join form, as links do.
            if let Some(mut joins) = app.state::<presence::Presence>().joins() {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    while let Some(ticket) = joins.recv().await {
                        invite_link::from_discord(&handle, ticket);
                    }
                });
            }
            app.manage(tools::ManagedTools::open(app.handle()));
            library::setup(app.handle());
            handoff::setup(app.handle());
            silencing::setup(app.handle());
            recent::setup(app.handle());
            // Before the account loads, which tells the rail what it holds.
            app.manage(friends::Rail::new(
                friends::App(app.handle().clone()),
                mosh_core::pass::SERVICE_KEYS.to_vec(),
                mosh_engine::Relays::Default,
            ));
            friends::invites::setup(app.handle());
            discord::commands::setup(app.handle());
            // A link that launched the app. An argument that is not valid Unicode is no link.
            let args: Vec<String> = std::env::args_os()
                .map(|a| a.into_string().unwrap_or_default())
                .collect();
            invite_link::from_launch(app.handle(), &args);
            #[cfg(target_os = "linux")]
            {
                let config = app.config();
                let plugins = serde_json::to_value(&config.plugins).unwrap_or_default();
                let schemes = invite_link::schemes(&plugins);
                let identifier = config.identifier.clone();
                let name = config.product_name.clone().unwrap_or_default();
                // Spawns xdg-mime, so off the main thread. A failure only leaves links unregistered.
                std::thread::spawn(move || {
                    let _ = invite_link::linux::register(&identifier, &name, &schemes);
                });
            }
            Ok(())
        });
    // An install that cannot update itself never loads the updater, so no call can reach it.
    let builder = match update::current_blocker() {
        None => builder.plugin(tauri_plugin_updater::Builder::new().build()),
        Some(_) => builder,
    };
    #[cfg(debug_assertions)]
    let builder = builder
        .on_page_load(e2e::on_page_load)
        .invoke_handler(handler![e2e::e2e_report, e2e::e2e_invite_link]);
    #[cfg(not(debug_assertions))]
    let builder = builder.invoke_handler(handler![]);

    builder
        .build(tauri::generate_context!())
        .expect("error while building AudioMosh")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let RunEvent::Opened { urls } = &event {
                for url in urls {
                    invite_link::from_url(app, url.as_str());
                }
            }
            // Say goodbye to the room, so the host does not wait for an idle timeout. A host or
            // join that is still connecting holds the room slot for up to 25 s, so give up early.
            if let RunEvent::Exit = event {
                // A join that is connecting or knocking closes its endpoint as it stops.
                app.state::<commands::Joining>().cancel();
                let state = app.state::<commands::AppState>();
                let presence = app.try_state::<presence::Presence>();
                let rail = app.try_state::<friends::Rail>();
                let silencing = app.try_state::<silencing::SilencingTest>();
                let let_go = tauri::async_runtime::block_on(async {
                    let room =
                        tokio::time::timeout(EXIT_WAIT, commands::close_room_on_exit(app, &state));
                    // Shut first, so a room that closes does not open the lobby again.
                    let lobby = async {
                        if let Some(rail) = &rail {
                            let _ = tokio::time::timeout(EXIT_WAIT, rail.close()).await;
                        }
                    };
                    let discord = async {
                        if let Some(p) = presence {
                            let _ = tokio::time::timeout(PRESENCE_WAIT, p.close()).await;
                        }
                    };
                    // A player the test silenced gets its sound back.
                    let volume = async {
                        match silencing {
                            Some(s) => tokio::time::timeout(EXIT_WAIT, s.stop()).await.is_ok(),
                            None => true,
                        }
                    };
                    tokio::join!(lobby, room, discord, volume).3
                });
                // A thread of the test, of the cleanup at the start, of a list, of a share's start, mute
                // or end, or of the output device may still wait inside Core Audio, and nothing says
                // that Core Audio's own exit handlers would not wait for it too. The marker file
                // stays. An update's restart never comes then.
                #[cfg(target_os = "macos")]
                if !let_go || mosh_audio::silencing::tap::unanswered() {
                    mosh_audio::silencing::tap::exit_now();
                }
                let _ = let_go;
            }
        });
}

#[cfg(test)]
mod tests {
    /// The last segment of each command `handler!` registers.
    fn registered() -> Vec<String> {
        let src = include_str!("main.rs");
        let start = src.find("generate_handler![").expect("the handler list");
        let list = &src[start..start + src[start..].find(']').expect("its end")];
        list.lines()
            .map(str::trim)
            .filter_map(|l| l.strip_suffix(','))
            .filter_map(|l| l.rsplit("::").next())
            .filter(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .map(str::to_owned)
            .collect()
    }

    /// Tauri refuses a command that no capability allows, with "Command not found" and nothing
    /// in the build or the Rust tests, so a new command must reach both lists.
    #[test]
    fn every_registered_command_is_allowed() {
        let commands = include_str!("../build.rs");
        let caps: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let allowed: Vec<&str> = caps["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        let names = registered();
        assert!(names.len() > 40, "read {} commands", names.len());
        for name in names {
            assert!(
                commands.contains(&format!("\"{name}\",")),
                "{name} is missing from COMMANDS in build.rs"
            );
            let permission = format!("allow-{}", name.replace('_', "-"));
            assert!(
                allowed.contains(&permission.as_str()),
                "{permission} is missing from capabilities/default.json"
            );
        }
    }
}

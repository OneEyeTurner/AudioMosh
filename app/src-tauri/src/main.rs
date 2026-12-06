// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
#[cfg(debug_assertions)]
mod e2e;
mod view;

use tauri::{Manager, RunEvent};

/// The command list, once. Debug builds add their test hooks.
macro_rules! handler {
    ($($extra:path),*) => {
        tauri::generate_handler![
            commands::app_info,
            commands::discord_share,
            commands::list_apps,
            commands::list_input_devices,
            commands::list_output_devices,
            commands::host_room,
            commands::join_room,
            commands::leave_room,
            commands::share,
            commands::stop_share,
            commands::set_listen,
            commands::set_volume,
            commands::set_output,
            commands::room_intent,
            commands::kick,
            commands::stats,
            $($extra),*
        ]
    };
}

fn main() {
    let builder = tauri::Builder::default().manage(commands::AppState::default());
    #[cfg(debug_assertions)]
    let builder = builder
        .on_page_load(e2e::on_page_load)
        .invoke_handler(handler![e2e::e2e_report]);
    #[cfg(not(debug_assertions))]
    let builder = builder.invoke_handler(handler![]);

    builder
        .build(tauri::generate_context!())
        .expect("error while building AudioMosh")
        .run(|app, event| {
            // Say goodbye to the room, so the host does not wait for an idle timeout.
            if let RunEvent::Exit = event {
                let state = app.state::<commands::AppState>();
                tauri::async_runtime::block_on(commands::close_room(&state));
            }
        });
}

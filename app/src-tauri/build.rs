// Every command the UI may call. Tauri denies a command that no capability allows, so this list
// and `capabilities/default.json` move together.
const COMMANDS: &[&str] = &[
    "app_info",
    "discord_share",
    "list_apps",
    "list_input_devices",
    "list_output_devices",
    "host_room",
    "join_room",
    "leave_room",
    "share",
    "stop_share",
    "set_listen",
    "set_volume",
    "set_output",
    "room_intent",
    "kick",
    "stats",
    // Debug builds only register it. It sits here so the capability file has one shape.
    "e2e_report",
];

fn main() {
    let app = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app))
        .expect("failed to build the Tauri app manifest");
}

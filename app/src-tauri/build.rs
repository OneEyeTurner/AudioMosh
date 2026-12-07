// Every command the UI may call. Tauri denies a command that no capability allows, so this list
// and `capabilities/default.json` move together.
const COMMANDS: &[&str] = &[
    "app_info",
    "discord_share",
    "list_apps",
    "list_input_devices",
    "list_output_devices",
    "current_room",
    "host_room",
    "join_room",
    "join_invite",
    "pending_invite",
    "choose_invite",
    "forget_invite",
    "before_relaunch",
    "cancel_join",
    "copy_invite",
    "copy_invite_again",
    "revoke_invite",
    "revoke_all_invites",
    "set_invite_approval",
    "admit_knock",
    "deny_knock",
    "forget_known",
    "invite_gate",
    "leave_room",
    "share",
    "stop_share",
    "set_listen",
    "set_volume",
    "set_output",
    "room_intent",
    "kick",
    "stats",
    "enqueue_files",
    "update_info",
    "set_handoff",
    "enqueue_url",
    "cancel_url",
    "url_support",
    "tools_status",
    "install_tools",
    "cancel_tools",
    "update_tools",
    "remove_tools",
    "get_settings",
    "set_settings",
    "reset_settings",
    "open_page",
    // Only debug builds register it, but `capabilities/default.json` grants it in every build, and
    // Tauri rejects a capability that names an unknown permission.
    "e2e_report",
    "e2e_invite_link",
];

fn main() {
    let app = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app))
        .expect("failed to build the Tauri app manifest");
}

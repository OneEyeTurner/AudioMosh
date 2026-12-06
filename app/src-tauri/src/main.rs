// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    eprintln!("list_apps: {:?}", mosh_audio::capture::list_apps().map(|a| a.len())); // THROWAWAY
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running AudioMosh");
}

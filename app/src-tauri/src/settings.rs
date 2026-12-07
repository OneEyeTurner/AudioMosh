//! The user's settings: one JSON file in the app's config folder. AudioMosh and AudioMosh Dev
//! have different identifiers, so each keeps its own file. Loading reads the file field by
//! field: a missing or invalid field takes its default, so a file from an older or newer version
//! still loads. A file that is not a JSON object is moved aside under a new name, never deleted,
//! and the UI says so once.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mosh_core::wire::{MAX_TURN_MS, MIN_TURN_MS, valid_name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State};

use crate::commands::{MAX_APPS, MAX_TEXT, Res, text_ok};
use crate::view::ModeName;

/// The loudest a stream may play, in percent. The mixer takes gains up to 2.
pub const MAX_VOLUME: u32 = 200;
const MIN_TURN_SEC: u64 = MIN_TURN_MS / 1000;
const MAX_TURN_SEC: u64 = MAX_TURN_MS / 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// The accent colors `app.css` defines, each checked for contrast in both themes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Accent {
    #[default]
    Violet,
    Blue,
    Teal,
    Rose,
}

/// Whether animations play. `System` follows the system's reduced motion setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Motion {
    #[default]
    System,
    Reduce,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextSize {
    #[default]
    Normal,
    Large,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The name the lobby offers when you host or join. Empty until you choose one.
    pub name: String,
    /// The output device. None plays to the system default.
    pub output: Option<String>,
    /// The volume each stream starts at, in percent, 0 to [`MAX_VOLUME`].
    pub volume: u32,
    /// The mode a room you host starts in.
    pub host_mode: ModeName,
    /// The round robin turn, in seconds, when you host in that mode or switch to it.
    pub turn_sec: u64,
    /// Whether the share sheet ticks the apps you shared last time.
    pub remember_share: bool,
    /// The apps you shared last time, by name. Empty when `remember_share` is off.
    pub last_apps: Vec<String>,
    pub theme: Theme,
    pub accent: Accent,
    pub motion: Motion,
    pub text_size: TextSize,
    /// Whether Discord shows AudioMosh on the user's profile while they are in a room.
    pub discord_presence: bool,
    /// Whether a host lets Discord friends ask to join, through an ask-first invite. Only while
    /// `discord_presence` is on: turning presence off turns this off too, so it needs its own
    /// opt-in again.
    pub discord_join: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            name: String::new(),
            output: None,
            volume: 100,
            host_mode: ModeName::Open,
            turn_sec: 60,
            remember_share: true,
            last_apps: Vec::new(),
            theme: Theme::default(),
            accent: Accent::default(),
            motion: Motion::default(),
            text_size: TextSize::default(),
            discord_presence: false,
            discord_join: false,
        }
    }
}

fn name_ok(name: &str) -> bool {
    name.is_empty() || valid_name(name)
}

fn output_ok(output: &Option<String>) -> bool {
    output.as_deref().is_none_or(text_ok)
}

fn turn_ok(sec: u64) -> bool {
    (MIN_TURN_SEC..=MAX_TURN_SEC).contains(&sec)
}

impl Settings {
    /// The default gain for streams the user has not set, as the mixer takes it.
    pub fn gain(&self) -> f32 {
        self.volume as f32 / 100.0
    }

    /// Checks settings the UI sends, and trims the name. Says what is wrong with the first bad
    /// field.
    pub fn checked(mut self) -> Res<Settings> {
        self.name = self.name.trim().to_owned();
        if !name_ok(&self.name) {
            return Err(crate::commands::name_rule());
        }
        if !output_ok(&self.output) {
            return Err(format!(
                "The output device must be 1 to {MAX_TEXT} characters."
            ));
        }
        if self.volume > MAX_VOLUME {
            return Err(format!("The volume must be 0 to {MAX_VOLUME}%."));
        }
        if !turn_ok(self.turn_sec) {
            return Err(format!(
                "The turn length must be {MIN_TURN_SEC} to {MAX_TURN_SEC} seconds."
            ));
        }
        if self.last_apps.len() > MAX_APPS || !self.last_apps.iter().all(|a| text_ok(a)) {
            return Err("The list of apps you shared last is not valid.".into());
        }
        if !self.remember_share {
            self.last_apps.clear();
        }
        if !self.discord_presence {
            self.discord_join = false;
        }
        Ok(self)
    }
}

/// `key` of `obj` as a `T` that passes `ok`, or None.
fn field<T: DeserializeOwned>(
    obj: &Map<String, Value>,
    key: &str,
    ok: impl Fn(&T) -> bool,
) -> Option<T> {
    obj.get(key)
        .and_then(|v| T::deserialize(v).ok())
        .filter(|v| ok(v))
}

/// Reads a settings file. Each missing or invalid field takes its default. None when the text is
/// not a JSON object at all.
pub fn parse(text: &str) -> Option<Settings> {
    // Some editors start a UTF-8 file with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let d = Settings::default();
    let remember_share = field(&obj, "rememberShare", |_: &bool| true).unwrap_or(d.remember_share);
    let discord_presence =
        field(&obj, "discordPresence", |_: &bool| true).unwrap_or(d.discord_presence);
    // The apps list keeps its valid entries, up to the cap, rather than all or nothing.
    let last_apps = match obj.get("lastApps") {
        Some(Value::Array(a)) if remember_share => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| text_ok(s))
            .take(MAX_APPS)
            .map(str::to_owned)
            .collect(),
        _ => d.last_apps,
    };
    Some(Settings {
        name: field(&obj, "name", |n: &String| name_ok(n.trim()))
            .map(|n| n.trim().to_owned())
            .unwrap_or(d.name),
        output: field(&obj, "output", output_ok).unwrap_or(d.output),
        volume: field(&obj, "volume", |v: &u32| *v <= MAX_VOLUME).unwrap_or(d.volume),
        host_mode: field(&obj, "hostMode", |_: &ModeName| true).unwrap_or(d.host_mode),
        turn_sec: field(&obj, "turnSec", |s: &u64| turn_ok(*s)).unwrap_or(d.turn_sec),
        remember_share,
        last_apps,
        theme: field(&obj, "theme", |_: &Theme| true).unwrap_or(d.theme),
        accent: field(&obj, "accent", |_: &Accent| true).unwrap_or(d.accent),
        motion: field(&obj, "motion", |_: &Motion| true).unwrap_or(d.motion),
        text_size: field(&obj, "textSize", |_: &TextSize| true).unwrap_or(d.text_size),
        discord_presence,
        discord_join: discord_presence
            && field(&obj, "discordJoin", |_: &bool| true).unwrap_or(d.discord_join),
    })
}

/// Writes through a temporary file, flushed to disk, and a rename, so a crash or a power loss
/// leaves the old file or the new one. The temporary name carries the process id, so two
/// instances never write the same one.
fn write(path: &Path, settings: &Settings) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(settings)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A free name beside `path` for the file it cannot read: `settings.bad-<secs>.json`, with a
/// count after the time if that name is taken, so one backup never replaces another.
fn backup_path(path: &Path, now_secs: u64) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings".into());
    (1..)
        .map(|n| {
            let tail = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            path.with_file_name(format!("{stem}.bad-{now_secs}{tail}.json"))
        })
        .find(|p| !p.exists())
        .expect("some count is free")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The settings in memory, and the file they are saved to.
pub struct SettingsStore {
    /// None when changes cannot be saved: no config folder, or a file that could not be read or
    /// moved aside, which saving would overwrite.
    path: Option<PathBuf>,
    current: Mutex<Settings>,
    /// What went wrong at load, for the UI to say once.
    notice: Mutex<Option<String>>,
}

impl SettingsStore {
    /// Loads `path`. `now_secs` names the backup of a file that cannot be parsed.
    pub fn load(path: Option<PathBuf>, now_secs: u64) -> Self {
        let (path, settings, notice) = match path {
            None => (
                None,
                Settings::default(),
                Some(
                    "AudioMosh found no folder for its settings, so changes last until it closes."
                        .to_owned(),
                ),
            ),
            Some(path) => match std::fs::read(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    (Some(path), Settings::default(), None)
                }
                Err(e) => (
                    None,
                    Settings::default(),
                    Some(format!(
                        "AudioMosh could not open its settings file ({e}), so it uses the defaults and keeps changes only until it closes."
                    )),
                ),
                // Bytes that are not UTF-8 are as corrupt as text that is not JSON.
                Ok(bytes) => match String::from_utf8(bytes).ok().and_then(|t| parse(&t)) {
                    Some(s) => (Some(path), s, None),
                    None => {
                        let backup = backup_path(&path, now_secs);
                        match std::fs::rename(&path, &backup) {
                            Ok(()) => (
                                Some(path),
                                Settings::default(),
                                Some(format!(
                                    "AudioMosh could not read its settings file, so it uses the defaults. The old file was kept as {}.",
                                    file_name(&backup)
                                )),
                            ),
                            Err(e) => (
                                None,
                                Settings::default(),
                                Some(format!(
                                    "AudioMosh could not read its settings file or move it aside ({e}), so it uses the defaults and keeps changes only until it closes."
                                )),
                            ),
                        }
                    }
                },
            },
        };
        if let Some(n) = &notice {
            eprintln!("mosh: {n}");
        }
        SettingsStore {
            path,
            current: Mutex::new(settings),
            notice: Mutex::new(notice),
        }
    }

    pub fn get(&self) -> Settings {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Checks and saves `settings`. A failed save changes nothing.
    pub fn set(&self, settings: Settings) -> Res<Settings> {
        let settings = settings.checked()?;
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(path) = &self.path {
            write(path, &settings)
                .map_err(|e| format!("AudioMosh could not save your settings: {e}"))?;
        }
        *current = settings.clone();
        Ok(settings)
    }

    fn take_notice(&self) -> Option<String> {
        self.notice.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Beside the identity key, so two instances that each set `MOSH_IDENTITY` keep their own.
pub fn path(app: &AppHandle) -> Option<PathBuf> {
    if let Some(mut p) = std::env::var_os("MOSH_IDENTITY").filter(|p| !p.is_empty()) {
        p.push(".settings.json");
        return Some(p.into());
    }
    app.path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("settings.json"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    settings: Settings,
    /// What went wrong when the file loaded, once.
    notice: Option<String>,
}

#[tauri::command]
pub fn get_settings(store: State<'_, SettingsStore>) -> SettingsView {
    SettingsView {
        settings: store.get(),
        notice: store.take_notice(),
    }
}

/// Saves `settings`, gives streams the user has not set the new default volume, and shows or
/// hides the Discord presence.
#[tauri::command]
pub async fn set_settings(
    app: AppHandle,
    store: State<'_, SettingsStore>,
    settings: Settings,
) -> Res<Settings> {
    let saved = store.set(settings)?;
    crate::commands::apply_default_gain(&app);
    crate::presence::show(&app, saved.discord_presence, saved.discord_join);
    Ok(saved)
}

#[tauri::command]
pub async fn reset_settings(app: AppHandle, store: State<'_, SettingsStore>) -> Res<Settings> {
    let saved = store.set(Settings::default())?;
    crate::commands::apply_default_gain(&app);
    crate::presence::show(&app, saved.discord_presence, saved.discord_join);
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(test: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("mosh-settings-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn full() -> Settings {
        Settings {
            name: "Ada".into(),
            output: Some("USB headset".into()),
            volume: 80,
            host_mode: ModeName::RoundRobin,
            turn_sec: 90,
            remember_share: true,
            last_apps: vec!["Spotify".into(), "Firefox".into()],
            theme: Theme::Light,
            accent: Accent::Teal,
            motion: Motion::Reduce,
            text_size: TextSize::Large,
            discord_presence: true,
            discord_join: true,
        }
    }

    #[test]
    fn a_saved_file_reads_back_the_same() {
        let text = serde_json::to_string(&full()).unwrap();
        assert_eq!(parse(&text), Some(full()));
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        assert_eq!(parse("{}"), Some(Settings::default()));
        let s = parse(r#"{"name":"Ada","theme":"dark"}"#).unwrap();
        assert_eq!(s.name, "Ada");
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.volume, 100);
        assert_eq!(s.turn_sec, 60);
        assert_eq!(s.host_mode, ModeName::Open);
    }

    #[test]
    fn letting_discord_friends_ask_is_off_until_turned_on() {
        assert!(!Settings::default().discord_join);
        assert!(
            parse(r#"{"discordPresence":true,"discordJoin":true}"#)
                .unwrap()
                .discord_join
        );
        assert!(!parse(r#"{"discordJoin":"yes"}"#).unwrap().discord_join);
    }

    #[test]
    fn turning_presence_off_turns_ask_to_join_off_until_it_is_turned_on_again() {
        let off = Settings {
            discord_presence: false,
            ..full()
        };
        assert!(!off.checked().unwrap().discord_join, "saved off");
        // A file an older build saved with presence off and ask on.
        let old = parse(r#"{"discordPresence":false,"discordJoin":true}"#).unwrap();
        assert!(!old.discord_join);
        // Presence back on: Ask to Join stays off until its own box is ticked.
        let back = Settings {
            discord_presence: true,
            ..old
        };
        assert!(!back.checked().unwrap().discord_join);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let s = parse(r#"{"name":"Ada","discord":true,"future":{"x":1}}"#).unwrap();
        assert_eq!(s.name, "Ada");
    }

    #[test]
    fn each_invalid_field_falls_back_alone() {
        let bad = r#"{
            "name": "this name is far longer than thirty-two characters",
            "output": "",
            "volume": 201,
            "hostMode": "chaos",
            "turnSec": 9,
            "rememberShare": "yes",
            "theme": "sepia",
            "accent": 7,
            "motion": null,
            "textSize": "huge",
            "discordPresence": "on",
            "discordJoin": 1
        }"#;
        let mut s = parse(bad).unwrap();
        // rememberShare fell back to true, so lastApps is read, and it is missing.
        assert_eq!(s, Settings::default());
        s = parse(r#"{"volume": -5, "turnSec": 3601, "accent": "teal"}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec, s.accent), (100, 60, Accent::Teal));
        s = parse(r#"{"volume": 50.5, "turnSec": 10}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec), (100, 10));
        s = parse(r#"{"volume": 0, "turnSec": 3600}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec), (0, 3600));
    }

    #[test]
    fn names_follow_the_room_rules() {
        assert_eq!(parse(r#"{"name":"  Ada  "}"#).unwrap().name, "Ada");
        assert_eq!(
            parse(&format!(r#"{{"name":"{}"}}"#, "x".repeat(32)))
                .unwrap()
                .name
                .len(),
            32
        );
        assert_eq!(
            parse(&format!(r#"{{"name":"{}"}}"#, "x".repeat(33)))
                .unwrap()
                .name,
            ""
        );
        assert_eq!(parse(r#"{"name":"bad\u0007bell"}"#).unwrap().name, "");
        assert_eq!(parse(r#"{"name":"evil\u202Eflip"}"#).unwrap().name, "");
        assert_eq!(parse(r#"{"name":12}"#).unwrap().name, "");
    }

    #[test]
    fn the_apps_list_keeps_its_valid_entries() {
        let many: Vec<String> = (0..80).map(|i| format!("\"app{i}\"")).collect();
        let s = parse(&format!(r#"{{"lastApps":[{}]}}"#, many.join(","))).unwrap();
        assert_eq!(s.last_apps.len(), MAX_APPS);
        let s = parse(r#"{"lastApps":["Spotify", "", 3, "tab\u0009name", "Firefox"]}"#).unwrap();
        assert_eq!(s.last_apps, ["Spotify", "Firefox"]);
        let s = parse(r#"{"rememberShare":false,"lastApps":["Spotify"]}"#).unwrap();
        assert!(s.last_apps.is_empty());
        assert!(
            parse(r#"{"lastApps":"Spotify"}"#)
                .unwrap()
                .last_apps
                .is_empty()
        );
    }

    #[test]
    fn text_that_is_not_an_object_is_corrupt() {
        for text in [
            "",
            "not json",
            "[]",
            "null",
            "42",
            r#"{"name":"Ada""#,
            "\u{feff}",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert_eq!(parse("\u{feff}{}"), Some(Settings::default()));
    }

    #[test]
    fn checked_refuses_bad_values_and_trims_the_name() {
        assert_eq!(full().checked(), Ok(full()));
        let ok = Settings {
            name: "  Ada ".into(),
            ..full()
        }
        .checked()
        .unwrap();
        assert_eq!(ok.name, "Ada");
        assert!(
            Settings {
                name: "a\u{202E}b".into(),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                name: "x".repeat(33),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                output: Some(String::new()),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                output: Some("x".repeat(MAX_TEXT + 1)),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                volume: 201,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                turn_sec: 9,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                turn_sec: 3601,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                last_apps: vec!["a\nb".into()],
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                last_apps: vec!["a".into(); MAX_APPS + 1],
                ..full()
            }
            .checked()
            .is_err()
        );
        let off = Settings {
            remember_share: false,
            ..full()
        }
        .checked()
        .unwrap();
        assert!(off.last_apps.is_empty());
    }

    #[test]
    fn a_missing_file_loads_defaults_and_is_written_on_the_first_save() {
        let d = dir("missing");
        let path = d.0.join("settings.json");
        let store = SettingsStore::load(Some(path.clone()), 1);
        assert_eq!(store.get(), Settings::default());
        assert_eq!(store.take_notice(), None);
        assert!(!path.exists());
        store.set(full()).unwrap();
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()),
            Some(full())
        );
        assert_eq!(SettingsStore::load(Some(path), 2).get(), full());
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_reported_once() {
        let d = dir("corrupt");
        let path = d.0.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        let store = SettingsStore::load(Some(path.clone()), 1700000000);
        assert_eq!(store.get(), Settings::default());
        let backup = d.0.join("settings.bad-1700000000.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{ not json");
        assert!(!path.exists());
        let notice = store.take_notice().unwrap();
        assert!(notice.contains("settings.bad-1700000000.json"), "{notice}");
        assert!(
            !notice.contains(&*d.0.to_string_lossy()),
            "no full path: {notice}"
        );
        assert_eq!(store.take_notice(), None);
        // Saving writes a new file and leaves the backup alone.
        store.set(full()).unwrap();
        assert_eq!(SettingsStore::load(Some(path), 1700000001).get(), full());
        assert!(backup.exists());
    }

    #[test]
    fn a_file_that_is_not_utf8_is_kept_aside_too() {
        let d = dir("bytes");
        let path = d.0.join("settings.json");
        std::fs::write(&path, [0xff, 0xfe, b'{', 0x80]).unwrap();
        let store = SettingsStore::load(Some(path.clone()), 9);
        assert_eq!(store.get(), Settings::default());
        assert!(store.take_notice().unwrap().contains("settings.bad-9.json"));
        assert_eq!(
            std::fs::read(d.0.join("settings.bad-9.json")).unwrap(),
            [0xff, 0xfe, b'{', 0x80]
        );
        // The path stays, so changes are saved again.
        store.set(full()).unwrap();
        assert_eq!(SettingsStore::load(Some(path), 10).get(), full());
    }

    #[test]
    fn a_save_leaves_no_temporary_file() {
        let d = dir("tmp");
        let path = d.0.join("settings.json");
        SettingsStore::load(Some(path.clone()), 1)
            .set(full())
            .unwrap();
        let names: Vec<_> = std::fs::read_dir(&d.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn a_second_corrupt_file_never_replaces_the_first_backup() {
        let d = dir("twice");
        let path = d.0.join("settings.json");
        std::fs::write(&path, "first").unwrap();
        SettingsStore::load(Some(path.clone()), 1);
        std::fs::write(&path, "second").unwrap();
        SettingsStore::load(Some(path.clone()), 2);
        // Within the same second, the third backup takes a count.
        std::fs::write(&path, "third").unwrap();
        let store = SettingsStore::load(Some(path.clone()), 2);
        assert!(
            store
                .take_notice()
                .unwrap()
                .contains("settings.bad-2-2.json")
        );
        for (name, text) in [
            ("settings.bad-1.json", "first"),
            ("settings.bad-2.json", "second"),
            ("settings.bad-2-2.json", "third"),
        ] {
            assert_eq!(std::fs::read_to_string(d.0.join(name)).unwrap(), text);
        }
    }

    #[test]
    fn an_identity_override_names_its_backup_after_its_own_file() {
        let d = dir("identity");
        let path = d.0.join("alt.settings.json");
        std::fs::write(&path, "[]").unwrap();
        SettingsStore::load(Some(path), 5);
        assert_eq!(
            std::fs::read_to_string(d.0.join("alt.settings.bad-5.json")).unwrap(),
            "[]"
        );
    }

    #[test]
    fn a_refused_save_changes_nothing() {
        let d = dir("refused");
        let path = d.0.join("settings.json");
        let store = SettingsStore::load(Some(path.clone()), 1);
        store.set(full()).unwrap();
        assert!(
            store
                .set(Settings {
                    volume: 999,
                    ..full()
                })
                .is_err()
        );
        assert_eq!(store.get(), full());
        assert_eq!(SettingsStore::load(Some(path), 2).get(), full());
    }

    #[test]
    fn without_a_folder_settings_live_in_memory() {
        let store = SettingsStore::load(None, 1);
        assert!(store.take_notice().is_some());
        assert_eq!(store.set(full()).unwrap(), full());
        assert_eq!(store.get(), full());
    }

    #[test]
    fn the_default_volume_is_a_gain() {
        assert_eq!(Settings::default().gain(), 1.0);
        assert_eq!(
            Settings {
                volume: 50,
                ..full()
            }
            .gain(),
            0.5
        );
        assert_eq!(
            Settings {
                volume: MAX_VOLUME,
                ..full()
            }
            .gain(),
            2.0
        );
    }
}

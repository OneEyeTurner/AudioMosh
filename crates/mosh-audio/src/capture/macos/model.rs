//! The pure half of the macOS capture: what a Core Audio process is called, which process objects
//! a target taps, and how an error code reads. No Core Audio calls, so all of it tests anywhere.

use crate::capture::{AppInfo, CaptureError, CaptureTarget, selected};

/// A Core Audio process object, as the HAL describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub object: u32,
    pub pid: u32,
    pub bundle_id: Option<String>,
    /// True while the process plays audio.
    pub running_output: bool,
}

/// What the OS says about a process's executable and app, beyond the HAL.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub exe_path: Option<String>,
    pub localized_name: Option<String>,
}

/// The name of the outermost `.app` in `path`, without the extension.
fn outer_bundle(path: &str) -> Option<&str> {
    path.split('/')
        .find_map(|part| part.strip_suffix(".app").filter(|name| !name.is_empty()))
}

fn file_name(path: &str) -> Option<&str> {
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

/// `node` is the process object. `binary` is the name of the app the executable belongs to, or the
/// executable's own name outside an app. Chromium and Electron apps play from helper executables
/// deep inside their bundle ("Discord Helper"), so the outermost `.app` is what lets the default
/// exclusion of "Discord" reach the process that carries its voices.
pub fn app_info(process: &Process, identity: &Identity) -> AppInfo {
    let path = identity.exe_path.as_deref();
    let exe = path.and_then(file_name);
    let binary = path.and_then(outer_bundle).or(exe);
    let name = identity
        .localized_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .or(binary)
        .or(process.bundle_id.as_deref())
        .map_or_else(|| format!("pid {}", process.pid), str::to_owned);
    let node_name = process
        .bundle_id
        .as_deref()
        .or(exe)
        .map_or_else(|| name.clone(), str::to_owned);
    AppInfo {
        node: process.object,
        name,
        node_name,
        binary: binary.map(str::to_owned),
        pid: Some(process.pid),
    }
}

/// The process objects a tap is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// True taps every process except `objects`. False taps only `objects`.
    pub exclude: bool,
    pub objects: Vec<u32>,
}

impl Plan {
    /// Adds AudioMosh's own process object to the exclusions of a global tap and says whether it
    /// was missing. A process has no object until it first talks to Core Audio, so a tap built
    /// before then would capture AudioMosh's playback.
    pub fn exclude_own(&mut self, object: u32) -> bool {
        let missing = self.exclude && !self.objects.contains(&object);
        if missing {
            self.objects.push(object);
        }
        missing
    }
}

/// `apps` must list every process object, whether or not it plays now: a tap built from a paused
/// player picks it up when it starts.
pub fn plan(target: &CaptureTarget, apps: &[AppInfo], own_pid: u32) -> Result<Plan, CaptureError> {
    let keep = selected(apps, target, own_pid);
    match target {
        CaptureTarget::Device(_) => Err(CaptureError::Unsupported),
        CaptureTarget::Apps(_) if keep.is_empty() => Err(CaptureError::Backend(
            "none of the chosen apps is using audio".into(),
        )),
        CaptureTarget::Apps(_) => Ok(Plan {
            exclude: false,
            objects: keep,
        }),
        // `selected` never keeps AudioMosh's own process, so its object lands in the exclusions.
        CaptureTarget::EverythingExcept(_) => Ok(Plan {
            exclude: true,
            objects: apps
                .iter()
                .map(|app| app.node)
                .filter(|node| !keep.contains(node))
                .collect(),
        }),
    }
}

/// Process taps arrived in macOS 14.2.
pub fn supports_process_tap(major: isize, minor: isize) -> bool {
    (major, minor) >= (14, 2)
}

/// The tap's sample rate, if the tap delivers the 32-bit float samples the callback reads.
pub fn tap_rate(rate: f64, is_float: bool, bits: u32) -> Result<f64, CaptureError> {
    if is_float && bits == 32 {
        Ok(rate)
    } else {
        Err(CaptureError::Backend(format!(
            "the tap delivers {bits}-bit {} samples, not 32-bit float",
            if is_float { "float" } else { "integer" }
        )))
    }
}

/// Core Audio's `OSStatus` values are mostly four characters: `'nope'`.
pub fn status_text(status: i32) -> String {
    let bytes = status.to_be_bytes();
    if bytes.iter().all(|b| (0x20..0x7f).contains(b)) {
        format!("'{}' ({status})", String::from_utf8_lossy(&bytes))
    } else {
        status.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{AppMatch, default_exclusions};

    fn process(object: u32, pid: u32, bundle: Option<&str>) -> Process {
        Process {
            object,
            pid,
            bundle_id: bundle.map(Into::into),
            running_output: true,
        }
    }

    fn identity(path: Option<&str>, name: Option<&str>) -> Identity {
        Identity {
            exe_path: path.map(Into::into),
            localized_name: name.map(Into::into),
        }
    }

    #[test]
    fn app_executable_names_the_app() {
        let app = app_info(
            &process(7, 311, Some("com.spotify.client")),
            &identity(
                Some("/Applications/Spotify.app/Contents/MacOS/Spotify"),
                Some("Spotify"),
            ),
        );
        assert_eq!(
            app,
            AppInfo {
                node: 7,
                name: "Spotify".into(),
                node_name: "com.spotify.client".into(),
                binary: Some("Spotify".into()),
                pid: Some(311),
            }
        );
    }

    #[test]
    fn helper_inside_an_app_takes_the_apps_binary() {
        let app = app_info(
            &process(8, 12, Some("com.hnc.Discord.helper")),
            &identity(
                Some(
                    "/Applications/Discord.app/Contents/Frameworks/Discord Helper.app/Contents/MacOS/Discord Helper",
                ),
                None,
            ),
        );
        assert_eq!(app.binary.as_deref(), Some("Discord"));
        assert_eq!(app.name, "Discord");
        assert_eq!(app.node_name, "com.hnc.Discord.helper");
        let exclusions = default_exclusions();
        assert!(exclusions.iter().any(|m| m.matches(&app)));
    }

    #[test]
    fn plain_tool_keeps_its_executable_name() {
        let app = app_info(
            &process(9, 55, None),
            &identity(Some("/usr/bin/afplay"), None),
        );
        assert_eq!(app.binary.as_deref(), Some("afplay"));
        assert_eq!(app.name, "afplay");
        assert_eq!(app.node_name, "afplay");
    }

    #[test]
    fn name_falls_back_to_bundle_id_then_pid() {
        let named = app_info(
            &process(1, 2, Some("com.example.daemon")),
            &identity(None, None),
        );
        assert_eq!(
            (named.name.as_str(), named.binary),
            ("com.example.daemon", None)
        );
        let bare = app_info(&process(1, 2, None), &identity(None, Some("")));
        assert_eq!(bare.name, "pid 2");
        assert_eq!(bare.node_name, "pid 2");
    }

    fn apps() -> Vec<AppInfo> {
        let make =
            |object, pid, path| app_info(&process(object, pid, None), &identity(Some(path), None));
        vec![
            make(1, 11, "/Applications/Spotify.app/Contents/MacOS/Spotify"),
            make(2, 12, "/Applications/Discord.app/Contents/MacOS/Discord"),
            make(3, 13, "/usr/bin/afplay"),
            make(
                4,
                100,
                "/Applications/AudioMosh.app/Contents/MacOS/audiomosh",
            ),
        ]
    }

    #[test]
    fn apps_tap_only_the_chosen_ones() {
        let target = CaptureTarget::Apps(vec![
            AppMatch::Binary("spotify".into()),
            AppMatch::Binary("afplay".into()),
        ]);
        let plan = plan(&target, &apps(), 100).unwrap();
        assert_eq!((plan.exclude, plan.objects), (false, vec![1, 3]));
    }

    #[test]
    fn apps_never_tap_audiomosh_itself() {
        let target = CaptureTarget::Apps(vec![AppMatch::Binary("AudioMosh".into())]);
        assert!(plan(&target, &apps(), 100).is_err());
    }

    #[test]
    fn apps_that_match_nothing_are_an_error() {
        let target = CaptureTarget::Apps(vec![AppMatch::Name("Nope".into())]);
        assert!(matches!(
            plan(&target, &apps(), 100),
            Err(CaptureError::Backend(_))
        ));
    }

    #[test]
    fn everything_except_leaves_out_exclusions_and_audiomosh() {
        let target = CaptureTarget::EverythingExcept(default_exclusions());
        let plan = plan(&target, &apps(), 100).unwrap();
        assert_eq!((plan.exclude, plan.objects), (true, vec![2, 4]));
    }

    #[test]
    fn own_object_joins_the_exclusions_once() {
        let target = CaptureTarget::EverythingExcept(vec![]);
        let mut global = plan(&target, &apps(), 999).unwrap();
        assert!(global.objects.is_empty());
        assert!(global.exclude_own(40));
        assert!(!global.exclude_own(40));
        assert_eq!(global.objects, vec![40]);
        let mut only = Plan {
            exclude: false,
            objects: vec![1],
        };
        assert!(!only.exclude_own(40));
        assert_eq!(only.objects, vec![1]);
    }

    #[test]
    fn devices_are_not_taps() {
        assert!(matches!(
            plan(&CaptureTarget::Device(None), &apps(), 100),
            Err(CaptureError::Unsupported)
        ));
    }

    #[test]
    fn process_taps_need_macos_14_2() {
        assert!(!supports_process_tap(13, 6));
        assert!(!supports_process_tap(14, 1));
        assert!(supports_process_tap(14, 2));
        assert!(supports_process_tap(15, 0));
        assert!(supports_process_tap(26, 0));
    }

    #[test]
    fn only_32_bit_float_taps_are_read() {
        assert_eq!(tap_rate(44_100.0, true, 32).unwrap(), 44_100.0);
        assert!(tap_rate(48_000.0, true, 64).is_err());
        assert!(tap_rate(48_000.0, false, 32).is_err());
    }

    #[test]
    fn status_codes_read_as_text_when_they_can() {
        assert_eq!(
            status_text(i32::from_be_bytes(*b"nope")),
            "'nope' (1852797029)"
        );
        assert_eq!(status_text(-50), "-50");
    }
}

//! The pure half of the macOS capture: what a Core Audio process is called, which process objects
//! a target taps, how an IO cycle's buffers reach the converter, and how an error code reads. No
//! Core Audio calls, so all of it tests anywhere.

use crate::capture::convert::Convert;
use crate::capture::{AppInfo, CaptureError, CaptureTarget, selected};
use crate::silencing::tap::Uids;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub object: u32,
    pub pid: u32,
    pub bundle_id: Option<String>,
    pub running_output: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub exe_path: Option<String>,
    pub localized_name: Option<String>,
}

fn outer_bundle(path: &str) -> Option<&str> {
    path.split('/')
        .find_map(|part| part.strip_suffix(".app").filter(|name| !name.is_empty()))
}

fn file_name(path: &str) -> Option<&str> {
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

/// Chromium and Electron apps play from helper executables inside their bundle ("Discord Helper"),
/// so `binary` is the outermost `.app` and the default "Discord" exclusion reaches them.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Only(Vec<u32>),
    AllBut(Vec<u32>),
}

impl Plan {
    pub fn exclude_own(&mut self, object: u32) -> bool {
        match self {
            Plan::AllBut(objects) if !objects.contains(&object) => {
                objects.push(object);
                true
            }
            _ => false,
        }
    }
}

/// What [`start`] does next, which its caller may refuse.
pub enum Next<'a> {
    /// Create a tap and its device with these names. Nothing of either exists yet.
    Create(&'a Uids),
    /// Read the tap, which is when a muted one mutes.
    Read,
}

/// Creates a tap device and starts to read it, each only once `next` agreed. So a caller that
/// writes the names down has them even when the creation never returns.
pub fn start<D, R>(
    uids: &Uids,
    mut next: impl FnMut(Next) -> Result<(), CaptureError>,
    create: impl FnOnce() -> Result<D, CaptureError>,
    read: impl FnOnce(D) -> Result<R, CaptureError>,
) -> Result<R, CaptureError> {
    next(Next::Create(uids))?;
    let device = create()?;
    next(Next::Read)?;
    read(device)
}

/// A tap built from a paused player picks it up when it starts, so `all_processes` includes the
/// silent ones.
pub fn plan(
    target: &CaptureTarget,
    all_processes: &[AppInfo],
    own_pid: u32,
) -> Result<Plan, CaptureError> {
    let keep = selected(all_processes, target, own_pid);
    match target {
        CaptureTarget::Device(_) => Err(CaptureError::Unsupported),
        CaptureTarget::Apps(_) if keep.is_empty() => Err(CaptureError::Backend(
            "none of the chosen apps is using audio".into(),
        )),
        CaptureTarget::Apps(_) => Ok(Plan::Only(keep)),
        CaptureTarget::EverythingExcept(_) => Ok(Plan::AllBut(
            all_processes
                .iter()
                .map(|app| app.node)
                .filter(|node| !keep.contains(node))
                .collect(),
        )),
    }
}

pub fn supports_process_tap(major: isize, minor: isize) -> bool {
    (major, minor) >= (14, 2)
}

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

/// One IO cycle of input, in whichever layout Core Audio chose.
#[derive(Debug, Clone, Copy)]
pub enum Block<'a> {
    Interleaved {
        data: &'a [f32],
        channels: usize,
    },
    /// A missing right channel repeats the left.
    Planar {
        left: &'a [f32],
        right: Option<&'a [f32]>,
    },
}

impl Block<'_> {
    /// Whether any sample is not zero. Real-time.
    pub fn has_sound(&self) -> bool {
        let sound = |samples: &[f32]| samples.iter().any(|s| s.abs() > 0.0);
        match self {
            Block::Interleaved { data, .. } => sound(data),
            Block::Planar { left, right } => sound(left) || right.is_some_and(sound),
        }
    }

    pub fn push_into(self, convert: &mut Convert) {
        match self {
            Block::Interleaved { data, channels } => convert.push(data, channels),
            Block::Planar { left, right } => convert.push_frames(
                left.iter()
                    .copied()
                    .zip(right.unwrap_or(left).iter().copied()),
            ),
        }
    }
}

/// `mach/message.h`: the reply of another process, here Core Audio's server, never came.
const MACH_RCV_TIMED_OUT: i32 = 0x1000_4003;

/// Core Audio's `OSStatus` values are mostly four characters: `'nope'`.
pub fn status_text(status: i32) -> String {
    let bytes = status.to_be_bytes();
    if status == MACH_RCV_TIMED_OUT {
        format!("the audio system did not answer in time ({status})")
    } else if bytes.iter().all(|b| (0x20..0x7f).contains(b)) {
        format!("'{}' ({status})", String::from_utf8_lossy(&bytes))
    } else {
        status.to_string()
    }
}

/// How an output device is connected, for the log. Apple's codes are four characters.
pub fn transport_text(transport: u32) -> String {
    match &transport.to_be_bytes() {
        b"bltn" => "built-in".into(),
        b"blue" | b"blea" => "Bluetooth".into(),
        b"usb " => "USB".into(),
        b"hdmi" => "HDMI".into(),
        b"dprt" => "DisplayPort".into(),
        b"airp" => "AirPlay".into(),
        b"thun" => "Thunderbolt".into(),
        b"virt" => "virtual".into(),
        b"grup" => "aggregate".into(),
        _ => status_text(transport as i32),
    }
}

/// `CATapMutedWhenTapped`.
pub const MUTED_WHEN_TAPPED: isize = 2;

/// The mute behavior read back from a tap, or the status of a read that failed, for the log.
pub fn mute_text(read: Result<isize, i32>) -> String {
    match read {
        Ok(0) => "not muted".into(),
        Ok(1) => "muted".into(),
        Ok(MUTED_WHEN_TAPPED) => "muted when tapped".into(),
        Ok(other) => format!("unknown behavior {other}"),
        Err(status) => format!("does not read, {}", status_text(status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{AppMatch, default_exclusions};
    use std::cell::RefCell;
    use std::sync::Arc;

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
        assert_eq!(plan(&target, &apps(), 100).unwrap(), Plan::Only(vec![1, 3]));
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
        assert_eq!(
            plan(&target, &apps(), 100).unwrap(),
            Plan::AllBut(vec![2, 4])
        );
    }

    #[test]
    fn own_object_joins_the_exclusions_once() {
        let target = CaptureTarget::EverythingExcept(vec![]);
        let mut global = plan(&target, &apps(), 999).unwrap();
        assert_eq!(global, Plan::AllBut(vec![]));
        assert!(global.exclude_own(40));
        assert!(!global.exclude_own(40));
        assert_eq!(global, Plan::AllBut(vec![40]));
        let mut only = Plan::Only(vec![1]);
        assert!(!only.exclude_own(40));
        assert_eq!(only, Plan::Only(vec![1]));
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
        assert!(status_text(268_451_843).contains("did not answer in time (268451843)"));
    }

    #[test]
    fn a_transport_type_reads_as_a_word_or_as_its_code() {
        for (code, word) in [
            (b"bltn", "built-in"),
            (b"blea", "Bluetooth"),
            (b"usb ", "USB"),
        ] {
            assert_eq!(transport_text(u32::from_be_bytes(*code)), word);
        }
        assert_eq!(transport_text(0), "0");
        assert!(transport_text(u32::from_be_bytes(*b"1394")).contains("'1394'"));
    }

    #[test]
    fn a_mute_that_was_not_applied_reads_apart_from_one_that_does_not_read() {
        let reads = [Ok(0), Ok(1), Ok(2), Ok(7), Err(-50)].map(mute_text);
        for (i, a) in reads.iter().enumerate() {
            assert!(reads[i + 1..].iter().all(|b| a != b), "{a}");
        }
    }

    /// macOS delivers zeros while it may not record audio.
    #[test]
    fn a_block_of_zeros_has_no_sound_in_any_layout() {
        let interleaved = |data| Block::Interleaved { data, channels: 2 };
        let planar = |left, right| Block::Planar { left, right };
        assert!(!interleaved(&[]).has_sound());
        assert!(!interleaved(&[0.0, -0.0]).has_sound());
        assert!(!planar(&[0.0], None).has_sound());
        assert!(!planar(&[0.0], Some(&[0.0])).has_sound());
        assert!(interleaved(&[0.0, -1e-6]).has_sound());
        assert!(planar(&[1e-6], None).has_sound());
        assert!(planar(&[0.0], Some(&[1e-6])).has_sound());
    }

    #[test]
    fn every_block_layout_becomes_stereo() {
        let (tx, mut rx) = rtrb::RingBuffer::new(64);
        let mut convert = Convert::new(48_000, tx, Arc::default()).unwrap();
        for block in [
            Block::Planar {
                left: &[1.0, 2.0],
                right: Some(&[3.0, 4.0]),
            },
            Block::Planar {
                left: &[5.0],
                right: None,
            },
            Block::Planar {
                left: &[6.0, 7.0, 8.0],
                right: Some(&[9.0]),
            },
            Block::Interleaved {
                data: &[],
                channels: 2,
            },
            Block::Interleaved {
                data: &[10.0, 11.0],
                channels: 1,
            },
            Block::Interleaved {
                data: &[12.0, 13.0, 14.0, 15.0, 16.0, 17.0],
                channels: 3,
            },
        ] {
            block.push_into(&mut convert);
        }
        let out: Vec<f32> = std::iter::from_fn(|| rx.pop().ok()).collect();
        assert_eq!(
            out,
            [
                1.0, 3.0, 2.0, 4.0, 5.0, 5.0, 6.0, 9.0, 10.0, 10.0, 11.0, 11.0, 12.0, 13.0, 15.0,
                16.0
            ]
        );
    }

    /// The steps [`start`] takes when its caller refuses the step `refused`.
    fn steps(refused: &str) -> Vec<String> {
        let steps = RefCell::new(Vec::new());
        let step = |s: String| steps.borrow_mut().push(s);
        let uids = Uids {
            tap: "T".into(),
            device: "D".into(),
        };
        let _ = start(
            &uids,
            |next| {
                let what = match next {
                    Next::Create(uids) => format!("write down {} {}", uids.tap, uids.device),
                    Next::Read => "may read".into(),
                };
                step(what.clone());
                if what == refused {
                    return Err(CaptureError::Backend("refused".into()));
                }
                Ok(())
            },
            || {
                step("create".into());
                Ok(())
            },
            |()| {
                step("read".into());
                Ok(())
            },
        );
        steps.into_inner()
    }

    /// A hang while a muted tap is created must leave its names in the file, or the next start
    /// would neither clean up nor ask.
    #[test]
    fn a_taps_names_are_written_down_before_it_is_created() {
        let all = ["write down T D", "create", "may read", "read"];
        assert_eq!(steps("nothing"), all);
        assert_eq!(steps("write down T D"), all[..1], "nothing was created");
        assert_eq!(steps("may read"), all[..3], "nothing was read");
    }
}

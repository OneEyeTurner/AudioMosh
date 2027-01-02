//! Capture of chosen apps, everything except excluded apps, or an input device.
//!
//! Output is always 48 kHz interleaved stereo `f32`, handed to the caller through an SPSC ring.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::silencing::tap::Unanswered;

#[cfg(target_os = "linux")]
use mosh_core::monitor::Refusal;

#[cfg(any(not(target_os = "linux"), test))]
mod convert;
#[cfg(not(target_os = "linux"))]
mod device;
// Pure, so tests on every OS build it and Linux CI runs its tests.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod gain;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(any(target_os = "windows", test))]
pub(crate) mod loopback;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(target_os = "linux")]
pub use linux::park::{Meta, ParkedStream, Route};
#[cfg(target_os = "macos")]
pub(crate) mod macos;
// Pure, so tests on every OS build it and Linux CI runs its tests.
#[cfg(any(target_os = "macos", test))]
#[path = "macos/model.rs"]
mod macos_model;
#[cfg(any(target_os = "macos", test))]
#[path = "macos/shared.rs"]
mod macos_shared;
#[cfg(target_os = "macos")]
use macos as sys;
#[cfg(target_os = "windows")]
pub(crate) mod windows;
#[cfg(target_os = "windows")]
use self::windows as sys;

/// 500 ms of interleaved stereo at 48 kHz.
const RING_SAMPLES: usize = 48_000;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("audio capture is not implemented on this platform yet")]
    Unsupported,
    #[error("app capture needs {0}")]
    OsTooOld(&'static str),
    #[error("no input device named {0:?}")]
    DeviceNotFound(String),
    #[error("audio backend: {0}")]
    Backend(String),
    #[error(transparent)]
    Unanswered(#[from] Unanswered),
}

/// One app output stream. `node` is the backend's id for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    pub node: u32,
    /// `application.name`, or the node name when the app sets none.
    pub name: String,
    /// The raw node name. Discord's voice stream, for one, is only identifiable here.
    pub node_name: String,
    pub binary: Option<String>,
    pub pid: Option<u32>,
}

/// Case-insensitive. `Name` matches `application.name` or the node name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AppMatch {
    Binary(String),
    Name(String),
}

impl AppMatch {
    pub(crate) fn matches(&self, app: &AppInfo) -> bool {
        match self {
            AppMatch::Binary(b) => app
                .binary
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(b)),
            AppMatch::Name(n) => {
                app.name.eq_ignore_ascii_case(n) || app.node_name.eq_ignore_ascii_case(n)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureTarget {
    Apps(Vec<AppMatch>),
    EverythingExcept(Vec<AppMatch>),
    /// An input device by name, or the default one for `None`.
    Device(Option<String>),
}

/// Discord and Vesktop: capturing them would echo friends' voices back into the room.
pub fn default_exclusions() -> Vec<AppMatch> {
    ["Discord", "Vesktop"]
        .map(|b| AppMatch::Binary(b.into()))
        .into()
}

/// Node ids of the apps `target` selects. Never includes a node of `own_pid`. Where a node is
/// one stream, as on Linux, that keeps AudioMosh's own playback out. On Windows a node is a
/// whole process tree, so `loopback::roots` also drops AudioMosh's ancestors.
pub fn selected(nodes: &[AppInfo], target: &CaptureTarget, own_pid: u32) -> Vec<u32> {
    let hit = |n: &AppInfo, ms: &[AppMatch]| ms.iter().any(|m| m.matches(n));
    nodes
        .iter()
        .filter(|n| n.pid != Some(own_pid))
        .filter(|n| match target {
            CaptureTarget::Apps(ms) => hit(n, ms),
            CaptureTarget::EverythingExcept(ms) => !hit(n, ms),
            CaptureTarget::Device(_) => false,
        })
        .map(|n| n.node)
        .collect()
}

/// Apps currently playing audio, AudioMosh itself left out.
pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    let own = std::process::id();
    let mut apps = sys::list_apps()?;
    apps.retain(|a| a.pid != Some(own));
    Ok(apps)
}

/// True while a Discord screen share with audio captures every output stream (PipeWire nodes
/// named `discord_capture`). Playing AudioMosh's output then also broadcasts it to the call.
/// A failed registry read counts as `true`, so the guarded tests refuse to play sound and the
/// app warns when it cannot tell. Always `true` on macOS, which cannot tell, and always `false`
/// on Windows.
pub fn discord_share_active() -> bool {
    sys::discord_share_active().unwrap_or(true)
}

/// On macOS and Windows these are the IDs that `playback::list_output_devices` uses, and `open`
/// takes them in `CaptureTarget::Device`.
pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    #[cfg(target_os = "linux")]
    {
        sys::list_input_devices()
    }
    #[cfg(not(target_os = "linux"))]
    {
        device::list_input_devices()
    }
}

pub fn open(target: CaptureTarget) -> Result<Capture, CaptureError> {
    let (producer, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
    let dropped = Arc::new(AtomicU64::new(0));
    let handle = match target {
        #[cfg(not(target_os = "linux"))]
        CaptureTarget::Device(name) => {
            Handle::Device(device::open(name.as_deref(), producer, dropped.clone())?)
        }
        target => Handle::Sys(sys::open(target, producer, dropped.clone())?),
    };
    Ok(Capture {
        rx,
        dropped,
        handle,
    })
}

enum Handle {
    Sys(sys::Handle),
    #[cfg(not(target_os = "linux"))]
    Device(device::Handle),
}

impl Handle {
    fn is_running(&self) -> bool {
        match self {
            Handle::Sys(h) => h.is_running(),
            #[cfg(not(target_os = "linux"))]
            Handle::Device(h) => h.is_running(),
        }
    }
}

/// Whether the captured apps are silent at the sharer's speakers, as of the last
/// [`Capture::set_silenced`].
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Silence {
    /// The audio server has not answered the request yet. It has 2 s.
    Pending,
    /// With the reason when the request was refused, or when the capture turned it off itself, as
    /// it does when a Discord screen share with audio starts.
    Off(Option<Refusal>),
    /// The streams silenced so far, each with the route it gets back.
    On(Vec<ParkedStream>),
    /// The audio server did not answer a restore in time, so the apps may still be silent. Ask
    /// again.
    Stuck,
}

/// A running capture. Dropping it stops the capture and removes every link it made. While the
/// apps are silenced that takes about 0.2 s, in which they get their sound back, and longer while
/// the audio server hangs.
pub struct Capture {
    rx: rtrb::Consumer<f32>,
    dropped: Arc<AtomicU64>,
    handle: Handle,
}

impl Capture {
    /// Appends every sample captured so far to `out` and returns how many. Samples are
    /// interleaved stereo, so the count is always even.
    pub fn read(&mut self, out: &mut Vec<f32>) -> usize {
        let n = self.rx.slots();
        let Ok(chunk) = self.rx.read_chunk(n) else {
            return 0;
        };
        let (a, b) = chunk.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        chunk.commit_all();
        n
    }

    /// False once the capture has stopped for good, as it does when the audio server goes away or
    /// removes the capture.
    /// A stopped capture reads nothing more. Open a new one to go on.
    pub fn is_running(&self) -> bool {
        self.handle.is_running()
    }

    /// Asks to silence the captured apps at the sharer's speakers while the capture still hears
    /// them, or to give them their sound back, and returns at once: [`silence`](Self::silence)
    /// has the outcome. Apps that start later follow. Only for `CaptureTarget::Apps`, and only on
    /// Linux so far.
    #[cfg(target_os = "linux")]
    pub fn set_silenced(&self, on: bool) {
        let Handle::Sys(h) = &self.handle;
        h.set_silenced(on)
    }

    #[cfg(target_os = "linux")]
    pub fn silence(&self) -> Silence {
        let Handle::Sys(h) = &self.handle;
        h.silence()
    }

    /// Whether a Discord screen share with audio is on now, whatever was asked of
    /// [`set_silenced`](Self::set_silenced). Always false for `CaptureTarget::Device`, which does
    /// not follow the other streams.
    #[cfg(target_os = "linux")]
    pub fn discord_share(&self) -> bool {
        let Handle::Sys(h) = &self.handle;
        h.discord_share()
    }

    /// Samples (not frames) discarded because the ring was full or a resample failed.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(node: u32, name: &str, binary: Option<&str>, pid: Option<u32>) -> AppInfo {
        AppInfo {
            node,
            name: name.into(),
            node_name: format!("{name}-node"),
            binary: binary.map(Into::into),
            pid,
        }
    }

    const OWN: u32 = 100;

    fn nodes() -> Vec<AppInfo> {
        vec![
            app(1, "Spotify", Some("spotify"), Some(11)),
            app(2, "Discord", Some("Discord"), Some(12)),
            app(3, "Proton game", None, None),
            app(4, "AudioMosh", Some("audiomosh"), Some(OWN)),
            app(5, "Vesktop", Some("vesktop"), Some(13)),
        ]
    }

    #[test]
    fn apps_by_binary_ignores_case() {
        let t = CaptureTarget::Apps(vec![AppMatch::Binary("SPOTIFY".into())]);
        assert_eq!(selected(&nodes(), &t, OWN), [1]);
    }

    #[test]
    fn apps_by_name_or_node_name() {
        let t = CaptureTarget::Apps(vec![
            AppMatch::Name("proton GAME".into()),
            AppMatch::Name("spotify-node".into()),
        ]);
        assert_eq!(selected(&nodes(), &t, OWN), [1, 3]);
    }

    #[test]
    fn binary_match_skips_nodes_without_binary() {
        let t = CaptureTarget::Apps(vec![AppMatch::Binary("".into())]);
        assert!(selected(&nodes(), &t, OWN).is_empty());
    }

    #[test]
    fn everything_except_default_exclusions() {
        let t = CaptureTarget::EverythingExcept(default_exclusions());
        assert_eq!(selected(&nodes(), &t, OWN), [1, 3]);
    }

    #[test]
    fn own_pid_is_excluded_in_every_mode() {
        let own = AppMatch::Binary("audiomosh".into());
        for t in [
            CaptureTarget::Apps(vec![own.clone()]),
            CaptureTarget::EverythingExcept(vec![]),
            CaptureTarget::EverythingExcept(vec![own]),
        ] {
            assert!(!selected(&nodes(), &t, OWN).contains(&4), "{t:?}");
        }
    }

    #[test]
    fn device_selects_no_apps() {
        assert!(selected(&nodes(), &CaptureTarget::Device(None), OWN).is_empty());
    }
}

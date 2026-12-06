//! Capture of chosen apps, everything except excluded apps, or an input device.
//!
//! Output is always 48 kHz interleaved stereo `f32`, handed to the caller through an SPSC ring.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

mod device;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "windows", test))]
mod loopback;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as sys;
#[cfg(target_os = "windows")]
mod windows;
// `self::` because the `windows` crate is a dependency too, and a bare name would be ambiguous.
#[cfg(target_os = "windows")]
use self::windows as sys;

/// 500 ms of interleaved stereo at 48 kHz.
const RING_SAMPLES: usize = 48_000;

/// Linux captures input devices in its own module. The other OSes' modules capture apps only, so
/// their input devices go through `cpal` in `device`.
const DEVICES_VIA_CPAL: bool = cfg!(any(target_os = "macos", target_os = "windows"));

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("audio capture is not implemented on this platform yet")]
    Unsupported,
    #[error("no input device named {0:?}")]
    DeviceNotFound(String),
    #[error("audio backend: {0}")]
    Backend(String),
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppMatch {
    Binary(String),
    Name(String),
}

impl AppMatch {
    fn matches(&self, app: &AppInfo) -> bool {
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

/// Node ids of the apps `target` selects. Never includes a node of `own_pid`, so AudioMosh
/// cannot capture its own playback in any mode.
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
/// app warns when it cannot tell. Always `false` on macOS and Windows.
pub fn discord_share_active() -> bool {
    sys::discord_share_active().unwrap_or(true)
}

pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    if DEVICES_VIA_CPAL {
        device::list_input_devices()
    } else {
        sys::list_input_devices()
    }
}

pub fn open(target: CaptureTarget) -> Result<Capture, CaptureError> {
    let (producer, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
    let dropped = Arc::new(AtomicU64::new(0));
    let handle = match &target {
        CaptureTarget::Device(name) if DEVICES_VIA_CPAL => {
            Handle::Device(device::open(name.as_deref(), producer, dropped.clone())?)
        }
        _ => Handle::Sys(sys::open(target, producer, dropped.clone())?),
    };
    Ok(Capture {
        rx,
        dropped,
        handle,
    })
}

/// Keeps a capture alive: the OS module's, or an input device's `cpal` stream.
enum Handle {
    Sys(sys::Handle),
    Device(device::Handle),
}

impl Handle {
    fn is_running(&self) -> bool {
        match self {
            Handle::Sys(h) => h.is_running(),
            Handle::Device(h) => h.is_running(),
        }
    }
}

/// Writes `samples`, whole stereo frames, to the ring. What does not fit is counted in `dropped`
/// and discarded, newest first. Real-time safe: no locks, allocation or blocking.
fn write_ring(ring: &mut rtrb::Producer<f32>, dropped: &AtomicU64, samples: &[f32]) {
    debug_assert!(samples.len().is_multiple_of(2), "whole stereo frames");
    let n = ring.slots().min(samples.len()) & !1;
    if let Ok(chunk) = ring.write_chunk_uninit(n) {
        chunk.fill_from_iter(samples[..n].iter().copied());
    }
    if samples.len() > n {
        dropped.fetch_add((samples.len() - n) as u64, Ordering::Relaxed);
    }
}

/// A running capture. Dropping it stops the capture and removes every link it made.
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

    /// Samples (not frames) discarded because the ring was full.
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

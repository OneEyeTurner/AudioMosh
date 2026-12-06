//! The platform-independent half of Windows process-loopback capture: which audio sessions are
//! apps, and how the captures of several processes become one stream. Windows builds it, and so
//! do tests on every OS, so Linux runs these tests too.

use super::AppInfo;
use std::collections::{HashSet, VecDeque};

/// One audio session of the default render endpoint, as WASAPI reports it.
pub struct Session {
    pub pid: u32,
    pub display_name: String,
    /// Full path of the process's executable, when the process lets us read it.
    pub exe: Option<String>,
}

/// The apps among `sessions`, one per process, in session order. System sounds (pid 0) and
/// `own_pid` are not apps.
pub fn apps(sessions: &[Session], own_pid: u32) -> Vec<AppInfo> {
    let mut seen = HashSet::new();
    sessions
        .iter()
        .filter(|s| s.pid != 0 && s.pid != own_pid && seen.insert(s.pid))
        .map(app)
        .collect()
}

fn app(s: &Session) -> AppInfo {
    let file = s
        .exe
        .as_deref()
        .map(|p| p.rsplit(['\\', '/']).next().unwrap_or(p))
        .filter(|f| !f.is_empty());
    let stem = file.map(without_exe).filter(|f| !f.is_empty());
    // A session's name is often empty, or a resource reference such as `@%SystemRoot%\...,-202`.
    let display = Some(s.display_name.trim()).filter(|n| !n.is_empty() && !n.starts_with('@'));
    let name = display
        .or(stem)
        .map_or_else(|| format!("pid {}", s.pid), str::to_owned);
    AppInfo {
        node: s.pid,
        node_name: file.map_or_else(|| name.clone(), str::to_owned),
        binary: stem.map(str::to_owned),
        name,
        pid: Some(s.pid),
    }
}

/// `Spotify.exe` is binary `Spotify`, as on Linux, where no binary has an extension.
fn without_exe(file: &str) -> &str {
    match file.len().checked_sub(4) {
        Some(i) if file.is_char_boundary(i) && file[i..].eq_ignore_ascii_case(".exe") => &file[..i],
        _ => file,
    }
}

/// How long a stream may go without data before the mix stops waiting for it. A loopback
/// delivers a packet every engine period, 10 ms on most hardware.
pub const IDLE_MS: u64 = 50;
/// One second of interleaved stereo at 48 kHz. A stream never queues more.
const MAX_QUEUED: usize = 48_000 * 2;

#[derive(Default)]
struct Stream {
    queued: VecDeque<f32>,
    last_data_ms: Option<u64>,
    ended: bool,
}

/// Sums the captures of several processes into one stream of interleaved stereo.
///
/// All of them run on the same audio engine clock, so they need no resampling and only line up
/// by waiting: `mix` emits only the samples that every live stream has queued. A stream that
/// delivers nothing for `IDLE_MS`, as a loopback may while its app is silent, stops being waited
/// for, and joins the mix again when its data returns. The sum is not clipped.
pub struct Mixer {
    streams: Vec<Stream>,
}

impl Mixer {
    pub fn new(streams: usize) -> Self {
        Self {
            streams: (0..streams).map(|_| Stream::default()).collect(),
        }
    }

    /// Queues whole stereo frames that stream `i` captured at `now_ms`.
    pub fn push(&mut self, i: usize, samples: &[f32], now_ms: u64) {
        assert!(samples.len().is_multiple_of(2), "whole stereo frames");
        if samples.is_empty() {
            return;
        }
        let s = &mut self.streams[i];
        s.last_data_ms = Some(now_ms);
        s.queued.extend(samples);
        if let Some(excess) = s.queued.len().checked_sub(MAX_QUEUED) {
            // shortcut: a stream that outruns the others by over a second loses its oldest
            // samples, which only happens if their clocks disagree. Resample if that ever shows.
            s.queued.drain(..excess.next_multiple_of(2));
        }
    }

    /// Stream `i` is over. Nothing waits for it, and what it queued still plays.
    pub fn end(&mut self, i: usize) {
        self.streams[i].ended = true;
    }

    /// Appends the mix of the samples every live stream has queued to `out`, and returns how
    /// many it appended. With no live stream it appends everything the others still hold.
    pub fn mix(&mut self, now_ms: u64, out: &mut Vec<f32>) -> usize {
        let live = |s: &Stream| {
            !s.ended
                && s.last_data_ms
                    .is_some_and(|t| now_ms.saturating_sub(t) <= IDLE_MS)
        };
        let queued = |s: &Stream| s.queued.len();
        let n = if self.streams.iter().any(live) {
            self.streams.iter().filter(|s| live(s)).map(queued).min()
        } else {
            self.streams.iter().map(queued).max()
        }
        .unwrap_or(0);
        let start = out.len();
        out.resize(start + n, 0.0);
        for s in &mut self.streams {
            let take = s.queued.len().min(n);
            for (o, x) in out[start..].iter_mut().zip(s.queued.drain(..take)) {
                *o += x;
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(pid: u32, display: &str, exe: Option<&str>) -> Session {
        Session {
            pid,
            display_name: display.into(),
            exe: exe.map(Into::into),
        }
    }

    const OWN: u32 = 4242;

    #[test]
    fn a_session_becomes_an_app_named_by_its_executable() {
        let s = [session(
            100,
            "",
            Some(r"C:\Users\me\AppData\Roaming\Spotify\Spotify.exe"),
        )];
        assert_eq!(
            apps(&s, OWN),
            [AppInfo {
                node: 100,
                name: "Spotify".into(),
                node_name: "Spotify.exe".into(),
                binary: Some("Spotify".into()),
                pid: Some(100),
            }]
        );
    }

    #[test]
    fn a_display_name_beats_the_executable_but_a_resource_reference_does_not() {
        let s = [
            session(1, "  Mozilla Firefox ", Some(r"C:\ff\firefox.exe")),
            session(
                2,
                r"@%SystemRoot%\System32\AudioSrv.Dll,-202",
                Some(r"C:\a\b.EXE"),
            ),
        ];
        let a = apps(&s, OWN);
        assert_eq!(a[0].name, "Mozilla Firefox");
        assert_eq!(a[0].binary.as_deref(), Some("firefox"));
        assert_eq!(
            (a[1].name.as_str(), a[1].binary.as_deref()),
            ("b", Some("b"))
        );
    }

    #[test]
    fn default_exclusions_match_a_windows_app_by_binary() {
        let a = apps(
            &[session(9, "", Some(r"C:\Discord\app-1\Discord.exe"))],
            OWN,
        );
        let t = super::super::CaptureTarget::EverythingExcept(super::super::default_exclusions());
        assert!(super::super::selected(&a, &t, OWN).is_empty());
    }

    #[test]
    fn a_process_we_cannot_inspect_still_gets_a_name() {
        let a = apps(&[session(7, "", None)], OWN);
        assert_eq!(a[0].name, "pid 7");
        assert_eq!(a[0].node_name, "pid 7");
        assert_eq!(a[0].binary, None);
        let b = apps(&[session(8, "Game", None)], OWN);
        assert_eq!((b[0].name.as_str(), b[0].binary.as_deref()), ("Game", None));
    }

    #[test]
    fn system_sounds_and_audiomosh_are_not_apps_and_a_process_lists_once() {
        let s = [
            session(0, "System Sounds", None),
            session(OWN, "AudioMosh", Some(r"C:\mosh\audiomosh.exe")),
            session(5, "A", Some(r"C:\a.exe")),
            session(5, "A again", Some(r"C:\a.exe")),
            session(6, "B", Some(r"C:\b.exe")),
        ];
        let pids: Vec<_> = apps(&s, OWN).iter().map(|a| a.node).collect();
        assert_eq!(pids, [5, 6]);
    }

    fn mixed(m: &mut Mixer, now_ms: u64) -> Vec<f32> {
        let mut out = Vec::new();
        assert_eq!(m.mix(now_ms, &mut out), out.len());
        out
    }

    #[test]
    fn simultaneous_streams_are_summed_sample_by_sample() {
        let mut m = Mixer::new(2);
        m.push(0, &[0.1, 0.2, 0.3, 0.4], 0);
        m.push(1, &[1.0, 2.0, 3.0, 4.0], 0);
        assert_eq!(mixed(&mut m, 1), [1.1, 2.2, 3.3, 4.4]);
        assert!(mixed(&mut m, 2).is_empty());
    }

    #[test]
    fn the_mix_waits_for_the_slower_live_stream_and_keeps_the_rest() {
        let mut m = Mixer::new(2);
        m.push(0, &[1.0, 1.0, 2.0, 2.0], 0);
        m.push(1, &[10.0, 10.0], 0);
        assert_eq!(mixed(&mut m, 1), [11.0, 11.0]);
        m.push(1, &[20.0, 20.0], 5);
        assert_eq!(mixed(&mut m, 6), [22.0, 22.0]);
    }

    #[test]
    fn a_stream_that_has_not_delivered_yet_holds_nothing_back() {
        let mut m = Mixer::new(2);
        m.push(0, &[1.0, 1.0], 0);
        assert_eq!(mixed(&mut m, 0), [1.0, 1.0]);
    }

    #[test]
    fn a_silent_stream_is_waited_for_only_so_long_and_rejoins_with_its_data() {
        let mut m = Mixer::new(2);
        m.push(0, &[1.0, 1.0], 0);
        m.push(1, &[1.0, 1.0], 0);
        assert_eq!(mixed(&mut m, 0), [2.0, 2.0]);
        // Stream 1 stops delivering while stream 0 goes on.
        m.push(0, &[1.0, 1.0], 20);
        assert!(mixed(&mut m, 20).is_empty(), "still waiting for stream 1");
        m.push(0, &[1.0, 1.0], 55);
        assert_eq!(mixed(&mut m, 55), [1.0, 1.0, 1.0, 1.0]);
        // Its app starts again.
        m.push(0, &[1.0, 1.0], 60);
        m.push(1, &[5.0, 5.0], 60);
        assert_eq!(mixed(&mut m, 60), [6.0, 6.0]);
    }

    #[test]
    fn an_ended_stream_plays_what_it_queued_and_then_nobody_waits_for_it() {
        let mut m = Mixer::new(2);
        m.push(0, &[1.0, 1.0], 0);
        m.push(1, &[10.0, 10.0, 10.0, 10.0], 0);
        m.end(0);
        assert_eq!(mixed(&mut m, 1), [11.0, 11.0, 10.0, 10.0]);
        m.push(1, &[10.0, 10.0], 2);
        assert_eq!(mixed(&mut m, 2), [10.0, 10.0]);
    }

    #[test]
    fn when_every_stream_has_ended_the_rest_is_flushed() {
        let mut m = Mixer::new(2);
        m.push(0, &[1.0, 1.0], 0);
        m.push(1, &[2.0, 2.0, 2.0, 2.0], 0);
        m.end(0);
        m.end(1);
        assert_eq!(mixed(&mut m, 1), [3.0, 3.0, 2.0, 2.0]);
    }

    #[test]
    fn a_stream_that_outruns_the_rest_by_over_a_second_drops_its_oldest_frames() {
        let mut m = Mixer::new(2);
        m.push(1, &[0.0, 0.0], 0);
        for k in 0..=100 {
            m.push(0, &[k as f32; 2 * 960], 0);
        }
        let queued = m.streams[0].queued.len();
        assert!(queued <= MAX_QUEUED && queued.is_multiple_of(2), "{queued}");
        assert_eq!(*m.streams[0].queued.back().unwrap(), 100.0);
    }

    #[test]
    #[should_panic(expected = "whole stereo frames")]
    fn half_a_frame_is_refused() {
        Mixer::new(1).push(0, &[1.0], 0);
    }
}

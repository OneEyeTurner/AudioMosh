//! The platform-independent half of Windows process-loopback capture: which audio sessions are
//! apps, and how the captures of several processes become one stream. Windows builds it, and so
//! do tests on every OS, so Linux runs these tests too.

use super::AppInfo;
use super::gain;
use std::collections::{HashMap, HashSet, VecDeque};

pub struct Session {
    pub pid: u32,
    pub display_name: String,
    pub exe: Option<String>,
    /// The name Windows shows for the process's package ("Apple Music"), for a packaged app.
    pub package_name: Option<String>,
}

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
    // A package's audio may come from a helper (`AMPLibraryAgent` for the Apple Music app), so
    // the package names the app, unless its name only says more than the executable's
    // ("Spotify - Music and Podcasts").
    let lower = |s: &str| s.to_lowercase();
    let package = s
        .package_name
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && stem.is_none_or(|stem| !lower(p).contains(&lower(stem))));
    let name = display
        .or(package)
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
pub(super) fn without_exe(file: &str) -> &str {
    match file.len().checked_sub(4) {
        Some(i) if file.is_char_boundary(i) && file[i..].eq_ignore_ascii_case(".exe") => &file[..i],
        _ => file,
    }
}

/// The `selected` processes to capture in include-tree mode, in order. Windows captures a
/// process with all its descendants, so AudioMosh and its ancestors are left out, as their trees
/// play AudioMosh's output, and so is any process inside another selected one's tree.
pub fn roots(selected: &[u32], parents: &HashMap<u32, u32>, own_pid: u32) -> Vec<u32> {
    // shortcut: trusts each parent pid, which Windows may have given to a new process after the
    // parent exited. Compare creation times if a process is ever wrongly left out.
    let lineage =
        |pid| std::iter::successors(Some(pid), |p| parents.get(p).copied()).take(parents.len() + 1);
    let ours: HashSet<u32> = lineage(own_pid).collect();
    let wanted: HashSet<u32> = selected
        .iter()
        .copied()
        .filter(|p| !ours.contains(p))
        .collect();
    selected
        .iter()
        .copied()
        .filter(|&p| {
            wanted.contains(&p) && !lineage(p).skip(1).any(|a| a != p && wanted.contains(&a))
        })
        .collect()
}

/// The pids among `pids` that are one of `roots` or a descendant of one, the processes a capture of
/// `roots` in include-tree mode hears, never AudioMosh's own.
pub fn in_trees(
    pids: &[u32],
    roots: &[u32],
    parents: &HashMap<u32, u32>,
    own_pid: u32,
) -> Vec<u32> {
    let roots: HashSet<u32> = roots.iter().copied().collect();
    let lineage =
        |pid| std::iter::successors(Some(pid), |p| parents.get(p).copied()).take(parents.len() + 1);
    pids.iter()
        .copied()
        .filter(|&p| p != own_pid && lineage(p).any(|a| roots.contains(&a)))
        .collect()
}

/// The index in `roots` of the captured tree that process `pid` belongs to: its own, or that of
/// its nearest ancestor among them. As in [`roots`], the walk stops at a parent that has exited,
/// and a reused pid can tie a process to a tree it never belonged to.
pub fn root_of(pid: u32, roots: &[u32], parents: &HashMap<u32, u32>) -> Option<usize> {
    std::iter::successors(Some(pid), |p| parents.get(p).copied())
        .take(parents.len() + 1)
        .find_map(|p| roots.iter().position(|&r| r == p))
}

/// One audio session's volume as Windows reports it: the master level (`ISimpleAudioVolume`, the
/// app's Volume Mixer slider), the first two channel levels (`IChannelAudioVolume`), the mute, and
/// whether the session is playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionVolume {
    pub master: f32,
    pub channels: [f32; 2],
    pub mute: bool,
    pub active: bool,
}

impl Default for SessionVolume {
    fn default() -> Self {
        SessionVolume {
            master: 1.0,
            channels: [1.0, 1.0],
            mute: false,
            active: true,
        }
    }
}

/// The left and right gains that undo the session volume of one captured process tree, from the
/// volumes of its sessions. Windows scales each stream by its session's master and channel levels
/// before process loopback hears it. Only the sessions that play count, or all of them while none
/// plays. Then no gain goes past 1: an app with only idle sessions here may play on another device
/// at its own level, and a blind boost would clip it. A muted session adds nothing, so only the
/// others count, and with every one muted the capture is silent. Sessions of one tree at different
/// levels share one capture, so each side undoes the loudest of them: none is boosted past its own
/// level. With no session known the gains are 1.
pub fn undo_sessions(sessions: &[SessionVolume]) -> [f32; 2] {
    let playing = sessions.iter().any(|s| s.active);
    let (mut any, mut loudest) = (false, None::<[f32; 2]>);
    for s in sessions.iter().filter(|s| s.active || !playing) {
        any = true;
        if s.mute {
            continue;
        }
        let level = |c: f32| s.master.clamp(0.0, 1.0) * c.clamp(0.0, 1.0);
        let side = [level(s.channels[0]), level(s.channels[1])];
        loudest = Some(match loudest {
            None => side,
            Some(l) => [l[0].max(side[0]), l[1].max(side[1])],
        });
    }
    match loudest {
        Some([l, r]) if playing => [gain::undo(l), gain::undo(r)],
        Some([l, r]) => [gain::undo(l).min(1.0), gain::undo(r).min(1.0)],
        None if any => [0.0, 0.0],
        None => [1.0, 1.0],
    }
}

/// How long the mix waits for a stream that delivers nothing. A loopback delivers a packet every
/// engine period, 10 ms on most hardware.
pub const SILENCE_WAIT_MS: u64 = 50;
const MAX_QUEUED: usize = 48_000 * 2;

struct Stream {
    queued: VecDeque<f32>,
    last_data_ms: Option<u64>,
    ended: bool,
    /// Left and right, through [`gain::apply`]. 1 until set.
    gains: [f32; 2],
}

impl Default for Stream {
    fn default() -> Self {
        Stream {
            queued: VecDeque::new(),
            last_data_ms: None,
            ended: false,
            gains: [1.0, 1.0],
        }
    }
}

/// All the streams run on the same audio engine clock, so they need no resampling and only line
/// up by waiting. No doc promises that a loopback keeps delivering while its app is silent, so a
/// stream that delivers nothing for `SILENCE_WAIT_MS` stops being waited for.
pub struct Mixer {
    streams: Vec<Stream>,
}

impl Mixer {
    pub fn new(streams: usize) -> Self {
        Self {
            streams: (0..streams).map(|_| Stream::default()).collect(),
        }
    }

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

    pub fn end(&mut self, i: usize) {
        self.streams[i].ended = true;
    }

    /// The gains stream `i` gets from the next mix on, as [`undo_sessions`] gives them.
    pub fn set_gains(&mut self, i: usize, gains: [f32; 2]) {
        self.streams[i].gains = gains;
    }

    pub fn mix(&mut self, now_ms: u64, out: &mut Vec<f32>) -> usize {
        let live = |s: &Stream| {
            !s.ended
                && s.last_data_ms
                    .is_some_and(|t| now_ms.saturating_sub(t) <= SILENCE_WAIT_MS)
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
        // shortcut: the sum is not clipped; limit it if loud apps overload the encoder.
        for s in &mut self.streams {
            let take = s.queued.len().min(n);
            let gains = s.gains;
            for (k, (o, x)) in out[start..]
                .iter_mut()
                .zip(s.queued.drain(..take))
                .enumerate()
            {
                *o += gain::apply(x, gains[k % 2]);
            }
        }
        n
    }
}

/// The audio sessions among `sessions`, each a stream with its process's pid, whose process is in
/// `pids`, and those of `keep` still listed.
pub fn sessions_in(sessions: &[AppInfo], pids: &[u32], keep: &[u32]) -> Vec<u32> {
    sessions
        .iter()
        .filter(|s| s.pid.is_some_and(|p| pids.contains(&p)) || keep.contains(&s.node))
        .map(|s| s.node)
        .collect()
}

/// An audio session's id for the stage hand-off: FNV-1a of its instance identifier, which names
/// one session of one process on one device, so an id is not reused within a run.
pub fn session_id(instance: &str) -> u32 {
    instance.bytes().fold(0x811c_9dc5, |h: u32, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(pid: u32, display: &str, exe: Option<&str>) -> Session {
        Session {
            pid,
            display_name: display.into(),
            exe: exe.map(Into::into),
            package_name: None,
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
    fn a_packaged_app_is_named_by_its_package_when_the_executable_says_less() {
        let named = |display: &str, exe: &str, package: &str| {
            let s = Session {
                package_name: Some(package.into()),
                ..session(7, display, Some(exe))
            };
            let app = apps(&[s], OWN).pop().unwrap();
            (app.name, app.binary.unwrap())
        };
        let apps_dir = r"C:\Program Files\WindowsApps\";
        let path = |exe: &str| format!("{apps_dir}{exe}");
        // The Apple Music app plays through a helper: the share is named for the app, and still
        // picks the helper by its binary.
        assert_eq!(
            named("", &path("AMPLibraryAgent.exe"), "Apple Music"),
            ("Apple Music".into(), "AMPLibraryAgent".into())
        );
        assert_eq!(
            named("", &path("AppleMusic.exe"), " Apple Music "),
            ("Apple Music".into(), "AppleMusic".into())
        );
        // A package name that holds the executable's keeps the shorter one.
        let spotify = named("", &path("Spotify.exe"), "Spotify - Music and Podcasts");
        assert_eq!(spotify.0, "Spotify");
        assert_eq!(named("", &path("iTunes.exe"), "iTunes").0, "iTunes");
        // The session's own name still wins, and an empty package name is none.
        assert_eq!(
            named("Radio", &path("AMPLibraryAgent.exe"), "Apple Music").0,
            "Radio"
        );
        assert_eq!(
            named("", &path("AMPLibraryAgent.exe"), " ").0,
            "AMPLibraryAgent"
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

    #[test]
    fn audiomosh_and_its_ancestors_are_never_captured() {
        // explorer 10 > terminal 20 > AudioMosh, and Spotify 30 elsewhere.
        let parents = HashMap::from([(OWN, 20), (20, 10), (30, 1)]);
        assert_eq!(roots(&[10, 20, OWN, 30], &parents, OWN), [30]);
    }

    #[test]
    fn a_process_inside_another_selected_tree_is_captured_once() {
        // 31 and its child 32 run under 30.
        let parents = HashMap::from([(OWN, 1), (31, 30), (32, 31), (40, 1)]);
        assert_eq!(roots(&[32, 30, 40, 31], &parents, OWN), [30, 40]);
    }

    #[test]
    fn a_sibling_of_audiomosh_is_captured_though_their_parent_is_refused() {
        // The terminal 20 started both AudioMosh and app 21.
        let parents = HashMap::from([(OWN, 20), (21, 20)]);
        assert_eq!(roots(&[20, 21], &parents, OWN), [21]);
    }

    #[test]
    fn a_tree_holds_its_root_and_every_descendant_but_audiomosh() {
        // 1 starts 2, which starts 3; 4 stands alone; AudioMosh (9) runs under 2.
        let parents = HashMap::from([(1, 0), (2, 1), (3, 2), (4, 0), (9, 2)]);
        assert_eq!(in_trees(&[1, 2, 3, 4, 9], &[2], &parents, 9), [2, 3]);
        assert_eq!(in_trees(&[3, 4], &[1, 4], &parents, 9), [3, 4]);
        assert!(in_trees(&[1, 4], &[], &parents, 9).is_empty());
        // A loop in the parents ends the walk.
        let looped = HashMap::from([(5, 6), (6, 5)]);
        assert!(in_trees(&[5], &[7], &looped, 9).is_empty());
    }

    #[test]
    fn a_parent_loop_ends_the_walk() {
        // Pid 0 is its own parent, and a reused pid can close a loop.
        let parents = HashMap::from([(OWN, 0), (0, 0), (7, 8), (8, 7), (9, 0)]);
        assert_eq!(roots(&[7, 9], &parents, OWN), [7, 9]);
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
        m.push(0, &[1.0, 1.0], 20);
        assert!(mixed(&mut m, 20).is_empty(), "still waiting for stream 1");
        m.push(0, &[1.0, 1.0], 55);
        assert_eq!(mixed(&mut m, 55), [1.0, 1.0, 1.0, 1.0]);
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

    fn level(master: f32, l: f32, r: f32, mute: bool) -> SessionVolume {
        SessionVolume {
            master,
            channels: [l, r],
            mute,
            active: true,
        }
    }

    #[test]
    fn the_session_volume_is_undone_per_side() {
        assert_eq!(undo_sessions(&[level(0.25, 1.0, 1.0, false)]), [4.0, 4.0]);
        let [l, r] = undo_sessions(&[level(0.5, 1.0, 0.2, false)]);
        assert!((l - 2.0).abs() < 1e-6 && (r - 10.0).abs() < 1e-5, "{l} {r}");
        assert_eq!(undo_sessions(&[]), [1.0, 1.0], "no session known");
    }

    #[test]
    fn a_muted_session_stays_silent_and_one_under_the_floor_too() {
        assert_eq!(undo_sessions(&[level(1.0, 1.0, 1.0, true)]), [0.0, 0.0]);
        assert_eq!(undo_sessions(&[level(0.0005, 1.0, 1.0, false)]), [0.0, 0.0]);
        assert_eq!(undo_sessions(&[level(0.0, 1.0, 1.0, false)]), [0.0, 0.0]);
        // A muted session among others adds nothing, so only the others count.
        assert_eq!(
            undo_sessions(&[level(1.0, 1.0, 1.0, true), level(0.5, 1.0, 1.0, false)]),
            [2.0, 2.0]
        );
    }

    #[test]
    fn sessions_of_one_tree_at_different_levels_undo_the_loudest() {
        let [l, r] = undo_sessions(&[level(0.25, 1.0, 1.0, false), level(0.5, 1.0, 0.1, false)]);
        assert!((l - 2.0).abs() < 1e-6 && (r - 4.0).abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn only_playing_sessions_count_while_any_plays() {
        let idle = SessionVolume {
            active: false,
            ..level(1.0, 1.0, 1.0, false)
        };
        let playing = level(0.25, 1.0, 1.0, false);
        assert_eq!(undo_sessions(&[idle, playing]), [4.0, 4.0]);
        assert_eq!(undo_sessions(&[idle]), [1.0, 1.0]);
        // Idle here at 0.25, perhaps playing on another device: no blind boost.
        let quiet_idle = SessionVolume {
            active: false,
            ..playing
        };
        assert_eq!(undo_sessions(&[quiet_idle]), [1.0, 1.0]);
        let low_idle = SessionVolume {
            active: false,
            ..level(0.0005, 1.0, 1.0, false)
        };
        assert_eq!(undo_sessions(&[low_idle]), [0.0, 0.0], "under the floor");
        let muted_idle = SessionVolume { mute: true, ..idle };
        assert_eq!(undo_sessions(&[muted_idle]), [0.0, 0.0]);
    }

    #[test]
    fn several_apps_at_different_session_volumes_each_come_back_at_full_level() {
        // App 0 plays 0.5 at session volume 0.25, app 1 plays -0.4 at 0.1.
        let mut m = Mixer::new(2);
        m.push(0, &[0.125, 0.125], 0);
        m.push(1, &[-0.04, -0.04], 0);
        m.set_gains(0, undo_sessions(&[level(0.25, 1.0, 1.0, false)]));
        m.set_gains(1, undo_sessions(&[level(0.1, 1.0, 1.0, false)]));
        let out = mixed(&mut m, 1);
        assert!(out.iter().all(|x| (x - 0.1).abs() < 1e-6), "{out:?}");
    }

    #[test]
    fn a_session_belongs_to_the_tree_of_its_nearest_captured_ancestor() {
        // 1 → 10 → 11 → 12, and 2 on its own.
        let parents = HashMap::from([(10, 1), (11, 10), (12, 11), (2, 0), (0, 0)]);
        let roots = [10, 2];
        assert_eq!(root_of(12, &roots, &parents), Some(0));
        assert_eq!(root_of(10, &roots, &parents), Some(0));
        assert_eq!(root_of(2, &roots, &parents), Some(1));
        assert_eq!(
            root_of(1, &roots, &parents),
            None,
            "a parent is outside the tree"
        );
        assert_eq!(root_of(0, &roots, &parents), None, "a loop ends");
        assert_eq!(root_of(99, &roots, &parents), None, "an unknown process");
    }

    #[test]
    fn mixer_gains_apply_per_side_and_a_boost_is_clamped() {
        let mut m = Mixer::new(1);
        m.set_gains(0, [2.0, 0.5]);
        m.push(0, &[0.25, 0.25, 0.9, 0.9], 0);
        assert_eq!(mixed(&mut m, 0), [0.5, 0.125, 1.0, 0.45]);
    }

    #[test]
    #[should_panic(expected = "whole stereo frames")]
    fn half_a_frame_is_refused() {
        Mixer::new(1).push(0, &[1.0], 0);
    }

    #[test]
    fn a_tree_picks_every_session_of_its_processes_and_keeps_those_held() {
        let session = |node, pid| AppInfo {
            node,
            name: format!("pid {pid}"),
            node_name: String::new(),
            binary: None,
            pid: Some(pid),
        };
        let sessions = [
            session(10, 1),
            session(11, 1),
            session(20, 2),
            session(30, 3),
        ];
        assert_eq!(sessions_in(&sessions, &[1], &[]), [10, 11]);
        assert_eq!(sessions_in(&sessions, &[1], &[30, 99]), [10, 11, 30]);
        assert!(sessions_in(&sessions, &[], &[]).is_empty());
    }

    #[test]
    fn a_session_id_is_fnv_1a_of_its_instance_identifier() {
        assert_eq!(session_id(""), 0x811c_9dc5);
        assert_eq!(session_id("a"), 0xe40c_292c);
        let a = r"{0.0.0.00000000}.{guid-a}|\Device\HarddiskVolume3\Spotify.exe%b{x}|1%b4242";
        let b = r"{0.0.0.00000000}.{guid-b}|\Device\HarddiskVolume3\Spotify.exe%b{x}|1%b4242";
        assert_ne!(session_id(a), session_id(b), "one app on two devices");
    }
}

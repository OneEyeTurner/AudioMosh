//! Which media players belong to a shared app. Pure, so every OS builds and tests it.
//!
//! A player is an MPRIS service on the session bus. The bus reports the process that owns its
//! connection. A shared app is one or more PipeWire streams, each with the pid and binary of the
//! process that plays it. A browser or an Electron app plays from a child process, while its
//! browser process owns the player, so a player matches a stream when its process is the stream's
//! own or an ancestor that runs the same executable. A pid is trusted only when the process at that
//! pid runs the binary the stream reports: a Flatpak app reports a pid from inside its sandbox,
//! which names some other process outside it. When no player matches by pid, players match by
//! name: the bus name, `Identity` or `DesktopEntry` equal to the app's name or binary.

use super::super::capture::{AppInfo, AppMatch};

/// The MPRIS name prefix.
pub const PREFIX: &str = "org.mpris.MediaPlayer2.";
/// How far up the process tree a player may sit above the stream's process.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    /// The well-known name, `org.mpris.MediaPlayer2.<something>`.
    pub name: String,
    /// The unique name of the connection that owns `name`.
    pub owner: String,
    pub pid: Option<u32>,
    pub identity: Option<String>,
    pub desktop_entry: Option<String>,
}

#[cfg(target_os = "linux")]
impl PlayerInfo {
    /// The player as the hand-off records it.
    pub fn player_ref(&self) -> super::PlayerRef {
        super::PlayerRef {
            name: self.name.clone(),
            owner: self.owner.clone(),
        }
    }
}

/// The process tree, as `/proc` shows it.
pub trait Procs {
    fn parent(&self, pid: u32) -> Option<u32>;
    /// The file name of the process's executable.
    fn exe(&self, pid: u32) -> Option<String>;
    /// The process's command name: the start of its `argv[0]` file name, at most 15 bytes.
    fn comm(&self, pid: u32) -> Option<String>;
}

/// The longest command name Linux keeps.
const COMM_LEN: usize = 15;

/// The names a player goes by: its bus name without the prefix and without the `.instance<n>`
/// suffix that browsers add, its `Identity` and its whole `DesktopEntry`. Not the entry's last
/// dotted part: `Client` or `Music` would match any app with that generic name.
fn player_names(p: &PlayerInfo) -> Vec<&str> {
    let mut names = Vec::new();
    if let Some(rest) = p.name.strip_prefix(PREFIX) {
        let base = rest.split(".instance").next().unwrap_or(rest);
        names.push(base);
    }
    names.extend(p.identity.as_deref());
    names.extend(p.desktop_entry.as_deref());
    names.retain(|n| !n.is_empty());
    names
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// What the process at `pid` runs: its executable's file name, else its command name.
fn program(procs: &impl Procs, pid: u32) -> Option<String> {
    procs.exe(pid).or_else(|| procs.comm(pid))
}

/// The stream's pid and program, if the process at that pid runs the stream's binary. A pulse
/// client reports its executable's file name, a native client its `argv[0]`, which Linux keeps
/// as the command name, cut to 15 bytes.
fn trusted_pid(app: &AppInfo, procs: &impl Procs) -> Option<(u32, String)> {
    let (pid, binary) = (app.pid?, app.binary.as_deref()?);
    let short: String = binary.chars().take(COMM_LEN).collect();
    let runs = procs.exe(pid).is_some_and(|e| same(&e, binary))
        || procs.comm(pid).is_some_and(|c| same(&c, &short));
    runs.then(|| program(procs, pid))
        .flatten()
        .map(|p| (pid, p))
}

/// True when `player` is `pid` or an ancestor of it that runs the same `program`.
fn owns(player: u32, pid: u32, prog: &str, procs: &impl Procs) -> bool {
    let mut at = pid;
    for _ in 0..=MAX_DEPTH {
        if at == player {
            return at == pid || program(procs, at).is_some_and(|p| same(&p, prog));
        }
        match procs.parent(at) {
            Some(up) if up > 1 && up != at => at = up,
            _ => return false,
        }
    }
    false
}

/// Players, AudioMosh's own left out, whose process plays one of the streams `apps`, or is an
/// ancestor of one that runs the same program.
fn by_pid<'p>(
    players: &'p [PlayerInfo],
    apps: &[AppInfo],
    procs: &impl Procs,
    own_pid: u32,
) -> Vec<&'p PlayerInfo> {
    let trusted: Vec<(u32, String)> = apps
        .iter()
        .filter(|a| a.pid != Some(own_pid))
        .filter_map(|a| trusted_pid(a, procs))
        .collect();
    players
        .iter()
        .filter(|p| p.pid != Some(own_pid))
        .filter(|p| {
            p.pid
                .is_some_and(|pp| trusted.iter().any(|(pid, exe)| owns(pp, *pid, exe, procs)))
        })
        .collect()
}

/// Players, AudioMosh's own left out, with a name equal to a stream's name or binary or to one
/// of `wanted`.
fn by_name<'p>(
    players: &'p [PlayerInfo],
    apps: &[AppInfo],
    wanted: &[AppMatch],
    own_pid: u32,
) -> Vec<&'p PlayerInfo> {
    let mut known: Vec<&str> = Vec::new();
    for a in apps.iter().filter(|a| a.pid != Some(own_pid)) {
        known.push(&a.name);
        known.extend(a.binary.as_deref());
    }
    known.extend(wanted.iter().map(|m| match m {
        AppMatch::Binary(s) | AppMatch::Name(s) => s.as_str(),
    }));
    players
        .iter()
        .filter(|p| p.pid != Some(own_pid))
        .filter(|p| {
            player_names(p)
                .iter()
                .any(|n| known.iter().any(|k| same(n, k)))
        })
        .collect()
}

/// The players of a shared app, AudioMosh's own left out: those that match one of its streams
/// `apps` by pid, or if none does, those whose name matches a stream's name or binary or one of
/// `wanted`, the names the share was made with. A paused player may have closed its stream.
pub fn for_apps<'p>(
    players: &'p [PlayerInfo],
    apps: &[AppInfo],
    wanted: &[AppMatch],
    procs: &impl Procs,
    own_pid: u32,
) -> Vec<&'p PlayerInfo> {
    let pid = by_pid(players, apps, procs, own_pid);
    if pid.is_empty() {
        by_name(players, apps, wanted, own_pid)
    } else {
        pid
    }
}

/// The players a pick may play: those [`for_apps`] gives, except that a browser-style player, one
/// with `.instance` in its bus name, counts only when it matches by pid. Its base name, such as
/// `chromium`, is every Chromium and Electron app's, so a match by name could start another app's
/// paused media.
pub fn to_play<'p>(
    players: &'p [PlayerInfo],
    apps: &[AppInfo],
    wanted: &[AppMatch],
    procs: &impl Procs,
    own_pid: u32,
) -> Vec<&'p PlayerInfo> {
    let pid = by_pid(players, apps, procs, own_pid);
    if !pid.is_empty() {
        return pid;
    }
    by_name(players, apps, wanted, own_pid)
        .into_iter()
        .filter(|p| !p.name.contains(".instance"))
        .collect()
}

/// Every player but AudioMosh's own and those of the excluded apps, for a share of everything.
/// An excluded app's player is skipped when it matches by pid or by name, so one with no stream
/// right now is skipped too.
pub fn all_but<'p>(
    players: &'p [PlayerInfo],
    excluded: &[AppInfo],
    except: &[AppMatch],
    procs: &impl Procs,
    own_pid: u32,
) -> Vec<&'p PlayerInfo> {
    let mut skip = by_pid(players, excluded, procs, own_pid);
    skip.extend(by_name(players, excluded, except, own_pid));
    players
        .iter()
        .filter(|p| p.pid != Some(own_pid) && !skip.contains(p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// pid to (parent, exe).
    struct Tree(HashMap<u32, (u32, &'static str)>);

    impl Procs for Tree {
        fn parent(&self, pid: u32) -> Option<u32> {
            self.0.get(&pid).map(|p| p.0)
        }
        fn exe(&self, pid: u32) -> Option<String> {
            self.0.get(&pid).map(|p| p.1.to_owned())
        }
        fn comm(&self, pid: u32) -> Option<String> {
            self.exe(pid).map(|e| e.chars().take(COMM_LEN).collect())
        }
    }

    fn tree() -> Tree {
        Tree(HashMap::from([
            (2, (1, "kthreadd")),
            (100, (1, "systemd")),
            (200, (100, "chrome")),  // browser process, owns the player
            (210, (200, "chrome")),  // audio utility process
            (300, (100, "spotify")), // plays and owns its player
            (400, (100, "kitty")),   // a terminal
            (410, (400, "mpv")),     // started from it
            (500, (100, "audiomosh")),
            (600, (100, "bwrap")), // a Flatpak sandbox
        ]))
    }

    fn player(name: &str, pid: u32) -> PlayerInfo {
        PlayerInfo {
            name: format!("{PREFIX}{name}"),
            owner: format!(":1.{pid}"),
            pid: Some(pid),
            identity: None,
            desktop_entry: None,
        }
    }

    fn app(name: &str, binary: Option<&str>, pid: Option<u32>) -> AppInfo {
        AppInfo {
            node: pid.unwrap_or(0),
            name: name.into(),
            node_name: name.into(),
            binary: binary.map(Into::into),
            pid,
        }
    }

    fn names(ps: &[&PlayerInfo]) -> Vec<String> {
        ps.iter()
            .map(|p| p.name[PREFIX.len()..].to_owned())
            .collect()
    }

    const OWN: u32 = 500;

    #[test]
    fn a_browser_player_owns_the_audio_of_its_child_process() {
        let players = [player("chromium.instance200", 200), player("spotify", 300)];
        let apps = [app("Chromium", Some("chrome"), Some(210))];
        assert_eq!(
            names(&for_apps(&players, &apps, &[], &tree(), OWN)),
            ["chromium.instance200"]
        );
    }

    #[test]
    fn a_player_that_plays_its_own_audio_matches_by_pid() {
        let players = [player("chromium.instance200", 200), player("spotify", 300)];
        let apps = [app("spotify", Some("spotify"), Some(300))];
        assert_eq!(
            names(&for_apps(&players, &apps, &[], &tree(), OWN)),
            ["spotify"]
        );
    }

    #[test]
    fn an_ancestor_running_another_program_does_not_match() {
        // The terminal owns a player, and mpv plays from a child of it.
        let players = [player("kitty", 400)];
        let apps = [app("mpv", Some("mpv"), Some(410))];
        assert!(for_apps(&players, &apps, &[], &tree(), OWN).is_empty());
    }

    #[test]
    fn a_sandboxed_pid_is_not_trusted_and_the_name_decides() {
        // A Flatpak Spotify reports pid 2 from inside its sandbox. Host pid 2 is kthreadd. Its
        // player's connection runs through a D-Bus proxy, so the bus reports the proxy's pid.
        let mut sandboxed = player("spotify", 600);
        sandboxed.desktop_entry = Some("com.spotify.Client".into());
        let players = [sandboxed, player("vlc", 2)];
        let apps = [app("spotify", Some("spotify"), Some(2))];
        assert_eq!(
            names(&for_apps(&players, &apps, &[], &tree(), OWN)),
            ["spotify"]
        );
    }

    #[test]
    fn names_match_identity_desktop_entry_and_bus_name_without_instance() {
        let mut firefox = player("firefox.instance_1_42", 9_000);
        firefox.identity = Some("Mozilla Firefox".into());
        let mut cider = player("cider", 9_001);
        cider.desktop_entry = Some("sh.cider.Cider".into());
        let players = [firefox, cider, player("vlc", 9_002)];
        for (app, want) in [
            (app("Firefox", None, None), "firefox.instance_1_42"),
            (app("Mozilla Firefox", None, None), "firefox.instance_1_42"),
            (app("x", Some("FIREFOX"), None), "firefox.instance_1_42"),
            (app("Cider", None, None), "cider"),
        ] {
            assert_eq!(
                names(&for_apps(&players, &[app], &[], &tree(), OWN)),
                [want],
                "{want}"
            );
        }
        assert!(for_apps(&players, &[app("mpv", None, None)], &[], &tree(), OWN).is_empty());
    }

    #[test]
    fn a_player_whose_app_has_no_stream_matches_the_name_the_share_was_made_with() {
        let players = [player("chromium.instance200", 200), player("spotify", 300)];
        let wanted = [
            AppMatch::Name("Chromium".into()),
            AppMatch::Binary("chrome".into()),
        ];
        assert_eq!(
            names(&for_apps(&players, &[], &wanted, &tree(), OWN)),
            ["chromium.instance200"]
        );
    }

    #[test]
    fn a_pid_match_wins_over_name_matches() {
        let players = [player("chromium.instance200", 200), player("chrome", 9_000)];
        let apps = [app("chrome", Some("chrome"), Some(210))];
        assert_eq!(
            names(&for_apps(&players, &apps, &[], &tree(), OWN)),
            ["chromium.instance200"]
        );
    }

    #[test]
    fn a_pick_plays_a_browser_player_only_when_it_matches_by_pid() {
        // An Electron app's player goes by `chromium` too.
        let players = [
            player("chromium.instance200", 200),
            player("chromium.instance9000", 9_000),
            player("spotify", 300),
        ];
        let wanted = [AppMatch::Name("Chromium".into())];
        assert_eq!(
            names(&for_apps(&players, &[], &wanted, &tree(), OWN)).len(),
            2,
            "pause and now-playing still match both by name"
        );
        assert!(to_play(&players, &[], &wanted, &tree(), OWN).is_empty());
        let apps = [app("Chromium", Some("chrome"), Some(210))];
        assert_eq!(
            names(&to_play(&players, &apps, &wanted, &tree(), OWN)),
            ["chromium.instance200"]
        );
        // A player without an instance suffix, such as a Flatpak Spotify, still plays by name.
        let wanted = [AppMatch::Name("Spotify".into())];
        assert_eq!(
            names(&to_play(&players, &[], &wanted, &tree(), OWN)),
            ["spotify"]
        );
    }

    #[test]
    fn audiomosh_is_never_a_player_or_an_app() {
        let players = [player("audiomosh", OWN)];
        let apps = [app("audiomosh", Some("audiomosh"), Some(OWN))];
        assert!(for_apps(&players, &apps, &[], &tree(), OWN).is_empty());
        assert!(all_but(&players, &[], &[], &tree(), OWN).is_empty());
    }

    #[test]
    fn everything_skips_excluded_apps() {
        let players = [player("spotify", 300), player("vesktop", 9_000)];
        let excluded = [app("vesktop", Some("vesktop"), None)];
        assert_eq!(
            names(&all_but(&players, &excluded, &[], &tree(), OWN)),
            ["spotify"]
        );
        // An excluded app with no stream right now, beside one matched by pid.
        let players = [
            player("chromium.instance200", 200),
            player("vesktop", 9_000),
            player("spotify", 300),
        ];
        let excluded = [app("chromium", Some("chromium"), Some(201))];
        let except = [AppMatch::Binary("Vesktop".into())];
        assert_eq!(
            names(&all_but(&players, &excluded, &except, &tree(), OWN)),
            ["spotify"]
        );
    }

    #[test]
    fn a_generic_last_part_of_a_desktop_entry_matches_nothing() {
        let mut spotify = player("spotify", 9_000);
        spotify.desktop_entry = Some("com.spotify.Client".into());
        let players = [spotify];
        assert!(for_apps(&players, &[app("Client", None, None)], &[], &tree(), OWN).is_empty());
        let whole = app("com.spotify.Client", None, None);
        assert_eq!(
            names(&for_apps(&players, &[whole], &[], &tree(), OWN)),
            ["spotify"]
        );
    }

    #[test]
    fn a_native_client_named_by_argv0_is_trusted_by_its_command_name() {
        // python3 runs as python3.12, and a native client reports argv[0].
        let t = Tree(HashMap::from([(700, (100, "python3.12"))]));
        struct Comm(Tree);
        impl Procs for Comm {
            fn parent(&self, pid: u32) -> Option<u32> {
                self.0.parent(pid)
            }
            fn exe(&self, pid: u32) -> Option<String> {
                self.0.exe(pid)
            }
            fn comm(&self, _: u32) -> Option<String> {
                Some("python3".into())
            }
        }
        let players = [player("myplayer", 700)];
        let apps = [app("My Player", Some("python3"), Some(700))];
        assert_eq!(
            names(&for_apps(&players, &apps, &[], &Comm(t), OWN)),
            ["myplayer"]
        );
    }

    #[test]
    fn a_process_tree_with_a_loop_ends() {
        let looped = Tree(HashMap::from([(7, (8, "x")), (8, (7, "x"))]));
        let players = [player("p", 9)];
        let apps = [app("x", Some("x"), Some(7))];
        assert!(for_apps(&players, &apps, &[], &looped, OWN).is_empty());
    }
}

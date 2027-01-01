//! Which Windows media sessions belong to a share. Pure, so every OS tests it.
//!
//! A session of the System Media Transport Controls names its app by an Application User Model
//! ID and carries no pid. Unpackaged apps name an executable (`Spotify.exe`) or a bare id that is
//! the binary's name (`Chrome`, `MSEdge`, with suffixes after a dot for some installs). Packaged
//! apps name `Family!App` (`SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify`,
//! `AppleInc.AppleMusicWin_nzyj5cx40ttqa!App`), where the family is the package's name and a hash
//! of its publisher. The app's own processes report that id through `GetApplicationUserModelId`,
//! and every process of the package, a helper that plays the audio included, reports the family
//! through `GetPackageFamilyName`. Electron apps name a reverse-DNS id that ends in the app
//! (`com.squirrel.Discord.Discord`, `dev.vencord.vesktop`). Firefox names a hash of its install
//! folder, which matches nothing, so a Firefox share shows no song.
//!
//! Nothing here comes from a peer: the ids, the families and the process list are this machine's.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::Target;
use crate::capture::{AppInfo, AppMatch};

/// One process a share captures, as matching needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ident {
    /// The executable's name without `.exe`.
    pub binary: Option<String>,
    /// The process's packaged AUMID, if it is a packaged app.
    pub packaged: Option<String>,
    /// The package families of the process and of the processes it started, which its capture
    /// hears too. Never its parent's: the app that started a browser is not in the browser's share.
    pub families: Vec<String>,
}

/// One row of the process list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    /// The executable's name without `.exe`.
    pub binary: String,
}

/// What Windows says of one process's package. Both are `None` for an unpackaged process, and
/// `aumid` is `None` for a packaged process that is no app of its own, such as a helper.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    pub aumid: Option<String>,
    pub family: Option<String>,
}

/// The rule by which a session belongs to a share's apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A shared process reports the session's own AUMID.
    Aumid,
    /// A shared process, or one it started, is of the AUMID's package family.
    Family,
    /// The AUMID names a shared binary, or a name the share was made with.
    Name,
}

/// The processes of the apps `ms` picks: those among `playing`, the apps that hold an audio
/// session, and every process in `procs` whose binary `ms` names, since a paused player may have
/// closed its session and an app may play on a device the list does not cover. Never `own_pid`.
/// `package` reads one process's package, and is asked once per process.
pub fn idents(
    playing: &[AppInfo],
    ms: &[AppMatch],
    procs: &[Proc],
    own_pid: u32,
    package: impl Fn(u32) -> Package,
) -> Vec<Ident> {
    let named = |binary: &str| {
        ms.iter().any(|m| {
            let (AppMatch::Binary(s) | AppMatch::Name(s)) = m;
            s.trim().eq_ignore_ascii_case(binary)
        })
    };
    let heard = playing
        .iter()
        .filter(|a| ms.iter().any(|m| m.matches(a)))
        .filter_map(|a| Some((a.pid?, a.binary.clone())));
    let running = procs
        .iter()
        .filter(|p| named(&p.binary))
        .map(|p| (p.pid, Some(p.binary.clone())));
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs.iter().filter(|p| p.pid != p.parent) {
        children.entry(p.parent).or_default().push(p.pid);
    }
    let mut packages: HashMap<u32, Package> = HashMap::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (pid, binary) in heard.chain(running) {
        if pid == 0 || pid == own_pid || !seen.insert(pid) {
            continue;
        }
        // shortcut: trusts each parent pid, which Windows may have given to a new process after
        // the parent exited, as `loopback::roots` does for the capture of the same tree.
        let mut tree = vec![pid];
        let mut at = 0;
        while let Some(&p) = tree.get(at) {
            at += 1;
            for &c in children.get(&p).into_iter().flatten() {
                if c != own_pid && !tree.contains(&c) {
                    tree.push(c);
                }
            }
        }
        let mut of = |p: u32| packages.entry(p).or_insert_with(|| package(p)).clone();
        let packaged = of(pid).aumid;
        let mut families: Vec<String> = Vec::new();
        for f in tree.into_iter().filter_map(|p| of(p).family) {
            if !families.iter().any(|g| g.eq_ignore_ascii_case(&f)) {
                families.push(f);
            }
        }
        out.push(Ident {
            binary,
            packaged,
            families,
        });
    }
    out
}

/// The package family a packaged AUMID names: the part before its one `!`. `None` for any other
/// id.
fn family(aumid: &str) -> Option<&str> {
    let (family, app) = aumid.split_once('!')?;
    (!family.is_empty() && !app.is_empty() && !app.contains('!')).then_some(family)
}

/// The names an unpackaged AUMID gives its app: the part before the first dot or `!` (`Spotify`
/// for `Spotify.exe`, `Chrome` for `Chrome.UserData`), and for a reverse-DNS id of three or more
/// parts with no `!`, the last part as well (`Discord` for `com.squirrel.Discord.Discord`).
fn names(aumid: &str) -> impl Iterator<Item = &str> {
    let head = aumid.split(['.', '!']).next().unwrap_or(aumid);
    let dns = !aumid.contains('!') && aumid.split('.').count() >= 3;
    let tail = aumid.rsplit('.').next().filter(|_| dns);
    std::iter::once(head).chain(tail).filter(|n| !n.is_empty())
}

/// The rule by which the session's AUMID belongs to `procs` or to the names `ms` gives: it is one
/// of their packaged ids, else its package family is one of theirs, whole and not in part, else
/// it names one of their binaries or one of the names. `None` when it belongs to none.
pub fn belongs(aumid: &str, procs: &[Ident], ms: &[AppMatch]) -> Option<Why> {
    let aumid = aumid.trim();
    if aumid.is_empty() {
        return None;
    }
    let packaged = procs.iter().filter_map(|p| p.packaged.as_deref());
    if packaged.into_iter().any(|p| p.eq_ignore_ascii_case(aumid)) {
        return Some(Why::Aumid);
    }
    let mut families = procs.iter().flat_map(|p| &p.families);
    if family(aumid).is_some_and(|f| families.any(|g| g.eq_ignore_ascii_case(f))) {
        return Some(Why::Family);
    }
    let binaries = procs.iter().filter_map(|p| p.binary.as_deref());
    let given = ms.iter().map(|m| {
        let (AppMatch::Binary(s) | AppMatch::Name(s)) = m;
        s.trim()
    });
    let mut known = binaries.chain(given);
    known
        .any(|k| names(aumid).any(|n| n.eq_ignore_ascii_case(k)))
        .then_some(Why::Name)
}

/// Whether the share should read the session with this AUMID. `procs` are the processes of the
/// shared apps for an app share, and of the excluded apps for a share of everything.
pub fn wanted(target: &Target, aumid: &str, procs: &[Ident]) -> bool {
    match target {
        Target::Apps(ms) => belongs(aumid, procs, ms).is_some(),
        Target::Everything { except } => belongs(aumid, procs, except).is_none(),
    }
}

/// What the log says of a share's match: each media session's AUMID with the rule that took it, then
/// the processes it was matched against. The same for the same sessions and processes in any order.
pub fn report(target: &Target, aumids: &[String], procs: &[Ident]) -> String {
    fn list(rows: impl Iterator<Item = String>) -> String {
        let rows: BTreeSet<String> = rows.collect();
        if rows.is_empty() {
            return "none".into();
        }
        rows.into_iter().collect::<Vec<_>>().join(", ")
    }
    let sessions = aumids.iter().filter(|id| !id.trim().is_empty()).map(|id| {
        let verdict = match target {
            Target::Apps(ms) => match belongs(id, procs, ms) {
                Some(why) => format!("matched: {why:?}"),
                None => "unmatched".into(),
            },
            Target::Everything { except } => match belongs(id, procs, except) {
                Some(why) => format!("excluded: {why:?}"),
                None => "kept".into(),
            },
        };
        format!("{id} {verdict}")
    });
    let processes = procs.iter().map(|p| {
        format!(
            "{} (AUMID {}, families {})",
            p.binary.as_deref().unwrap_or("unnamed"),
            p.packaged.as_deref().unwrap_or("none"),
            list(p.families.iter().cloned()),
        )
    });
    format!(
        "{}; sessions: {}; processes: {}",
        target.for_log(),
        list(sessions),
        list(processes)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(b: &str) -> Ident {
        Ident {
            binary: Some(b.into()),
            ..Ident::default()
        }
    }

    fn apps(ms: &[&str]) -> Target {
        Target::Apps(ms.iter().map(|m| AppMatch::Binary((*m).into())).collect())
    }

    #[test]
    fn unpackaged_apps_match_by_executable_or_bare_id() {
        let spotify = apps(&["Spotify"]);
        assert!(wanted(&spotify, "Spotify.exe", &[exe("Spotify")]));
        assert!(wanted(&spotify, "spotify.exe", &[]), "by the share's name");
        assert!(!wanted(&spotify, "Chrome", &[exe("Spotify")]));
        let chrome = apps(&["chrome"]);
        assert!(wanted(&chrome, "Chrome", &[exe("chrome")]));
        assert!(wanted(&chrome, "Chrome.ABCDEF123", &[exe("chrome")]));
        assert!(wanted(&apps(&["msedge"]), "MSEdge", &[exe("msedge")]));
    }

    #[test]
    fn packaged_apps_match_only_their_own_processes_id() {
        let id = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
        let store = Ident {
            binary: Some("Spotify".into()),
            packaged: Some(id.into()),
            families: Vec::new(),
        };
        assert!(wanted(&apps(&["Spotify"]), id, &[store]));
        // Without the process's own id, the head `SpotifyAB` names no binary.
        assert!(!wanted(&apps(&["Spotify"]), id, &[exe("Spotify")]));
    }

    #[test]
    fn a_session_the_share_does_not_capture_is_never_read() {
        // Firefox's AUMID is a hash of its folder.
        assert!(!wanted(
            &apps(&["firefox"]),
            "308046B0AF4A39CB",
            &[exe("firefox")]
        ));
        assert!(!wanted(&apps(&["Spotify"]), "", &[exe("Spotify")]));
        assert!(!wanted(&apps(&["Spotify"]), "!Spotify", &[exe("Spotify")]));
        assert!(!wanted(&Target::Apps(vec![]), "Spotify.exe", &[]));
    }

    #[test]
    fn a_share_of_everything_reads_all_but_the_excluded() {
        let everything = Target::Everything {
            except: vec![AppMatch::Name("Discord".into())],
        };
        assert!(wanted(&everything, "Spotify.exe", &[]));
        assert!(!wanted(&everything, "Discord.exe", &[]));
        let defaults = Target::Everything {
            except: crate::capture::default_exclusions(),
        };
        // Electron apps installed by Squirrel or electron-builder, as their sessions name them.
        assert!(!wanted(&defaults, "com.squirrel.Discord.Discord", &[]));
        assert!(!wanted(&defaults, "dev.vencord.vesktop", &[]));
        assert!(wanted(&defaults, "com.squirrel.slack.slack", &[]));
    }

    #[test]
    fn electron_apps_match_by_the_end_of_their_reverse_dns_id() {
        let discord = apps(&["Discord"]);
        assert!(wanted(&discord, "com.squirrel.Discord.Discord", &[]));
        assert!(!wanted(&discord, "com.squirrel.slack.slack", &[]));
        // Two parts are a binary and a suffix, not a reverse-DNS id.
        assert!(!wanted(&apps(&["UserData"]), "Chrome.UserData", &[]));
        // A packaged id's app part never names a binary.
        assert!(!wanted(&apps(&["Spotify"]), "a.b.SpotifyAB_x!Spotify", &[]));
    }

    const APPLE_MUSIC: &str = "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App";
    const APPLE_FAMILY: &str = "AppleInc.AppleMusicWin_nzyj5cx40ttqa";
    const ITUNES: &str = "AppleInc.iTunes_nzyj5cx40ttqa!iTunes";
    const ITUNES_FAMILY: &str = "AppleInc.iTunes_nzyj5cx40ttqa";
    const SPOTIFY: &str = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
    const SPOTIFY_FAMILY: &str = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0";

    /// A machine's processes: pid, parent, binary, and the package of the packaged ones.
    type Machine = [(
        u32,
        u32,
        &'static str,
        Option<(&'static str, Option<&'static str>)>,
    )];

    /// A session host started every app (1), and AudioMosh is 90.
    const MACHINE: &Machine = &[
        (1, 0, "svchost", None),
        // The Apple Music app, and a helper of its package that reports no AUMID.
        (10, 1, "AppleMusic", Some((APPLE_FAMILY, Some(APPLE_MUSIC)))),
        (11, 10, "AMPLibraryAgent", Some((APPLE_FAMILY, None))),
        // An unpackaged process the app started.
        (12, 10, "AppleMusicHelper", None),
        // iTunes from the Store, and from Apple's installer.
        (20, 1, "iTunes", Some((ITUNES_FAMILY, Some(ITUNES)))),
        (21, 1, "iTunes", None),
        // Spotify from the Store, and from its installer.
        (30, 1, "Spotify", Some((SPOTIFY_FAMILY, Some(SPOTIFY)))),
        (31, 1, "Spotify", None),
        // A browser: the audio comes from a child.
        (40, 1, "chrome", None),
        (41, 40, "chrome", None),
        // A packaged app that another packaged app started.
        (
            50,
            30,
            "Widget",
            Some((
                "Contoso.Widget_8wekyb3d8bbwe",
                Some("Contoso.Widget_8wekyb3d8bbwe!App"),
            )),
        ),
        // A browser that the Store's Spotify opened for a link.
        (60, 30, "msedge", None),
        (90, 1, "audiomosh-app", None),
    ];

    fn procs(machine: &Machine) -> Vec<Proc> {
        let row = |&(pid, parent, binary, _)| Proc {
            pid,
            parent,
            binary: String::from(binary),
        };
        machine.iter().map(row).collect()
    }

    fn package(machine: &Machine, pid: u32) -> Package {
        let found = machine.iter().find(|r| r.0 == pid).and_then(|r| r.3);
        Package {
            family: found.map(|(f, _)| f.to_owned()),
            aumid: found.and_then(|(_, a)| a).map(str::to_owned),
        }
    }

    /// The audio sessions of `pids`, as the app list gives them.
    fn playing(machine: &Machine, pids: &[u32]) -> Vec<AppInfo> {
        let app = |r: &(u32, u32, &str, _)| AppInfo {
            node: r.0,
            name: r.2.to_owned(),
            node_name: format!("{}.exe", r.2),
            binary: Some(r.2.to_owned()),
            pid: Some(r.0),
        };
        let heard = machine.iter().filter(|r| pids.contains(&r.0));
        heard.map(app).collect()
    }

    /// The rule by which a share of `shared` takes `session` on `MACHINE`, while the processes
    /// `audible` hold audio sessions.
    fn rule(shared: &str, audible: &[u32], session: &str) -> Option<Why> {
        let ms = [
            AppMatch::Name(shared.into()),
            AppMatch::Binary(shared.into()),
        ];
        let heard = playing(MACHINE, audible);
        let ids = idents(&heard, &ms, &procs(MACHINE), 90, |p| package(MACHINE, p));
        belongs(session, &ids, &ms)
    }

    #[test]
    fn a_packaged_apps_session_matches_its_audio_by_id_or_family() {
        #[rustfmt::skip]
        let table: &[(&str, &[u32], &str, Option<Why>)] = &[
            // Apple Music, whichever of its processes plays, and with no audio session left.
            ("AppleMusic", &[10], APPLE_MUSIC, Some(Why::Aumid)),
            ("AppleMusic", &[], APPLE_MUSIC, Some(Why::Aumid)),
            ("AMPLibraryAgent", &[11], APPLE_MUSIC, Some(Why::Family)),
            // An unpackaged process never takes the session of the app that started it: its
            // share does not hear that app.
            ("AppleMusicHelper", &[12], APPLE_MUSIC, None),
            ("Widget", &[50], SPOTIFY, None),
            ("msedge", &[60], SPOTIFY, None),
            ("msedge", &[], SPOTIFY, None),
            // iTunes from the Store by its id, from the installer by its executable.
            ("iTunes", &[20], ITUNES, Some(Why::Aumid)),
            ("iTunes", &[21], "iTunes.exe", Some(Why::Name)),
            // Spotify from the Store and from the installer.
            ("Spotify", &[30], SPOTIFY, Some(Why::Aumid)),
            ("Spotify", &[31], "Spotify.exe", Some(Why::Name)),
            // A browser, by its bare id.
            ("chrome", &[41], "Chrome", Some(Why::Name)),
            ("chrome", &[41], "Chrome.ABCDEF123", Some(Why::Name)),
            // An app takes the session of a packaged app it started, as its capture hears it.
            ("Spotify", &[30], "Contoso.Widget_8wekyb3d8bbwe!App", Some(Why::Family)),
            // Two apps of different families never take each other's session.
            ("AppleMusic", &[10], ITUNES, None),
            ("AppleMusic", &[10], SPOTIFY, None),
            ("chrome", &[41], APPLE_MUSIC, None),
            ("AppleMusicHelper", &[12], ITUNES, None),
            ("Widget", &[50], APPLE_MUSIC, None),
            // A family that only looks like Apple Music's: another publisher, a longer or a
            // shorter name, no app, two apps.
            ("AppleMusic", &[10], "AppleInc.AppleMusicWin_aaaaaaaaaaaaa!App", None),
            ("AppleMusic", &[10], "AppleInc.AppleMusicWin_nzyj5cx40ttqa2!App", None),
            ("AppleMusic", &[10], "EvilAppleInc.AppleMusicWin_nzyj5cx40ttqa!App", None),
            ("AppleMusic", &[10], "AppleInc.AppleMusicWin!App", None),
            ("AppleMusic", &[10], "AppleInc.AppleMusicWin_nzyj5cx40ttqa", None),
            ("AppleMusic", &[10], "AppleInc.AppleMusicWin_nzyj5cx40ttqa!", None),
            ("AppleMusic", &[10], "x!AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", None),
            ("AppleMusic", &[10], "", None),
        ];
        for &(shared, audible, session, want) in table {
            assert_eq!(
                rule(shared, audible, session),
                want,
                "a share of {shared} with audio from {audible:?}, session {session:?}"
            );
        }
        // Another app of the same family is the share's, and case never matters.
        assert_eq!(
            rule(
                "AppleMusic",
                &[10],
                "appleinc.applemusicwin_NZYJ5CX40TTQA!Other"
            ),
            Some(Why::Family)
        );
    }

    #[test]
    fn the_shares_processes_are_the_audible_and_the_named_once_and_never_audiomosh() {
        let ms = [AppMatch::Binary("spotify".into())];
        let ids = |audible: &[u32], own| {
            let heard = playing(MACHINE, audible);
            idents(&heard, &ms, &procs(MACHINE), own, |p| package(MACHINE, p))
        };
        let store = Ident {
            binary: Some("Spotify".into()),
            packaged: Some(SPOTIFY.into()),
            families: vec![SPOTIFY_FAMILY.into(), "Contoso.Widget_8wekyb3d8bbwe".into()],
        };
        let installer = Ident {
            binary: Some("Spotify".into()),
            ..Ident::default()
        };
        assert_eq!(ids(&[30, 31], 90), [store.clone(), installer.clone()]);
        assert_eq!(
            ids(&[31], 90),
            [installer, store.clone()],
            "the audible first"
        );
        assert_eq!(
            ids(&[], 90).len(),
            2,
            "a player with no audio session is found by name"
        );
        // AudioMosh is never a share's process, nor one of a shared app's tree.
        assert_eq!(ids(&[], 31), [store]);
        assert_eq!(ids(&[], 50)[0].families, [SPOTIFY_FAMILY]);
        // A process that is its own parent, or two that are each other's, end the walk.
        let looped = [
            Proc {
                pid: 5,
                parent: 5,
                binary: "spotify".into(),
            },
            Proc {
                pid: 6,
                parent: 7,
                binary: "spotify".into(),
            },
            Proc {
                pid: 7,
                parent: 6,
                binary: "other".into(),
            },
        ];
        assert_eq!(
            idents(&[], &ms, &looped, 90, |_| Package::default()).len(),
            2
        );
    }

    #[test]
    fn a_share_of_everything_leaves_out_an_excluded_packaged_app() {
        let except = [AppMatch::Binary("AMPLibraryAgent".into())];
        let ids = idents(&[], &except, &procs(MACHINE), 90, |p| package(MACHINE, p));
        let everything = Target::Everything {
            except: except.to_vec(),
        };
        assert!(!wanted(&everything, APPLE_MUSIC, &ids));
        assert!(wanted(&everything, SPOTIFY, &ids));
    }

    #[test]
    fn a_report_names_each_session_with_its_rule_and_the_processes() {
        let ms = [
            AppMatch::Name("A song's title".into()),
            AppMatch::Binary("AMPLibraryAgent".into()),
        ];
        let sessions = [SPOTIFY, "", APPLE_MUSIC, APPLE_MUSIC].map(String::from);
        let read = |ms: &[AppMatch]| idents(&[], ms, &procs(MACHINE), 90, |p| package(MACHINE, p));
        let found = read(&ms);
        let share = Target::Apps(ms.to_vec());
        let want = "apps [(a name), AMPLibraryAgent]; sessions: \
             AppleInc.AppleMusicWin_nzyj5cx40ttqa!App matched: Family, \
             SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify unmatched; processes: \
             AMPLibraryAgent (AUMID none, families AppleInc.AppleMusicWin_nzyj5cx40ttqa)";
        assert_eq!(report(&share, &sessions, &found), want);
        let mut turned = sessions.clone();
        turned.reverse();
        assert_eq!(report(&share, &turned, &found), want, "in any order");

        let except = [AppMatch::Binary("Spotify".into())];
        let everything = Target::Everything {
            except: except.to_vec(),
        };
        let said = report(&everything, &sessions, &read(&except));
        assert!(said.starts_with(
            "everything except [Spotify]; sessions: \
             AppleInc.AppleMusicWin_nzyj5cx40ttqa!App kept, \
             SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify excluded: Aumid; processes: Spotify ("
        ));
        assert_eq!(
            report(&apps(&["foobar2000"]), &[], &[]),
            "apps [foobar2000]; sessions: none; processes: none"
        );
    }
}

//! Which Windows media sessions belong to a share. Pure, so every OS tests it.
//!
//! A session of the System Media Transport Controls names its app by an Application User Model
//! ID and carries no pid. Unpackaged apps name an executable (`Spotify.exe`) or a bare id that is
//! the binary's name (`Chrome`, `MSEdge`, with suffixes after a dot for some installs). Packaged
//! apps name `Package_hash!App` (`SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify`), which only the
//! app's own processes report through `GetApplicationUserModelId`. Firefox names a hash of its
//! install folder, which matches nothing, so a Firefox share shows no song.

use super::Target;
use crate::capture::AppMatch;

/// One process a share captures, as matching needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ident {
    /// The executable's name without `.exe`.
    pub binary: Option<String>,
    /// The process's packaged AUMID, if it is a packaged app.
    pub packaged: Option<String>,
}

/// The part of an AUMID before its first dot or `!`: `Spotify` for `Spotify.exe`, `Chrome` for
/// `Chrome.UserData`.
fn head(aumid: &str) -> &str {
    aumid.split(['.', '!']).next().unwrap_or(aumid)
}

/// True when the session's AUMID is one of `procs`' packaged ids, or its head is one of their
/// binaries or one of the names `ms` gives.
fn belongs(aumid: &str, procs: &[Ident], ms: &[AppMatch]) -> bool {
    let h = head(aumid.trim());
    if h.is_empty() {
        return false;
    }
    let packaged = procs
        .iter()
        .filter_map(|p| p.packaged.as_deref())
        .any(|p| p.eq_ignore_ascii_case(aumid.trim()));
    let binary = procs
        .iter()
        .filter_map(|p| p.binary.as_deref())
        .any(|b| b.eq_ignore_ascii_case(h));
    let named = ms.iter().any(|m| {
        let (AppMatch::Binary(s) | AppMatch::Name(s)) = m;
        s.trim().eq_ignore_ascii_case(h)
    });
    packaged || binary || named
}

/// Whether the share should read the session with this AUMID. `procs` are the processes of the
/// shared apps for an app share, and of the excluded apps for a share of everything.
pub fn wanted(target: &Target, aumid: &str, procs: &[Ident]) -> bool {
    match target {
        Target::Apps(ms) => belongs(aumid, procs, ms),
        Target::Everything { except } => !belongs(aumid, procs, except),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(b: &str) -> Ident {
        Ident {
            binary: Some(b.into()),
            packaged: None,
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
        assert!(!wanted(
            &everything,
            "com.squirrel.Discord.Discord",
            &[exe("com")]
        ));
    }
}

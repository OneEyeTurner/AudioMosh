//! AudioMosh asks Spotify and Music what they play through AppleScript, the only way left on
//! macOS since MediaRemote refuses apps outside Apple. The scripts and the parsing of
//! `osascript`'s output live here, pure, so every OS tests them.

use super::{ArtRef, Meta, Now, Target, Timeline, art_ref, found};
use crate::capture::{AppInfo, AppMatch};

/// A player AppleScript can ask.
#[derive(Debug, PartialEq, Eq)]
pub struct Player {
    pub bundle: &'static str,
    /// The names its app goes by in a share, lowercase: the `.app` bundle's name and the
    /// English display name.
    names: &'static [&'static str],
    /// Spotify names its art by URL; Music hands over the bytes.
    art_url: bool,
    /// Spotify gives a track's duration in milliseconds; Music and iTunes in seconds.
    duration_ms: bool,
}

pub const PLAYERS: [Player; 3] = [
    Player {
        bundle: "com.spotify.client",
        names: &["spotify"],
        art_url: true,
        duration_ms: true,
    },
    Player {
        bundle: "com.apple.Music",
        names: &["music", "apple music"],
        art_url: false,
        duration_ms: false,
    },
    Player {
        bundle: "com.apple.iTunes",
        names: &["itunes"],
        art_url: false,
        duration_ms: false,
    },
];

/// Splits the fields of a script's answer. A title will not hold it.
const SEP: char = '\u{1F}';

/// Asks the player what it plays, only if it runs: `tell` would launch it. The answer is
/// `playing` or `paused`, the title, the artist, the art URL (Spotify) or the artwork count
/// (Music), the player position in seconds and the track's duration (see
/// [`Player::duration_ms`]), split by [`SEP`], or nothing when the player is stopped, or fast
/// forwards or rewinds (Music), or is paused with no track to read. A playing player whose track
/// fails to read fails the script, as before; a position or duration that fails to read leaves
/// both empty.
pub fn now_script(p: &Player) -> String {
    let art = if p.art_url {
        "(artwork url of t)"
    } else {
        "((count of artworks of t) as text)"
    };
    format!(
        r#"if application id "{id}" is running then
	tell application id "{id}"
		set st to player state
		if st is playing then
			set w to "playing"
		else if st is paused then
			set w to "paused"
		else
			return ""
		end if
		set s to character id 31
		try
			set t to current track
			set tl to s
			try
				set tl to ((player position) as text) & s & ((duration of t) as text)
			end try
			return w & s & (name of t) & s & (artist of t) & s & {art} & s & tl
		on error e number n
			if w is "paused" then return ""
			error e number n
		end try
	end tell
end if
return """#,
        id = p.bundle
    )
}

/// Asks the player for the bytes of its current track's first artwork.
pub fn art_script(bundle: &str) -> String {
    format!(
        r#"if application id "{bundle}" is running then
	tell application id "{bundle}" to return raw data of artwork 1 of current track
end if
return """#
    )
}

/// The song in a [`now_script`] answer, marked paused when the player holds it paused, and where
/// it stands when the player says, or `None` when the player is neither playing nor paused.
pub fn parse_now(out: &str, p: &'static Player) -> Option<Now> {
    let out = out.trim_end_matches(['\n', '\r']);
    let mut fields = out.split(SEP);
    let paused = match fields.next() {
        Some("playing") => false,
        Some("paused") => true,
        _ => return None,
    };
    let (title, artist, art) = (fields.next()?, fields.next()?, fields.next()?);
    let (position, duration) = (fields.next()?, fields.next()?);
    if fields.next().is_some() {
        return None;
    }
    let meta = Meta {
        title: Some(title.to_owned()),
        artists: vec![artist.to_owned()],
        art_url: None,
    };
    let mut song = found(meta, paused)?;
    song.art = if p.art_url {
        art_ref(art.to_owned()).filter(|a| matches!(a, ArtRef::Https(_)))
    } else {
        (art.trim().parse::<u32>().unwrap_or(0) > 0).then_some(ArtRef::AppleScript(p.bundle))
    };
    let length_ms = seconds(duration)
        .map(|d| if p.duration_ms { d } else { d * 1_000.0 })
        .unwrap_or(f64::NAN);
    let position_ms = seconds(position).map_or(f64::NAN, |s| s * 1_000.0);
    // AppleScript names no playback rate.
    let timeline = Timeline::new(position_ms, length_ms, 1.0);
    Some(Now { song, timeline })
}

/// A number as AppleScript writes a real or an integer as text: `12.5`, `1.25E+4`, or with the
/// decimal comma of the user's locale, `12,5`. `None` for `missing value` and anything else.
fn seconds(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The bytes of an AppleScript data value as `osascript` prints it: `«data XXXX0123…»`, a
/// four-character type and then hex. `None` for anything else or more than `max` bytes.
pub fn parse_data(out: &str, max: usize) -> Option<Vec<u8>> {
    let rest = out.trim().strip_prefix("«data ")?.strip_suffix('»')?;
    let hex = rest.get(4..)?;
    let hex: Vec<u8> = hex.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !hex.len().is_multiple_of(2) || hex.len() / 2 > max || hex.is_empty() {
        return None;
    }
    hex.chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect()
}

fn is(p: &Player, ms: &[AppMatch], apps: &[AppInfo]) -> bool {
    let by_bundle = apps
        .iter()
        .filter(|a| ms.iter().any(|m| m.matches(a)))
        .any(|a| a.node_name.eq_ignore_ascii_case(p.bundle));
    let by_name = ms.iter().any(|m| {
        let (AppMatch::Binary(s) | AppMatch::Name(s)) = m;
        p.names.iter().any(|n| s.trim().eq_ignore_ascii_case(n))
    });
    by_bundle || by_name
}

/// The players to ask for a share, in a fixed order. `apps` are the processes that play, whose
/// `node_name` is their bundle id: an app share takes the players among the shared apps, by
/// bundle id or by name, and a share of everything every player that is not excluded.
pub fn candidates(target: &Target, apps: &[AppInfo]) -> Vec<&'static Player> {
    PLAYERS
        .iter()
        .filter(|p| match target {
            Target::Apps(ms) => is(p, ms, apps),
            Target::Everything { except } => !is(p, except, apps),
        })
        .collect()
}

/// Why a script gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// It did not end in time.
    Late,
    /// It failed, said too much, or did not start. A player the user has not let AudioMosh
    /// control fails every time.
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Late => f.write_str("the player did not answer in time"),
            RunError::Failed(e) => f.write_str(e),
        }
    }
}

/// The song of the first of `players` that plays, asked in order within one `budget`; `ask` gets
/// what is left of it. A player that fails is skipped, so one the user has not let AudioMosh
/// control does not hide the others. When none plays, a player that did not answer in time makes
/// the read fail, so what shows stays and a slow player does not make the song flicker; so does
/// every player failing. Otherwise the first paused song stands in, as `first_playing` does on
/// Linux and Windows.
pub fn first_song(
    players: &[&'static Player],
    budget: std::time::Duration,
    mut ask: impl FnMut(&'static Player, std::time::Duration) -> Result<Option<Now>, RunError>,
) -> Result<Option<Now>, RunError> {
    let deadline = std::time::Instant::now() + budget;
    let (mut answered, mut late, mut failed, mut paused) = (false, false, None, None);
    for p in players {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            late = true;
            break;
        }
        match ask(p, left) {
            Ok(Some(now)) if !now.song.paused => return Ok(Some(now)),
            Ok(Some(song)) => {
                answered = true;
                paused.get_or_insert(song);
            }
            Ok(None) => answered = true,
            Err(RunError::Late) => late = true,
            Err(RunError::Failed(e)) => {
                failed.get_or_insert(e);
            }
        }
    }
    match failed {
        _ if late => Err(RunError::Late),
        Some(e) if !answered => Err(RunError::Failed(e)),
        _ => Ok(paused),
    }
}

/// Runs `program` with `input` on its stdin and returns its stdout, or an error when it fails,
/// takes longer than `timeout`, or writes more than `max` bytes.
#[cfg(unix)]
pub fn run(
    program: &str,
    args: &[&str],
    input: &str,
    timeout: std::time::Duration,
    max: usize,
) -> Result<String, RunError> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| RunError::Failed(format!("{program}: {e}")))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RunError::Failed(format!("{program}: no pipes")));
    };
    let input = input.to_owned();
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    // Past the cap the reader stops and closes the pipe, so a chatty child ends on its own.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.take(max as u64 + 1).read_to_end(&mut out);
        read.map(|_| out)
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Late);
            }
        }
    };
    let failed = |e: String| RunError::Failed(format!("{program}: {e}"));
    let out = reader
        .join()
        .map_err(|_| failed("the reader panicked".into()))?
        .map_err(|e| failed(e.to_string()))?;
    if out.len() > max {
        return Err(failed("said too much".into()));
    }
    if !status.success() {
        return Err(failed(format!("failed: {status}")));
    }
    String::from_utf8(out).map_err(|_| failed("wrote no text".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOTIFY: &Player = &PLAYERS[0];
    const MUSIC: &Player = &PLAYERS[1];

    fn song(title: &str) -> Now {
        Now::untimed(super::super::Found {
            title: title.into(),
            artist: String::new(),
            art: None,
            paused: false,
        })
    }

    fn paused(title: &str) -> Now {
        let mut now = song(title);
        now.song.paused = true;
        now
    }

    /// An answer as `now_script` writes it, its fields split by [`SEP`].
    fn answer(fields: &[&str]) -> String {
        fields.join("\u{1F}") + "\n"
    }

    #[test]
    fn a_playing_player_beats_a_paused_one_which_stands_in_when_none_plays() {
        let both = [SPOTIFY, MUSIC];
        let budget = std::time::Duration::from_secs(4);
        let answer = |spotify: Option<Now>, music: Result<Option<Now>, RunError>| {
            first_song(&both, budget, move |p, _| {
                if p.bundle == SPOTIFY.bundle {
                    Ok(spotify.clone())
                } else {
                    music.clone()
                }
            })
        };
        let on = answer(Some(paused("Held")), Ok(Some(song("On"))));
        assert_eq!(on, Ok(Some(song("On"))));
        let held = answer(Some(paused("Held")), Ok(None));
        assert_eq!(held, Ok(Some(paused("Held"))));
        let denied = answer(Some(paused("Held")), Err(RunError::Failed("no".into())));
        assert_eq!(denied, Ok(Some(paused("Held"))), "Music may not be asked");
        let late = answer(Some(paused("Held")), Err(RunError::Late));
        assert_eq!(late, Err(RunError::Late), "the late one may play");
    }

    #[test]
    fn a_player_that_fails_does_not_hide_the_next() {
        let both = [SPOTIFY, MUSIC];
        let budget = std::time::Duration::from_secs(4);
        let spotify_then = |spotify: RunError, music: Option<Now>| {
            first_song(&both, budget, move |p, _| {
                if p.bundle == SPOTIFY.bundle {
                    Err(spotify.clone())
                } else {
                    Ok(music.clone())
                }
            })
        };
        let denied = || RunError::Failed("not allowed".into());
        let playing = spotify_then(denied(), Some(song("Music's")));
        assert_eq!(playing.unwrap().unwrap().song.title, "Music's");
        assert_eq!(
            spotify_then(denied(), None),
            Ok(None),
            "an answer of nothing clears the song"
        );
        assert_eq!(
            spotify_then(RunError::Late, None),
            Err(RunError::Late),
            "a slow player keeps what shows"
        );
        let late_but_playing = spotify_then(RunError::Late, Some(song("Music's")));
        assert_eq!(late_but_playing.unwrap().unwrap().song.title, "Music's");
        let all = first_song(&both, budget, |_, _| Err(denied()));
        assert_eq!(all, Err(denied()), "no answer keeps what shows");
        assert_eq!(first_song(&[], budget, |_, _| unreachable!()), Ok(None));
    }

    #[test]
    fn the_players_share_one_time_budget() {
        let budget = std::time::Duration::from_millis(40);
        let mut asked = Vec::new();
        let r = first_song(&[SPOTIFY, MUSIC], budget, |p, left| {
            assert!(left <= budget);
            asked.push(p.bundle);
            std::thread::sleep(budget);
            Ok(None)
        });
        assert_eq!(asked, [SPOTIFY.bundle], "no time was left for Music");
        assert_eq!(r, Err(RunError::Late), "Music was never asked");
    }

    #[test]
    fn spotify_answers_with_its_art_url_and_its_duration_in_milliseconds() {
        let out = answer(&[
            "playing",
            "Song",
            "Ann",
            "https://i.scdn.co/image/ab67",
            "72.5",
            "200000",
        ]);
        let Now { song: f, timeline } = parse_now(&out, SPOTIFY).unwrap();
        assert_eq!(f.title, "Song");
        assert_eq!(f.artist, "Ann");
        assert_eq!(
            f.art,
            Some(ArtRef::Https("https://i.scdn.co/image/ab67".into()))
        );
        assert_eq!(timeline, Timeline::new(72_500.0, 200_000.0, 1.0));
        let local = answer(&["playing", "Song", "Ann", "file:///etc/passwd", "1", "2000"]);
        assert_eq!(
            parse_now(&local, SPOTIFY).unwrap().song.art,
            None,
            "only https"
        );
        let none = answer(&["playing", "Ad", "", "missing value", "", ""]);
        let Now { song: f, timeline } = parse_now(&none, SPOTIFY).unwrap();
        assert_eq!((f.artist.as_str(), f.art, timeline), ("", None, None));
    }

    #[test]
    fn music_answers_with_an_artwork_count_and_its_duration_in_seconds() {
        let out = answer(&["playing", "Song", "Bo", "1", "12.25", "245.5"]);
        let now = parse_now(&out, MUSIC).unwrap();
        assert_eq!(now.song.art, Some(ArtRef::AppleScript("com.apple.Music")));
        assert_eq!(now.timeline, Timeline::new(12_250.0, 245_500.0, 1.0));
        let out = answer(&["playing", "Song", "Bo", "0", "0", "245"]);
        assert_eq!(parse_now(&out, MUSIC).unwrap().song.art, None);
    }

    #[test]
    fn positions_and_durations_read_in_any_locale_or_not_at_all() {
        let timeline = |position: &str, duration: &str| {
            let out = answer(&["playing", "Song", "Bo", "1", position, duration]);
            parse_now(&out, MUSIC).unwrap().timeline
        };
        // A decimal comma, an exponent, spaces, and an integer.
        assert_eq!(
            timeline("12,25", "245,5"),
            Timeline::new(12_250.0, 245_500.0, 1.0)
        );
        assert_eq!(
            timeline("1.5E+2", "2.4E+2"),
            Timeline::new(150_000.0, 240_000.0, 1.0)
        );
        assert_eq!(
            timeline(" 3 ", "245"),
            Timeline::new(3_000.0, 245_000.0, 1.0)
        );
        // A position past the end is taken to the end.
        assert_eq!(timeline("300", "245").map(|t| t.position_ms), Some(245_000));
        // Nothing to read, or a length the room cannot show: the song stays, without a timeline.
        for (position, duration) in [
            ("", ""),
            ("missing value", "245"),
            ("12", "missing value"),
            ("12", "0"),
            ("12", "-245"),
            ("12", "inf"),
            ("NaN", "245"),
            ("12", "1e400"),
        ] {
            assert_eq!(
                timeline(position, duration),
                None,
                "{position:?} {duration:?}"
            );
        }
    }

    #[test]
    fn a_paused_player_answers_with_its_song_marked_paused() {
        let out = answer(&[
            "paused",
            "Song",
            "Ann",
            "https://i.scdn.co/image/ab67",
            "5",
            "9000",
        ]);
        let f = parse_now(&out, SPOTIFY).unwrap().song;
        assert_eq!(
            (f.title.as_str(), f.artist.as_str(), f.paused),
            ("Song", "Ann", true)
        );
        assert_eq!(
            f.art,
            Some(ArtRef::Https("https://i.scdn.co/image/ab67".into()))
        );
        let f = parse_now(&answer(&["paused", "Song", "Bo", "1", "", ""]), MUSIC)
            .unwrap()
            .song;
        assert!(f.paused);
        assert_eq!(f.art, Some(ArtRef::AppleScript("com.apple.Music")));
        assert!(
            !parse_now(&answer(&["playing", "Song", "Bo", "1", "", ""]), MUSIC)
                .unwrap()
                .song
                .paused
        );
    }

    #[test]
    fn a_stopped_player_or_a_garbled_answer_is_nothing() {
        for fields in [
            &[""][..],
            &["stopped", "Song", "Ann", "x", "1", "2"],
            &["Paused", "Song", "Ann", "x", "1", "2"],
            &["paused", "", "Ann", "x", "1", "2"],
            &["playing", "", "Ann", "x", "1", "2"],
            // The answer of a build before the timeline, and one with a field too many.
            &["playing", "Song", "Ann", "x"],
            &["playing", "Song", "Ann", "x", "1"],
            &["playing", "Song", "Ann", "x", "1", "2", "extra"],
        ] {
            let out = answer(fields);
            assert_eq!(parse_now(&out, SPOTIFY), None, "{out:?}");
        }
        assert_eq!(parse_now("", SPOTIFY), None);
    }

    #[test]
    fn data_values_decode_and_stay_within_the_cap() {
        assert_eq!(
            parse_data("«data tdtaFFD8FFE0»\n", 100),
            Some(vec![0xFF, 0xD8, 0xFF, 0xE0])
        );
        assert_eq!(
            parse_data("«data JPEG ff d8\nff»", 100),
            Some(vec![0xFF, 0xD8, 0xFF])
        );
        assert_eq!(parse_data("«data tdtaFFD8FFE0»", 3), None, "over the cap");
        for bad in [
            "",
            "«data tdta»",
            "«data tdtaFFD»",
            "«data tdtaZZ»",
            "FFD8",
            "«data tdtaFFD8",
        ] {
            assert_eq!(parse_data(bad, 100), None, "{bad:?}");
        }
    }

    #[test]
    fn scripts_never_launch_a_player_and_name_it_by_bundle_id() {
        for p in &PLAYERS {
            let s = now_script(p);
            assert!(s.starts_with(&format!(
                "if application id \"{}\" is running then",
                p.bundle
            )));
            // Only a playing or paused player names its track; a stopped one has none, and a
            // paused one with no track answers nothing where a playing one fails.
            let state = s.find("set st to player state").unwrap();
            let track = s.find("set t to current track").unwrap();
            assert!(state < track && s.contains("\t\telse\n\t\t\treturn \"\"\n"));
            let caught = s.find("on error e number n").unwrap();
            assert!(s.find("\t\ttry\n").unwrap() < track && track < caught);
            assert!(s[caught..].starts_with(
                "on error e number n\n\t\t\tif w is \"paused\" then return \"\"\n\t\t\terror e number n\n"
            ));
            assert!(art_script(p.bundle).contains("is running"));
        }
    }

    fn app(name: &str, binary: &str, bundle: &str) -> AppInfo {
        AppInfo {
            node: 1,
            name: name.into(),
            node_name: bundle.into(),
            binary: Some(binary.into()),
            pid: Some(1),
        }
    }

    fn bundles(ps: Vec<&'static Player>) -> Vec<&'static str> {
        ps.into_iter().map(|p| p.bundle).collect()
    }

    #[test]
    fn an_app_share_asks_only_its_own_players() {
        let playing = [
            app("Musique", "Music", "com.apple.Music"),
            app("Spotify", "Spotify", "com.spotify.client"),
            app("Firefox", "Firefox", "org.mozilla.firefox"),
        ];
        let share = |ms: Vec<AppMatch>| bundles(candidates(&Target::Apps(ms), &playing));
        // A French Mac names Music "Musique"; its bundle id still matches.
        assert_eq!(
            share(vec![AppMatch::Name("Musique".into())]),
            ["com.apple.Music"]
        );
        assert_eq!(
            share(vec![AppMatch::Binary("Spotify".into())]),
            ["com.spotify.client"]
        );
        assert!(share(vec![AppMatch::Name("Firefox".into())]).is_empty());
        // Not playing, so not listed, but named in the share.
        assert_eq!(
            bundles(candidates(
                &Target::Apps(vec![AppMatch::Binary("iTunes".into())]),
                &[]
            )),
            ["com.apple.iTunes"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_script_runs_within_its_time_and_size() {
        use std::time::{Duration, Instant};
        let sh = |script: &str, timeout_ms: u64, max: usize| {
            run(
                "/bin/sh",
                &["-s"],
                script,
                Duration::from_millis(timeout_ms),
                max,
            )
        };
        assert_eq!(
            sh("printf '%s\\n' \"got it\"", 5_000, 100).unwrap(),
            "got it\n"
        );
        let start = Instant::now();
        assert_eq!(sh("sleep 5", 200, 100), Err(RunError::Late));
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "killed at the timeout"
        );
        let start = Instant::now();
        assert!(
            matches!(sh("yes", 10_000, 1_000), Err(RunError::Failed(_))),
            "over the cap"
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the cap ends it early"
        );
        assert!(matches!(sh("exit 3", 5_000, 100), Err(RunError::Failed(_))));
        let missing = run("/nonexistent/osascript", &[], "", Duration::from_secs(1), 1);
        assert!(matches!(missing, Err(RunError::Failed(_))));
    }

    #[test]
    fn a_share_of_everything_asks_every_player_not_excluded() {
        let everything =
            |except: Vec<AppMatch>| bundles(candidates(&Target::Everything { except }, &[]));
        assert_eq!(everything(vec![]).len(), 3);
        assert_eq!(
            everything(vec![AppMatch::Name("Spotify".into())]),
            ["com.apple.Music", "com.apple.iTunes"]
        );
    }
}

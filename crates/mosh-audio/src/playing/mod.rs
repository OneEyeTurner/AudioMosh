//! What the shared player plays, for "Show what's playing". See `docs/design/now-playing.md`.
//!
//! [`read`] asks the players of a share what they play, on the sharer's machine only, and only
//! players the share captures: an app share takes only the shared apps' players, a share of
//! everything any player but AudioMosh's and the excluded apps'. A playing player wins. When none
//! plays, an app share falls back to a paused one of its own apps, marked paused, so the room
//! still sees the song that waits. A stopped player, or one with no track, shows nothing. The text
//! is raw: the engine cleans it, and fetches, scales and encodes the art. Every call blocks, for
//! up to a few seconds, so callers on an async runtime use a blocking thread.

use std::path::{Path, PathBuf};

pub use crate::control::Target;

use crate::capture::AppMatch;

#[cfg(any(target_os = "windows", test))]
pub(crate) mod aumid;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod osa;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod unsupported;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

#[cfg(target_os = "windows")]
use self::windows as sys;
#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(target_os = "macos")]
use macos as sys;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
use unsupported as sys;

/// The most art a player may hand over or name in a file, before it is scaled down.
pub const MAX_ART_SOURCE: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PlayingError {
    #[error("reading what plays is not supported on this system")]
    Unsupported,
    #[error("{0}")]
    Backend(String),
}

/// What a playing or paused player says it plays, as it said it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub title: String,
    /// Empty when the player names none. Several artists are joined with ", ".
    pub artist: String,
    pub art: Option<ArtRef>,
    /// The player holds this song paused.
    pub paused: bool,
}

/// Where a player stands in its track: how far in and how long, in the track's own time, and the
/// rate it plays at, 1 for its own speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timeline {
    /// At most `length_ms`.
    pub position_ms: u64,
    /// More than 0.
    pub length_ms: u64,
    /// A positive finite number.
    pub rate: f64,
}

impl Timeline {
    /// `None` for a length that is zero, negative or not finite, a rate that is negative or not
    /// finite, or a position that is not finite. A rate of 0, which some players report while
    /// paused, counts as 1, so a pause keeps its line. A position before the start or past the
    /// end is taken to that end.
    pub fn new(position_ms: f64, length_ms: f64, rate: f64) -> Option<Timeline> {
        let positive = |x: f64| x.is_finite() && x > 0.0;
        let rate = if rate == 0.0 { 1.0 } else { rate };
        if !positive(length_ms) || !positive(rate) || !position_ms.is_finite() {
            return None;
        }
        let length_ms = length_ms.round() as u64;
        (length_ms > 0).then(|| Timeline {
            position_ms: (position_ms.round().max(0.0) as u64).min(length_ms),
            length_ms,
            rate,
        })
    }
}

/// What a player plays now, or holds paused, and where it stands in it, when it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub song: Found,
    pub timeline: Option<Timeline>,
}

impl Now {
    /// A song with no timeline.
    pub fn untimed(song: Found) -> Now {
        Now {
            song,
            timeline: None,
        }
    }
}

/// Where a player keeps the art of what it plays. Each comes from this machine's own player.
/// None holds the image itself, so a read costs no more for art than its reference, and the
/// engine loads the art only for a song it has not seen.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ArtRef {
    /// A `data:image/…;base64,` URL, as mpv-mpris gives for a cover embedded in the file, at most
    /// [`MAX_ART_SOURCE`] once decoded. Decoded when the art loads.
    DataUrl(String),
    /// An image file the player wrote, from a `file://` URL.
    File(PathBuf),
    /// An `https` URL the player named. The engine fetches it; nothing here does networking.
    Https(String),
    /// The current track's artwork in the app with this bundle id, through AppleScript.
    AppleScript(&'static str),
    /// The thumbnail of the Windows media session (SMTC) of the app with this AUMID whose song
    /// has this title and artist, as [`Found`] gives them. Read when the art loads, from the first
    /// such session, so art never comes from a song that followed. A session may set its
    /// thumbnail after its title, so the engine loads it twice per song.
    Smtc {
        app: String,
        title: String,
        artist: String,
    },
}

/// What the share's player plays now, or holds paused, and where it stands in it, or `None` when
/// none of its players has a song to show. An error when none plays and a player did not answer
/// in time, or every player failed, so what shows stays.
pub fn read(target: &Target) -> Result<Option<Now>, PlayingError> {
    sys::read(target)
}

/// Whether a share falls back to a paused player when none plays. Only an app share does: its
/// paused player is the one the member chose to share. A share of everything takes every app,
/// so a browser tab paused hours ago could stand for it. For such a share each backend counts a
/// paused player as quiet before it asks for its song, so the share reads as it did before
/// paused songs showed: no metadata or art fetched for nothing, and no late answer from a paused
/// player that keeps a stale song.
pub fn shows_paused(target: &Target) -> bool {
    matches!(target, Target::Apps(_))
}

/// How one player answered a read.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
pub(crate) enum Answer {
    /// It plays this, or holds it paused (`Found::paused`).
    Song(Now),
    /// It answered: it is stopped, or has nothing with a title.
    Quiet,
    /// It did not answer in time: a D-Bus or SMTC call timed out, or the read ran out of time
    /// before it was asked.
    Late,
    /// It answered with an error, or its call failed.
    Failed(String),
}

/// The song of the first player that plays, asking `answers` lazily in order. When it does not
/// say where it stands, its timeline is that of the next player that plays the same song and
/// does: an Electron app such as Cider owns its own player beside Chromium's, whose bus name
/// sorts first and which names no length. When none plays, a player that did not answer in time
/// makes the read fail, and so does every player failing, so a slow or busy player does not make
/// the song flicker: the late one may be the one that plays. Otherwise the first paused song, if
/// any, else `None`: players that answered that they do not play clear it, as `osa::first_song`
/// does on macOS.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
pub(crate) fn first_playing(
    answers: impl IntoIterator<Item = Answer>,
) -> Result<Option<Now>, PlayingError> {
    let (mut answered, mut late, mut failed, mut paused) = (false, false, None, None);
    let mut untimed: Option<Now> = None;
    for a in answers {
        match a {
            Answer::Song(now) if !now.song.paused => match &mut untimed {
                None if now.timeline.is_some() => return Ok(Some(now)),
                None => untimed = Some(now),
                Some(first) => {
                    if now.timeline.is_some()
                        && (&now.song.title, &now.song.artist)
                            == (&first.song.title, &first.song.artist)
                    {
                        first.timeline = now.timeline;
                        return Ok(untimed);
                    }
                }
            },
            Answer::Song(song) => {
                answered = true;
                paused.get_or_insert(song);
            }
            Answer::Quiet => answered = true,
            Answer::Late => late = true,
            Answer::Failed(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    if untimed.is_some() {
        return Ok(untimed);
    }
    match failed {
        _ if late => Err(PlayingError::Backend(
            "a shared player did not answer in time".into(),
        )),
        Some(e) if !answered => Err(PlayingError::Backend(e)),
        _ => Ok(paused),
    }
}

/// 100 ns ticks in a millisecond, the unit of SMTC times.
#[cfg(any(target_os = "windows", test))]
const TICKS_PER_MS: f64 = 10_000.0;

/// A WinRT `DateTime`, 100 ns ticks since 1601, for a time `since_unix` after the Unix epoch.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn winrt_ticks(since_unix: std::time::Duration) -> i64 {
    /// The Unix epoch on the WinRT clock.
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    UNIX_EPOCH_TICKS.saturating_add(i64::try_from(since_unix.as_nanos() / 100).unwrap_or(i64::MAX))
}

/// The timeline of an SMTC session from its timeline properties, in 100 ns ticks: `start`,
/// `end`, and `position` as of `updated`, an instant on the clock `now` reads. While the session
/// plays, the time since `updated`, at `rate`, is added, since a session states its position
/// only when something changes. `None` when the end is not after the start, or the rate is
/// negative or not finite.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn smtc_timeline(
    [start, end, position]: [i64; 3],
    updated: i64,
    now: i64,
    playing: bool,
    rate: f64,
) -> Option<Timeline> {
    let length = end.checked_sub(start)? as f64 / TICKS_PER_MS;
    let mut at = position.saturating_sub(start) as f64 / TICKS_PER_MS;
    if playing && updated > 0 {
        at += now.saturating_sub(updated).max(0) as f64 / TICKS_PER_MS * rate;
    }
    Timeline::new(at, length, rate)
}

/// The bytes of `art`, at most [`MAX_ART_SOURCE`]. Refuses [`ArtRef::Https`], which the engine
/// fetches.
pub fn load_art(art: &ArtRef) -> Result<Vec<u8>, PlayingError> {
    match art {
        ArtRef::DataUrl(url) => {
            data_url(url).ok_or_else(|| PlayingError::Backend("the art URL is not base64".into()))
        }
        ArtRef::File(path) => read_capped(path),
        ArtRef::Https(_) => Err(PlayingError::Backend("https art is the engine's".into())),
        ArtRef::AppleScript(bundle) => sys::script_art(bundle),
        #[cfg(target_os = "windows")]
        ArtRef::Smtc { app, title, artist } => sys::smtc_art(app, title, artist),
        #[cfg(not(target_os = "windows"))]
        ArtRef::Smtc { .. } => Err(PlayingError::Unsupported),
    }
}

/// Apps whose share shows its song by default: music players, whose titles are songs. A browser
/// or a video player would show whatever its tab or file is called.
pub fn known_player(app: &AppMatch) -> bool {
    const KNOWN: [&str; 6] = [
        "spotify",
        "music",
        "apple music",
        "applemusic",
        "itunes",
        "cider",
    ];
    let (AppMatch::Binary(s) | AppMatch::Name(s)) = app;
    KNOWN.iter().any(|k| s.trim().eq_ignore_ascii_case(k))
}

/// Metadata in the shape MPRIS gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Meta {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub art_url: Option<String>,
}

/// A song from metadata, playing or `paused`, or `None` when it has no title.
pub(crate) fn found(meta: Meta, paused: bool) -> Option<Found> {
    let title = meta.title.filter(|t| !t.trim().is_empty())?;
    let artists: Vec<&str> = meta
        .artists
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .collect();
    Some(Found {
        title,
        artist: artists.join(", "),
        art: meta.art_url.and_then(art_ref),
        paused,
    })
}

/// A `file://` URL becomes the file, an `https://` URL stays a URL for the engine, a
/// `data:image/` URL stays a URL until the art loads, anything else has no art. Nothing here
/// copies or decodes a data URL, which may hold megabytes.
pub(crate) fn art_ref(url: String) -> Option<ArtRef> {
    let trimmed = url.trim();
    let starts = |prefix: &str| {
        trimmed
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    };
    if starts("https://") && trimmed.len() > "https://".len() {
        Some(ArtRef::Https(trimmed.to_owned()))
    } else if starts("file://") {
        file_url_path(trimmed).map(ArtRef::File)
    } else if starts("data:image/") {
        data_body(trimmed)?;
        Some(ArtRef::DataUrl(if trimmed.len() == url.len() {
            url
        } else {
            trimmed.to_owned()
        }))
    } else {
        None
    }
}

/// The base64 body of a `data:image/…;base64,` URL that decodes to at most [`MAX_ART_SOURCE`]
/// bytes, by its length and alphabet alone.
fn data_body(url: &str) -> Option<&str> {
    let (head, body) = url.split_once(',')?;
    let base64 = head
        .len()
        .checked_sub(";base64".len())
        .and_then(|i| head.get(i..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(";base64"));
    // Base64 holds 3 bytes in every 4 characters.
    let fits = !body.is_empty() && body.len() <= MAX_ART_SOURCE.div_ceil(3) * 4;
    let alphabet = body
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    (base64 && fits && alphabet).then_some(body)
}

/// The bytes of a `data:image/…;base64,` URL, at most [`MAX_ART_SOURCE`]. The engine decodes
/// them only as JPEG, PNG or WebP, whatever type the URL names.
fn data_url(url: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_body(url)?)
        .ok()?;
    (!bytes.is_empty() && bytes.len() <= MAX_ART_SOURCE).then_some(bytes)
}

/// The absolute path of a `file:` URL on this machine: no host or `localhost`, percent-decoded,
/// with no query or fragment.
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = &url["file://".len()..];
    let rest = rest
        .strip_prefix("localhost")
        .filter(|r| r.starts_with('/'))
        .unwrap_or(rest);
    if !rest.starts_with('/') || rest.contains(['?', '#']) {
        return None;
    }
    let bytes = percent_decode(rest)?;
    if bytes.contains(&0) {
        return None;
    }
    path_from_bytes(bytes)
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

/// A regular file of at most [`MAX_ART_SOURCE`] bytes. It is checked before it is opened, because
/// opening a device has effects (a serial port raises DTR, which resets many boards) and a FIFO
/// can block, and checked again once open, in case it was swapped in between. A swap in that
/// moment still gets opened before the second check refuses it. On Unix it opens
/// without blocking and never as a controlling terminal.
///
/// Any path the player names that AudioMosh may read counts. A sandboxed player, such as a
/// Flatpak, can name a host image it cannot read itself, and the room then sees it scaled down as
/// art (`docs/design/now-playing.md`).
fn read_capped(path: &Path) -> Result<Vec<u8>, PlayingError> {
    use std::io::Read;
    let fail = |e: std::io::Error| PlayingError::Backend(format!("art file: {e}"));
    let regular = |meta: &std::fs::Metadata| {
        if !meta.is_file() {
            return Err(PlayingError::Backend(
                "the art is not a regular file".into(),
            ));
        }
        if meta.len() > MAX_ART_SOURCE as u64 {
            return Err(PlayingError::Backend("the art file is too large".into()));
        }
        Ok(())
    };
    regular(&std::fs::metadata(path).map_err(fail)?)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = opts.open(path).map_err(fail)?;
    regular(&file.metadata().map_err(fail)?)?;
    let mut out = Vec::new();
    file.take(MAX_ART_SOURCE as u64 + 1)
        .read_to_end(&mut out)
        .map_err(fail)?;
    if out.len() > MAX_ART_SOURCE {
        return Err(PlayingError::Backend("the art file is too large".into()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(title: Option<&str>, artists: &[&str], art: Option<&str>) -> Meta {
        Meta {
            title: title.map(Into::into),
            artists: artists.iter().map(|a| (*a).into()).collect(),
            art_url: art.map(Into::into),
        }
    }

    #[test]
    fn a_song_needs_a_title_and_joins_its_artists() {
        assert_eq!(found(meta(None, &["a"], None), false), None);
        assert_eq!(found(meta(Some("  "), &["a"], None), true), None);
        let f = found(meta(Some("Song"), &["Ann", " ", "Bo "], None), false).unwrap();
        assert_eq!(f.title, "Song");
        assert_eq!(f.artist, "Ann, Bo");
        assert_eq!(f.art, None);
        assert!(!f.paused);
        assert_eq!(
            found(meta(Some("Song"), &[], None), false).unwrap().artist,
            ""
        );
        assert!(found(meta(Some("Song"), &[], None), true).unwrap().paused);
    }

    #[test]
    fn art_urls_become_files_or_stay_https() {
        let art_ref = |url: &str| art_ref(url.to_owned());
        assert_eq!(
            art_ref("https://i.scdn.co/image/ab67616d0000b273"),
            Some(ArtRef::Https(
                "https://i.scdn.co/image/ab67616d0000b273".into()
            ))
        );
        assert_eq!(
            art_ref("HTTPS://example.com/a.jpg"),
            Some(ArtRef::Https("HTTPS://example.com/a.jpg".into()))
        );
        assert_eq!(
            art_ref("file:///tmp/.org.chromium.Chromium.a%20b"),
            Some(ArtRef::File("/tmp/.org.chromium.Chromium.a b".into()))
        );
        assert_eq!(
            art_ref("file://localhost/home/ada/cover.png"),
            Some(ArtRef::File("/home/ada/cover.png".into()))
        );
        // mpv-mpris hands over an embedded cover this way. It is decoded when it loads.
        let jpeg = art_ref(" data:image/jpeg;base64,/9j/4AAQ ").unwrap();
        assert_eq!(
            jpeg,
            ArtRef::DataUrl("data:image/jpeg;base64,/9j/4AAQ".into())
        );
        assert_eq!(
            load_art(&jpeg).unwrap(),
            [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]
        );
        let png = art_ref("DATA:image/png;BASE64,iVBORw0KGgo=").unwrap();
        assert_eq!(load_art(&png).unwrap(), b"\x89PNG\r\n\x1a\n");
        // Its alphabet passes, but it is not base64: it loads no art.
        let bad = art_ref("data:image/png;base64,abcde").unwrap();
        assert!(load_art(&bad).is_err());
        let too_big = format!(
            "data:image/png;base64,{}",
            "A".repeat(MAX_ART_SOURCE / 3 * 4 + 8)
        );
        assert_eq!(art_ref(&too_big), None);
        for no in [
            "http://example.com/a.jpg",
            "https://",
            "data:image/png,rawbytes",
            "data:image/png;base64,",
            "data:image/png;base64,not base64!",
            "data:image/png;notbase64,iVBORw0KGgo=",
            "data:image/png;base6,iVBORw0KGgo=",
            "data:text/html;base64,PGI+",
            "file://server/share/a.jpg",
            "file:relative.jpg",
            "file:///a%2",
            "file:///a%zz",
            "file:///a%00b",
            "file:///a.jpg?x=1",
            "/home/ada/cover.jpg",
            "ftp://example.com/a.jpg",
            "",
        ] {
            assert_eq!(art_ref(no), None, "{no}");
        }
    }

    #[test]
    fn known_music_players_by_name_or_binary() {
        for yes in [
            "Spotify",
            "spotify",
            "Music",
            "Apple Music",
            "iTunes",
            "Cider",
            " cider ",
        ] {
            assert!(known_player(&AppMatch::Name(yes.into())), "{yes}");
            assert!(known_player(&AppMatch::Binary(yes.into())), "{yes}");
        }
        for no in [
            "Firefox",
            "chrome",
            "vlc",
            "mpv",
            "Discord",
            "Spotify Helper",
            "",
        ] {
            assert!(!known_player(&AppMatch::Name(no.into())), "{no}");
        }
    }

    /// What this machine's players play, for a share of everything, with the size of its art.
    /// Reads only and plays no sound. On macOS the first run asks to control each running player.
    #[test]
    #[ignore = "reads this machine's real players"]
    fn live_reads_what_this_machine_plays() {
        let everything = Target::Everything {
            except: crate::capture::default_exclusions(),
        };
        match read(&everything) {
            Ok(Some(Now {
                song: found,
                timeline,
            })) => {
                let art = found.art.as_ref().map(|a| match a {
                    ArtRef::Https(_) => "an https URL".to_owned(),
                    other => load_art(other)
                        .map_or_else(|e| e.to_string(), |b| format!("{} bytes", b.len())),
                });
                let state = if found.paused { "paused" } else { "playing" };
                eprintln!(
                    "{:?} by {:?}, {state}, art: {art:?}, timeline: {timeline:?}",
                    found.title, found.artist
                );
            }
            Ok(None) => eprintln!("nothing plays"),
            Err(e) => panic!("{e}"),
        }
    }

    fn song(title: &str) -> Now {
        Now::untimed(Found {
            title: title.into(),
            artist: String::new(),
            art: None,
            paused: false,
        })
    }

    /// A playing song `position_ms` into a track of 3:20.
    fn timed(title: &str, position_ms: f64) -> Now {
        Now {
            timeline: Timeline::new(position_ms, 200_000.0, 1.0),
            ..song(title)
        }
    }

    fn paused(title: &str) -> Now {
        let mut now = song(title);
        now.song.paused = true;
        now
    }

    #[test]
    fn a_timeline_needs_a_length_and_a_rate() {
        let t = |p, l, r| Timeline::new(p, l, r);
        assert_eq!(
            t(72_000.4, 200_000.0, 1.0),
            Some(Timeline {
                position_ms: 72_000,
                length_ms: 200_000,
                rate: 1.0
            })
        );
        assert_eq!(t(-3.0, 1_000.0, 2.0).unwrap().position_ms, 0);
        assert_eq!(t(5_000.0, 1_000.0, 2.0).unwrap().position_ms, 1_000);
        assert_eq!(
            t(72_000.0, 200_000.0, 0.0),
            t(72_000.0, 200_000.0, 1.0),
            "a player that says 0 while paused plays at its own speed"
        );
        for (p, l, r) in [
            (0.0, 0.0, 1.0),
            (0.0, 0.4, 1.0),
            (0.0, -1.0, 1.0),
            (0.0, f64::NAN, 1.0),
            (0.0, f64::INFINITY, 1.0),
            (0.0, 1_000.0, -1.0),
            (0.0, 1_000.0, f64::NAN),
            (f64::NAN, 1_000.0, 1.0),
        ] {
            assert_eq!(t(p, l, r), None, "{p} {l} {r}");
        }
    }

    #[test]
    fn winrt_ticks_count_from_1601() {
        use std::time::Duration;
        assert_eq!(winrt_ticks(Duration::ZERO), 116_444_736_000_000_000);
        // 2026-12-08T00:00:00Z.
        let t = winrt_ticks(Duration::from_secs(1_796_688_000) + Duration::from_nanos(250));
        assert_eq!(t, 116_444_736_000_000_000 + 17_966_880_000_000_000 + 2);
        assert_eq!(winrt_ticks(Duration::MAX), i64::MAX);
    }

    #[test]
    fn an_smtc_position_runs_on_from_when_it_was_stated_while_it_plays() {
        let s = 10_000; // ticks in a millisecond
        // A 200 s track whose position was 72 s two seconds ago.
        let props = [0, 200_000 * s, 72_000 * s];
        let (updated, now) = (1_000_000 * s, 1_002_000 * s);
        let t = smtc_timeline(props, updated, now, true, 1.0).unwrap();
        assert_eq!((t.position_ms, t.length_ms), (74_000, 200_000));
        // Paused, it stays put; at 1.5 times its speed it ran 3 s of the track.
        let t = smtc_timeline(props, updated, now, false, 1.0).unwrap();
        assert_eq!(t.position_ms, 72_000);
        let t = smtc_timeline(props, updated, now, true, 1.5).unwrap();
        assert_eq!((t.position_ms, t.rate), (75_000, 1.5));
        // A start past zero, a clock behind the update, an update never stated, the end.
        let t = smtc_timeline([5_000 * s, 65_000 * s, 35_000 * s], updated, now, true, 1.0);
        assert_eq!(
            t.map(|t| (t.position_ms, t.length_ms)),
            Some((32_000, 60_000))
        );
        let t = smtc_timeline(props, now, updated, true, 1.0).unwrap();
        assert_eq!(t.position_ms, 72_000);
        let t = smtc_timeline(props, 0, now, true, 1.0).unwrap();
        assert_eq!(t.position_ms, 72_000);
        let near_end = [0, 200_000 * s, 199_000 * s];
        let t = smtc_timeline(near_end, updated, now, true, 1.0).unwrap();
        assert_eq!(t.position_ms, 200_000);
        // A paused session that says its rate is 0 keeps its line.
        let t = smtc_timeline(props, updated, now, false, 0.0).unwrap();
        assert_eq!((t.position_ms, t.rate), (72_000, 1.0));
        // No length, a length that runs backwards, or a rate it cannot play at.
        assert_eq!(smtc_timeline([0, 0, 0], updated, now, true, 1.0), None);
        assert_eq!(smtc_timeline([10, 5, 0], updated, now, true, 1.0), None);
        assert_eq!(smtc_timeline(props, updated, now, true, -1.0), None);
        assert_eq!(
            smtc_timeline([i64::MIN, i64::MAX, 0], updated, now, true, 1.0),
            None
        );
    }

    #[test]
    fn a_playing_player_wins_and_a_paused_one_stands_in_when_none_plays() {
        use Answer::*;
        // A playing player beats a paused one before it.
        let r = first_playing([Song(paused("Held")), Quiet, Song(song("On"))]);
        assert_eq!(r.unwrap(), Some(song("On")));
        // None plays: the first paused one, beside stopped or failing players.
        let r = first_playing([Quiet, Song(paused("One")), Song(paused("Two"))]);
        assert_eq!(r.unwrap(), Some(paused("One")));
        let r = first_playing([Failed("busy".into()), Song(paused("One"))]);
        assert_eq!(r.unwrap(), Some(paused("One")));
        // A late player may be the one that plays, so what shows stays.
        assert!(first_playing([Song(paused("One")), Late]).is_err());
    }

    #[test]
    fn a_later_player_of_the_same_song_gives_the_timeline_the_first_lacks() {
        use Answer::*;
        // An Electron app's Chromium player comes first and names no length; the app's own player
        // of the same song says where it stands. The song stays the first player's.
        let mut art = song("One");
        art.song.art = Some(ArtRef::File("/tmp/chromium.png".into()));
        let mut want = art.clone();
        want.timeline = timed("One", 72_000.0).timeline;
        let r = first_playing([Song(art), Song(timed("One", 72_000.0))]);
        assert_eq!(r.unwrap(), Some(want));
        // Another song's timeline, or a paused player's, never lands on it.
        let r = first_playing([Song(song("One")), Song(timed("Two", 1_000.0))]);
        assert_eq!(r.unwrap(), Some(song("One")));
        let mut held = timed("One", 1_000.0);
        held.song.paused = true;
        assert_eq!(
            first_playing([Song(song("One")), Song(held)]).unwrap(),
            Some(song("One"))
        );
        // Asking on for a timeline never costs the song: a late or failing player after it.
        assert_eq!(
            first_playing([Song(song("One")), Late]).unwrap(),
            Some(song("One"))
        );
        let r = first_playing([Song(song("One")), Failed("no".into())]);
        assert_eq!(r.unwrap(), Some(song("One")));
    }

    #[test]
    fn only_an_app_share_shows_a_paused_player() {
        let app = Target::Apps(vec![AppMatch::Binary("spotify".into())]);
        let everything = Target::Everything { except: vec![] };
        assert!(shows_paused(&app));
        assert!(!shows_paused(&everything));
    }

    #[test]
    fn a_player_that_does_not_answer_keeps_what_shows() {
        use Answer::*;
        let failed = || Failed("no such property".into());
        // A song that says where it stands wins, and players after it are never asked.
        let asked = std::cell::Cell::new(0);
        let answers = [Late, Song(timed("One", 72_000.0)), Song(song("Two"))]
            .into_iter()
            .inspect(|_| {
                asked.set(asked.get() + 1);
            });
        assert_eq!(
            first_playing(answers).unwrap(),
            Some(timed("One", 72_000.0))
        );
        assert_eq!(asked.get(), 2);
        // A slow player: what shows stays, even beside one that answered.
        assert!(first_playing([Late]).is_err());
        assert!(first_playing([Quiet, Late]).is_err());
        // A player that fails is skipped while another answers, so a broken one cannot keep a
        // song that stopped on screen; every player failing keeps it.
        assert_eq!(first_playing([failed(), Quiet]).unwrap(), None);
        assert!(first_playing([failed(), failed()]).is_err());
        // Nothing plays, or no player at all.
        assert_eq!(first_playing([Quiet, Quiet]).unwrap(), None);
        assert_eq!(first_playing([]).unwrap(), None);
    }

    /// Opening a device or a FIFO has effects, so the art reader never opens one: a writer that
    /// waits for a reader to open the FIFO is still waiting after the read was refused.
    #[cfg(unix)]
    #[test]
    fn art_that_is_not_a_regular_file_is_never_opened() {
        let dir = std::env::temp_dir().join(format!("mosh-art-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let link = dir.join("cover.jpg");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        // Opening a FIFO to write blocks until someone opens it to read.
        let writer = {
            let fifo = fifo.clone();
            std::thread::spawn(move || drop(std::fs::OpenOptions::new().write(true).open(fifo)))
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        for path in [&fifo, &link] {
            assert!(load_art(&ArtRef::File(path.clone())).is_err());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        let opened = writer.is_finished();
        // Let the writer go before any assertion can fail. Without blocking: a writer that the
        // art reader let go already is gone. The reader stays open until the writer is done,
        // since a FIFO may wake a writer only while a reader is there.
        let release = {
            use std::os::unix::fs::OpenOptionsExt;
            let mut read = std::fs::OpenOptions::new();
            read.read(true).custom_flags(libc::O_NONBLOCK).open(&fifo)
        };
        writer.join().unwrap();
        drop(release);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!opened, "the art reader opened a FIFO");
        assert!(
            load_art(&ArtRef::File("/dev/null".into())).is_err(),
            "a device"
        );
    }

    #[test]
    fn art_files_are_read_within_the_cap() {
        let dir = std::env::temp_dir().join(format!("mosh-art-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.jpg");
        std::fs::write(&small, b"\xFF\xD8hello").unwrap();
        assert_eq!(
            load_art(&ArtRef::File(small)).unwrap(),
            b"\xFF\xD8hello".to_vec()
        );
        let big = dir.join("big.jpg");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_ART_SOURCE as u64 + 1).unwrap();
        assert!(load_art(&ArtRef::File(big)).is_err());
        assert!(load_art(&ArtRef::File(dir.clone())).is_err(), "a folder");
        assert!(load_art(&ArtRef::File(dir.join("missing"))).is_err());
        #[cfg(unix)]
        {
            let fifo = dir.join("fifo");
            let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
            // SAFETY: a valid NUL-terminated path.
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
            assert!(
                load_art(&ArtRef::File(fifo)).is_err(),
                "a FIFO, without blocking"
            );
        }
        assert!(load_art(&ArtRef::Https("https://a/b".into())).is_err());
        let too_big = "A".repeat(MAX_ART_SOURCE / 3 * 4 + 8);
        assert!(load_art(&ArtRef::DataUrl(format!("data:image/png;base64,{too_big}"))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Windows: the System Media Transport Controls, which every player that shows in the volume
//! flyout feeds: Spotify, the Media Player, browsers and more.
//!
//! A media session names its app only by an AUMID, so [`aumid::wanted`] matches it to the share
//! (see there). Its art is a thumbnail, a PNG or a JPEG, that a read names by app, title and
//! artist ([`ArtRef::Smtc`]) and reads only when the engine loads the art of a new song.
//!
//! Each async SMTC call has a 1 s timeout, finding the sessions 2 s, and a read asks sessions for
//! at most 4 s, inside the watcher's 5 s limit. A session whose async call hangs holds a read for
//! no longer, so the next read finds out whether it answers again. The plain getters, such as a
//! session's playback state, have no timeout of their own: they read what the broker holds.

use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::{HSTRING, Owned, PWSTR};

use super::aumid::{self, Ident};
use super::{
    Answer, ArtRef, Found, MAX_ART_SOURCE, Meta, PlayingError, Target, first_playing, found,
    shows_paused,
};
use crate::capture::{self, AppMatch};
use crate::winrt::{Mta, wait};

/// One SMTC call.
const TIMEOUT: Duration = Duration::from_secs(1);
/// Finding the media sessions.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// All the sessions of one read.
const BUDGET: Duration = Duration::from_secs(4);
/// All of one art load: finding the sessions, asking those of the app, and opening and reading
/// the thumbnail, which the player may fetch first. Inside the engine's 8 s for art.
const ART_BUDGET: Duration = Duration::from_secs(7);

fn backend(e: windows::core::Error) -> PlayingError {
    PlayingError::Backend(format!("media controls: {e}"))
}

fn late(what: &str) -> PlayingError {
    PlayingError::Backend(format!("media controls: {what} did not answer in time"))
}

pub fn read(target: &Target) -> Result<Option<Found>, PlayingError> {
    let procs = match target {
        Target::Apps(ms) => idents(ms),
        // AudioMosh's own sessions are never a share's.
        Target::Everything { except } => {
            let mut procs = idents(except);
            procs.push(ident(std::process::id(), own_binary()));
            procs
        }
    };
    on_own_thread(|| read_on_mta(target, &procs))
}

/// SMTC art is read with [`smtc_art`].
pub fn script_art(_bundle: &str) -> Result<Vec<u8>, PlayingError> {
    Err(PlayingError::Unsupported)
}

/// The thumbnail of the first media session of the app with AUMID `app` whose song is `title`
/// by `artist`. An error when no such session plays or holds it now, or when it has no art.
pub fn smtc_art(app: &str, title: &str, artist: &str) -> Result<Vec<u8>, PlayingError> {
    on_own_thread(|| art_on_mta(app, title, artist))
}

/// A thread of its own: the caller's may be an STA, and blocking on WinRT there can hang.
fn on_own_thread<T: Send>(
    f: impl FnOnce() -> Result<T, PlayingError> + Send,
) -> Result<T, PlayingError> {
    std::thread::scope(|s| s.spawn(f).join())
        .unwrap_or_else(|_| Err(PlayingError::Backend("the media controls panicked".into())))
}

/// The media sessions, and the AUMID of each that says which app it is.
fn sessions() -> Result<impl Iterator<Item = (Session, String)>, PlayingError> {
    let manager = wait(Manager::RequestAsync().map_err(backend)?, CONNECT_TIMEOUT)
        .map_err(backend)?
        .ok_or_else(|| late("finding the sessions"))?;
    let sessions = manager.GetSessions().map_err(backend)?;
    let count = sessions.Size().map_err(backend)?;
    Ok((0..count).filter_map(move |i| {
        let session = sessions.GetAt(i).ok()?;
        let id = session.SourceAppUserModelId().ok()?.to_string_lossy();
        Some((session, id))
    }))
}

fn read_on_mta(target: &Target, procs: &[Ident]) -> Result<Option<Found>, PlayingError> {
    let _mta = Mta::init().map_err(backend)?;
    let paused_shows = shows_paused(target);
    let deadline = Instant::now() + BUDGET;
    // A session that does not say which app it is cannot be told to be the share's.
    let shared = sessions()?.filter_map(|(session, id)| {
        aumid::wanted(target, &id, procs).then(|| ask(&session, id, paused_shows, deadline))
    });
    first_playing(shared)
}

/// A session's answer that is not a song.
enum NoSong {
    Late,
    Failed(windows::core::Error),
}

impl From<windows::core::Error> for NoSong {
    fn from(e: windows::core::Error) -> NoSong {
        NoSong::Failed(e)
    }
}

/// How the session of `app` answers: its song while it plays, or holds it paused when
/// `paused_shows`. A call that fails or does not answer by `deadline` is a failed or late answer,
/// so a busy player does not clear what shows.
fn ask(session: &Session, app: String, paused_shows: bool, deadline: Instant) -> Answer {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Answer::Late;
    }
    match song(session, app, paused_shows, TIMEOUT.min(left)) {
        Ok(Some(song)) => Answer::Song(song),
        Ok(None) => Answer::Quiet,
        Err(NoSong::Late) => Answer::Late,
        Err(NoSong::Failed(e)) => Answer::Failed(format!("media controls: {e}")),
    }
}

/// The session's song while it plays, or holds it paused when `paused_shows`. A stopped,
/// closed, opening or changing session shows nothing, and so does a paused one that does not
/// show, unasked for its properties.
fn song(
    session: &Session,
    app: String,
    paused_shows: bool,
    timeout: Duration,
) -> Result<Option<Found>, NoSong> {
    let paused = match session.GetPlaybackInfo()?.PlaybackStatus()? {
        Status::Playing => false,
        Status::Paused if paused_shows => true,
        _ => return Ok(None),
    };
    let props = properties(session, timeout)?;
    let Some(mut song) = song_of(&props, paused) else {
        return Ok(None);
    };
    // Only whether it has art: the thumbnail is read when the art loads.
    if props.Thumbnail().is_ok() {
        song.art = Some(ArtRef::Smtc {
            app,
            title: song.title.clone(),
            artist: song.artist.clone(),
        });
    }
    Ok(Some(song))
}

/// The song the properties name, without its art.
fn song_of(props: &Properties, paused: bool) -> Option<Found> {
    let artist = text(props.Artist()).or_else(|| text(props.AlbumArtist()));
    let meta = Meta {
        title: text(props.Title()),
        artists: artist.into_iter().collect(),
        art_url: None,
    };
    found(meta, paused)
}

fn properties(session: &Session, timeout: Duration) -> Result<Properties, NoSong> {
    wait(session.TryGetMediaPropertiesAsync()?, timeout)?.ok_or(NoSong::Late)
}

fn text(s: windows::core::Result<HSTRING>) -> Option<String> {
    s.ok()
        .map(|s| s.to_string_lossy())
        .filter(|s| !s.is_empty())
}

fn art_on_mta(app: &str, title: &str, artist: &str) -> Result<Vec<u8>, PlayingError> {
    let _mta = Mta::init().map_err(backend)?;
    let deadline = Instant::now() + ART_BUDGET;
    let mut was_late = false;
    for (session, _) in sessions()?.filter(|(_, id)| id == app) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            was_late = true;
            break;
        }
        match properties(&session, TIMEOUT.min(left)) {
            Ok(props)
                if song_of(&props, false)
                    .is_some_and(|s| s.title == title && s.artist == artist) =>
            {
                let thumbnail = props
                    .Thumbnail()
                    .map_err(|_| PlayingError::Backend("the song has no art".into()))?;
                return read_thumbnail(&thumbnail, deadline);
            }
            Ok(_) | Err(NoSong::Failed(_)) => {}
            Err(NoSong::Late) => was_late = true,
        }
    }
    Err(if was_late {
        late("the player")
    } else {
        PlayingError::Backend("the song no longer plays".into())
    })
}

fn read_thumbnail(
    t: &IRandomAccessStreamReference,
    deadline: Instant,
) -> Result<Vec<u8>, PlayingError> {
    let left = || deadline.saturating_duration_since(Instant::now());
    let stream = wait(t.OpenReadAsync().map_err(backend)?, left())
        .map_err(backend)?
        .ok_or_else(|| late("the art"))?;
    let size = u32::try_from(stream.Size().map_err(backend)?)
        .ok()
        .filter(|&n| n > 0 && n as usize <= MAX_ART_SOURCE)
        .ok_or_else(|| PlayingError::Backend("the art is empty or too large".into()))?;
    let input = stream.GetInputStreamAt(0).map_err(backend)?;
    let reader = DataReader::CreateDataReader(&input).map_err(backend)?;
    let loaded = wait(reader.LoadAsync(size).map_err(backend)?, left())
        .map_err(backend)?
        .ok_or_else(|| late("the art"))?;
    let mut bytes = vec![0u8; loaded.min(size) as usize];
    reader.ReadBytes(&mut bytes).map_err(backend)?;
    Ok(bytes)
}

/// The processes of the apps `ms` picks among those that play.
fn idents(ms: &[AppMatch]) -> Vec<Ident> {
    capture::list_apps()
        .unwrap_or_default()
        .iter()
        .filter(|a| ms.iter().any(|m| m.matches(a)))
        .filter_map(|a| Some(ident(a.pid?, a.binary.clone())))
        .collect()
}

fn ident(pid: u32, binary: Option<String>) -> Ident {
    Ident {
        binary,
        packaged: packaged_id(pid),
    }
}

fn own_binary() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.file_stem()?.to_str()?.to_owned())
}

/// The AUMID of a packaged app's process, or `None` for any other process.
fn packaged_id(pid: u32) -> Option<String> {
    // SAFETY: the handle is ours and `Owned` closes it. `buf` holds `len` u16s, and the call
    // writes at most that many and sets `len` to the count, its NUL included.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let err = GetApplicationUserModelId(*process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        if err == ERROR_INSUFFICIENT_BUFFER || err != ERROR_SUCCESS {
            return None;
        }
        let chars = buf.get(..(len as usize).saturating_sub(1))?;
        Some(String::from_utf16_lossy(chars))
    }
}

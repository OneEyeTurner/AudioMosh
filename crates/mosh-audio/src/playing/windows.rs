//! Windows: the System Media Transport Controls, which every player that shows in the volume
//! flyout feeds: Spotify, the Media Player, browsers and more.
//!
//! A media session names its app only by an AUMID, so [`aumid::wanted`] matches it to the share
//! (see there). It hands its art over as bytes, a PNG or a JPEG.

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;

use super::aumid::{self, Ident};
use super::{
    Answer, ArtRef, Found, MAX_ART_SOURCE, Meta, PlayingError, Target, first_playing, found,
    shows_paused,
};
use crate::control::windows::{Mta, ident, idents, own_binary};

fn backend(e: windows::core::Error) -> PlayingError {
    PlayingError::Backend(format!("media controls: {e}"))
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
    // A thread of its own: the caller's may be an STA, and blocking on WinRT there can hang.
    std::thread::scope(|s| s.spawn(|| on_mta(target, &procs)).join())
        .unwrap_or_else(|_| Err(PlayingError::Backend("the media controls panicked".into())))
}

/// SMTC art arrives as bytes with the song.
pub fn script_art(_bundle: &str) -> Result<Vec<u8>, PlayingError> {
    Err(PlayingError::Unsupported)
}

fn on_mta(target: &Target, procs: &[Ident]) -> Result<Option<Found>, PlayingError> {
    let _mta = Mta::init().map_err(backend)?;
    let manager = Manager::RequestAsync()
        .map_err(backend)?
        .join()
        .map_err(backend)?;
    let sessions = manager.GetSessions().map_err(backend)?;
    let paused_shows = shows_paused(target);
    // A session that does not say which app it is cannot be told to be the share's.
    let shared = (0..sessions.Size().map_err(backend)?).filter_map(|i| {
        let session = sessions.GetAt(i).ok()?;
        let id = session.SourceAppUserModelId().ok()?;
        aumid::wanted(target, &id.to_string_lossy(), procs).then(|| ask(&session, paused_shows))
    });
    first_playing(shared)
}

/// How the session answers: its song while it plays, or holds it paused when `paused_shows`. A
/// call that fails is a failed answer, so a busy player does not clear what shows.
fn ask(session: &Session, paused_shows: bool) -> Answer {
    match song(session, paused_shows) {
        Ok(Some(song)) => Answer::Song(song),
        Ok(None) => Answer::Quiet,
        Err(e) => Answer::Failed(format!("media controls: {e}")),
    }
}

/// The session's song while it plays, or holds it paused when `paused_shows`. A stopped,
/// closed, opening or changing session shows nothing, and so does a paused one that does not
/// show, unasked for its properties and thumbnail.
fn song(session: &Session, paused_shows: bool) -> windows::core::Result<Option<Found>> {
    let paused = match session.GetPlaybackInfo()?.PlaybackStatus()? {
        Status::Playing => false,
        Status::Paused if paused_shows => true,
        _ => return Ok(None),
    };
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let text = |s: windows::core::Result<windows::core::HSTRING>| {
        s.ok()
            .map(|s| s.to_string_lossy())
            .filter(|s| !s.is_empty())
    };
    let artist = text(props.Artist()).or_else(|| text(props.AlbumArtist()));
    let meta = Meta {
        title: text(props.Title()),
        artists: artist.into_iter().collect(),
        art_url: None,
    };
    let Some(mut song) = found(meta, paused) else {
        return Ok(None);
    };
    song.art = props
        .Thumbnail()
        .ok()
        .and_then(|t| thumbnail(&t))
        .map(ArtRef::Bytes);
    Ok(Some(song))
}

fn thumbnail(t: &windows::Storage::Streams::IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = t.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    let size = u32::try_from(size)
        .ok()
        .filter(|&n| n > 0 && n as usize <= MAX_ART_SOURCE)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let loaded = reader.LoadAsync(size).ok()?.join().ok()?;
    let mut bytes = vec![0u8; loaded.min(size) as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

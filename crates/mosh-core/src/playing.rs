//! What a shared player is playing, as the room sees it: a title, an artist, small album art, and
//! whether the player holds the song paused.
//!
//! The sharer reads it from its own player, cleans the text with `wire::clean_text` and
//! re-encodes the art. Every receiver checks [`check`] at the wire boundary, so nothing here is
//! ever a URL or a path: art is bytes whose markers are those of a small baseline or progressive
//! JPEG, which the receiver decodes with a size limit before it shows them.
//! The host keeps one [`Board`] of what each share shows and lets each share change it at most
//! once per [`MIN_GAP_MS`]. See `docs/design/now-playing.md`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ids::{SourceId, StreamKey};
use crate::room::RoomState;
use crate::wire::{MAX_TITLE_CHARS, name_key, text_ok};

/// Album art, in bytes.
pub const MAX_ART_BYTES: usize = 24 * 1024;
/// Album art, in pixels on each side.
pub const MAX_ART_SIDE: u16 = 128;
/// The least time between two changes to what one share shows.
pub const MIN_GAP_MS: u64 = 2_000;

/// What one share plays now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playing {
    /// Text that passes [`shows_text`].
    pub title: String,
    /// Empty when the player names no artist, else text that passes [`shows_text`].
    pub artist: String,
    pub art: Option<Art>,
    /// The player holds this song paused, or has it selected and not playing. The room shows it,
    /// marked paused. Postcard reads a `bool` from one byte that must be 0 or 1, so any other byte
    /// fails the frame at decode.
    pub paused: bool,
}

/// A JPEG of at most [`MAX_ART_SIDE`] pixels a side and [`MAX_ART_BYTES`] bytes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Art(pub Vec<u8>);

impl fmt::Debug for Art {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Art({} bytes)", self.0.len())
    }
}

/// Whether `s` may be a song's title or artist: 1 to 128 characters that pass `text_ok`, with
/// something visible in them, as a name needs. Spaces alone, or invisible characters such as
/// joiners alone, would show an empty song.
pub fn shows_text(s: &str) -> bool {
    text_ok(s, MAX_TITLE_CHARS) && !name_key(s).is_empty()
}

/// Why a [`Playing`] is refused.
pub fn check(p: &Playing) -> Result<(), &'static str> {
    if !shows_text(&p.title) {
        return Err("bad title");
    }
    if !p.artist.is_empty() && !shows_text(&p.artist) {
        return Err("bad artist");
    }
    match &p.art {
        Some(art) if art.0.len() > MAX_ART_BYTES => Err("art too large"),
        Some(art) => match jpeg_size(&art.0) {
            Some((w, h)) if w <= MAX_ART_SIDE && h <= MAX_ART_SIDE => Ok(()),
            Some(_) => Err("art too wide"),
            None => Err("art is not a JPEG"),
        },
        None => Ok(()),
    }
}

/// Only live shares carry what they play. A queued track's title is its queue entry already.
pub fn may_carry(source: SourceId) -> bool {
    source != SourceId::QUEUE
}

/// The width and height of a JPEG whose markers have the shape every decoder reads, and only
/// that shape: SOI, then only tables (DQT, DHT), restart intervals (DRI) and the application
/// segments a JPEG encoder writes, APP0 (JFIF) and APP14 (Adobe), around one frame and its scans,
/// then EOI as the last two bytes. No other APPn segment and no comment, so no ICC profile, Exif
/// or XMP rides along. What an APP0 or APP14 segment holds is not read; the receiver encodes the
/// art again, so it never reaches the page. The frame is baseline (SOF0) or progressive (SOF2) with 8-bit
/// samples and one or three components, and comes before the first scan. `None` for anything
/// else: a URL, a path, another image format, a JPEG cut short, data after EOI, or a second
/// frame or DNL that could change the size.
///
/// This checks the markers, not the compressed data inside a scan. The receiver decodes the art
/// with a [`MAX_ART_SIDE`] limit and re-encodes it before any image decoder of the platform sees
/// it.
pub fn jpeg_size(b: &[u8]) -> Option<(u16, u16)> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    let mut size = None;
    let mut scanned = false;
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        // Any number of 0xFF fill bytes may come before a marker.
        while *b.get(at)? == 0xFF {
            at += 1;
        }
        let marker = *b.get(at)?;
        at += 1;
        match marker {
            0xD9 => return (scanned && at == b.len()).then_some(size?),
            // SOF0, SOF2, DHT, SOS, DQT, DRI, APP0 and APP14. Every other marker, among them the
            // other frame types, the other APPn, COM, DNL, a second SOI or a stray restart, ends
            // the check.
            0xC0 | 0xC2 | 0xC4 | 0xDA | 0xDB | 0xDD | 0xE0 | 0xEE => {}
            _ => return None,
        }
        let len = usize::from(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]));
        let body = b.get(at.checked_add(2)?..at.checked_add(len)?)?;
        at += len;
        match marker {
            0xC0 | 0xC2 => {
                let [precision, h0, h1, w0, w1, comps, ..] = *body else {
                    return None;
                };
                let (h, w) = (u16::from_be_bytes([h0, h1]), u16::from_be_bytes([w0, w1]));
                let ok = size.is_none()
                    && !scanned
                    && precision == 8
                    && h > 0
                    && w > 0
                    && matches!(comps, 1 | 3)
                    && body.len() == 6 + 3 * usize::from(comps);
                if !ok {
                    return None;
                }
                size = Some((w, h));
            }
            0xDA => {
                size?;
                scanned = true;
                at = scan_end(b, at)?;
            }
            _ => {}
        }
    }
}

/// Where the compressed data that starts at `at` ends: the 0xFF of the next marker. Inside it,
/// 0xFF 0x00 is a 0xFF byte and 0xFF 0xD0 to 0xD7 are restart markers, which fill bytes may
/// come before.
fn scan_end(b: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let ff = at + b.get(at..)?.iter().position(|&x| x == 0xFF)?;
        let mut next = ff + 1;
        while *b.get(next)? == 0xFF {
            next += 1;
        }
        match b[next] {
            0x00 if next == ff + 1 => at = next + 1,
            0xD0..=0xD7 => at = next + 1,
            _ => return Some(ff),
        }
    }
}

/// What each share shows, for the room.
pub type Shown = BTreeMap<StreamKey, Arc<Playing>>;

/// The host's record of what each share plays. A share changes what it shows at most once per
/// [`MIN_GAP_MS`], and a flip between paused and playing is a change like any other. An update
/// that comes sooner waits, and a newer one replaces it, so the last word always lands, at most
/// 2 s late. Pure: time is `now_ms`, the host's monotonic clock.
#[derive(Debug, Default)]
pub struct Board {
    shown: Shown,
    /// When each share last changed what it shows. Kept while its member is in the room, so
    /// clearing and setting again cannot beat the limit.
    changed_at: BTreeMap<StreamKey, u64>,
    /// The newest update that came too soon, per share. `None` inside clears.
    held: BTreeMap<StreamKey, Option<Playing>>,
}

impl Board {
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// The share's owner says what it plays now. Applied at once when the share last changed at
    /// least [`MIN_GAP_MS`] ago, else held until then, in place of any update held before. An
    /// update equal to what the share shows changes nothing and drops a held one. The caller
    /// checks that the sender owns `key` and publishes it. True when the board changed.
    pub fn offer(&mut self, key: StreamKey, playing: Option<Playing>, now_ms: u64) -> bool {
        if self.shown.get(&key).map(|p| &**p) == playing.as_ref() {
            self.held.remove(&key);
            return false;
        }
        if self.waiting(key, now_ms) {
            self.held.insert(key, playing);
            return false;
        }
        self.held.remove(&key);
        self.set(key, playing, now_ms);
        true
    }

    fn waiting(&self, key: StreamKey, now_ms: u64) -> bool {
        self.changed_at
            .get(&key)
            .is_some_and(|t| now_ms < t.saturating_add(MIN_GAP_MS))
    }

    fn set(&mut self, key: StreamKey, playing: Option<Playing>, now_ms: u64) {
        match playing {
            Some(p) => self.shown.insert(key, Arc::new(p)),
            None => self.shown.remove(&key),
        };
        self.changed_at.insert(key, now_ms);
    }

    /// True while the board holds a newer song for `key` back.
    pub fn holds(&self, key: StreamKey) -> bool {
        self.held.contains_key(&key)
    }

    /// Applies each held update whose wait is over. True when the board changed.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let due: Vec<StreamKey> = self
            .held
            .keys()
            .filter(|k| !self.waiting(**k, now_ms))
            .copied()
            .collect();
        for key in &due {
            if let Some(p) = self.held.remove(key) {
                self.set(*key, p, now_ms);
            }
        }
        !due.is_empty()
    }

    /// Forgets what each share `state` no longer publishes shows, and the limit of each member
    /// that left. True when the board changed.
    pub fn retain(&mut self, state: &RoomState) -> bool {
        let before = self.shown.len();
        self.shown.retain(|k, _| state.is_published(*k));
        self.held.retain(|k, _| state.is_published(*k));
        self.changed_at
            .retain(|k, _| state.members.contains_key(&k.member));
        self.shown.len() != before
    }
}

#[cfg(test)]
/// The smallest JPEG `jpeg_size` accepts: SOI, a quantization table, a frame of `w` by `h`
/// with `comps` components, a scan header and EOI. Not decodable, which `jpeg_size` does not
/// check.
pub(crate) fn test_jpeg(sof: u8, w: u16, h: u16, comps: u8) -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8];
    b.extend([0xFF, 0xDB, 0x00, 0x43, 0x00]);
    b.extend([1u8; 64]);
    let mut frame = vec![8];
    frame.extend(h.to_be_bytes());
    frame.extend(w.to_be_bytes());
    frame.push(comps);
    for c in 0..comps {
        frame.extend([c + 1, 0x11, 0]);
    }
    b.extend([0xFF, sof]);
    b.extend((frame.len() as u16 + 2).to_be_bytes());
    b.extend(frame);
    b.extend([0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    b.extend([0x12, 0x34, 0xFF, 0x00, 0x56]);
    b.extend([0xFF, 0xD9]);
    b
}

#[cfg(test)]
mod tests {
    use super::test_jpeg as jpeg;
    use super::*;
    use crate::ids::{MemberIdx, PeerAddr, PeerId};
    use crate::room::{Intent, SourceInfo, SourceKind, apply, join};

    fn playing(title: &str) -> Playing {
        Playing {
            title: title.into(),
            artist: "Artist".into(),
            art: None,
            paused: false,
        }
    }

    fn paused(title: &str) -> Playing {
        Playing {
            paused: true,
            ..playing(title)
        }
    }

    #[test]
    fn small_baseline_and_progressive_jpegs_pass() {
        assert_eq!(jpeg_size(&jpeg(0xC0, 128, 96, 3)), Some((128, 96)));
        assert_eq!(jpeg_size(&jpeg(0xC2, 1, 1, 1)), Some((1, 1)));
        let mut p = playing("Song");
        p.art = Some(Art(jpeg(0xC0, 128, 128, 3)));
        assert_eq!(check(&p), Ok(()));
    }

    #[test]
    fn art_that_is_too_big_is_refused() {
        let mut p = playing("Song");
        p.art = Some(Art(jpeg(0xC0, 129, 64, 3)));
        assert_eq!(check(&p), Err("art too wide"));
        p.art = Some(Art(jpeg(0xC0, 64, 129, 3)));
        assert_eq!(check(&p), Err("art too wide"));
        // Padding in an APP0 segment keeps the structure valid but crosses the byte limit.
        let mut big = jpeg(0xC0, 64, 64, 3);
        let pad = MAX_ART_BYTES - big.len() + 1 - 4;
        let mut seg = vec![0xFF, 0xE0];
        seg.extend((pad as u16 + 2).to_be_bytes());
        seg.extend(vec![0u8; pad]);
        big.splice(2..2, seg);
        assert_eq!(big.len(), MAX_ART_BYTES + 1);
        assert_eq!(jpeg_size(&big), Some((64, 64)));
        p.art = Some(Art(big));
        assert_eq!(check(&p), Err("art too large"));
    }

    #[test]
    fn urls_paths_and_other_bytes_are_not_art() {
        for junk in [
            &b"https://i.scdn.co/image/ab67616d0000b273"[..],
            b"http://127.0.0.1:8080/cover.jpg",
            b"file:///home/ada/Music/cover.jpg",
            b"/home/ada/Music/cover.jpg",
            b"C:\\Users\\ada\\cover.jpg",
            b"data:image/jpeg;base64,/9j/4AAQ",
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
            b"GIF89a",
            b"",
            b"\xFF\xD8",
            b"\xFF\xD8\xFF\xD9",
        ] {
            assert_eq!(jpeg_size(junk), None, "{:?}", String::from_utf8_lossy(junk));
            let mut p = playing("Song");
            p.art = Some(Art(junk.to_vec()));
            assert_eq!(check(&p), Err("art is not a JPEG"));
        }
    }

    #[test]
    fn malformed_jpegs_are_refused() {
        let good = jpeg(0xC0, 32, 32, 3);
        // Cut short anywhere, it loses its EOI or a segment runs past the end.
        for n in 2..good.len() - 1 {
            assert_eq!(jpeg_size(&good[..n]), None, "cut at {n}");
        }
        // No EOI.
        let mut b = good.clone();
        b.truncate(b.len() - 2);
        b.extend([0, 0]);
        assert_eq!(jpeg_size(&b), None);
        // A segment length past the end.
        let mut b = good.clone();
        b[4..6].copy_from_slice(&0xFFF0u16.to_be_bytes());
        assert_eq!(jpeg_size(&b), None);
        // Other frame types, 12-bit samples, two components, a zero side.
        for sof in [0xC1, 0xC3, 0xC9, 0xCF] {
            assert_eq!(jpeg_size(&jpeg(sof, 8, 8, 3)), None, "SOF {sof:#x}");
        }
        let mut b = good.clone();
        let sof = b.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        b[sof + 4] = 12;
        assert_eq!(jpeg_size(&b), None, "12-bit");
        assert_eq!(jpeg_size(&jpeg(0xC0, 8, 8, 2)), None);
        assert_eq!(jpeg_size(&jpeg(0xC0, 0, 8, 3)), None);
        // A frame whose length disagrees with its component count.
        let mut b = good.clone();
        b[sof + 3] += 3;
        b.splice(sof + 4 + 15..sof + 4 + 15, [0, 0, 0]);
        assert_eq!(jpeg_size(&b), None);
        // A scan before any frame.
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x02];
        b.extend(&good[2..]);
        assert_eq!(jpeg_size(&b), None);
        // A byte that is no marker where one should be.
        let mut b = good.clone();
        b[2] = 0x00;
        assert_eq!(jpeg_size(&b), None);
    }

    /// `good` with `seg` put in just before its EOI, after the scan.
    fn before_eoi(good: &[u8], seg: &[u8]) -> Vec<u8> {
        let mut b = good.to_vec();
        b.splice(b.len() - 2..b.len() - 2, seg.iter().copied());
        b
    }

    #[test]
    fn nothing_after_the_frame_may_change_its_size_or_hide_data() {
        let good = jpeg(0xC0, 64, 64, 3);
        // A URL where a segment should be.
        let mut b = good[..good.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap()].to_vec();
        b.extend(b"https://evil.example/<script>");
        b.extend([0xFF, 0xD9]);
        assert_eq!(jpeg_size(&b), None);
        // A second frame, before or after the scan, and DNL, which redefines the height.
        let huge = [
            0xFF, 0xC0, 0x00, 0x11, 8, 0xFF, 0xFF, 0xFF, 0xFF, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11,
            0,
        ];
        assert_eq!(jpeg_size(&before_eoi(&good, &huge)), None);
        let mut b = good.clone();
        b.splice(2..2, huge);
        assert_eq!(jpeg_size(&b), None);
        assert_eq!(
            jpeg_size(&before_eoi(&good, &[0xFF, 0xDC, 0x00, 0x04, 0xFF, 0xFF])),
            None
        );
        // Other markers that have no place in a plain JPEG.
        for m in [0x01, 0xC8, 0xCC, 0xD8, 0xDE, 0xDF, 0xF0, 0xFD] {
            assert_eq!(
                jpeg_size(&before_eoi(&good, &[0xFF, m, 0x00, 0x02])),
                None,
                "{m:#x}"
            );
        }
        // A restart marker outside a scan.
        let mut b = good.clone();
        b.splice(2..2, [0xFF, 0xD0]);
        assert_eq!(jpeg_size(&b), None);
        // Anything after EOI, and a scan that never ends.
        let mut b = good.clone();
        b.extend(b"https://evil.example/");
        assert_eq!(jpeg_size(&b), None);
        let mut b = good.clone();
        b.extend([0xFF, 0xD9]);
        assert_eq!(jpeg_size(&b), None);
        let mut b = good[..good.len() - 2].to_vec();
        b.extend([0x00, 0x00]);
        assert_eq!(jpeg_size(&b), None);
        // A stuffed zero after fill bytes is no byte of the data.
        assert_eq!(jpeg_size(&before_eoi(&good, &[0xFF, 0xFF, 0x00])), None);
    }

    #[test]
    fn scans_with_restarts_tables_between_and_fill_bytes_pass() {
        let good = jpeg(0xC2, 16, 16, 3);
        // Restart markers and stuffed bytes inside the data, then a second scan after a table,
        // as a progressive JPEG has, with fill bytes before markers.
        let mut more = vec![
            0xFF, 0xD0, 0x01, 0xFF, 0x00, 0xFF, 0xFF, 0xD7, 0x02, 0xFF, 0xFF,
        ];
        more.extend([0xFF, 0xC4, 0x00, 0x04, 0x00, 0x00]);
        more.extend([
            0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x77,
        ]);
        assert_eq!(jpeg_size(&before_eoi(&good, &more)), Some((16, 16)));
    }

    #[test]
    fn only_the_application_segments_an_encoder_writes_pass() {
        let good = jpeg(0xC0, 16, 16, 3);
        let jfif = [0xFF, 0xE0, 0x00, 0x07, b'J', b'F', b'I', b'F', 0];
        let adobe = [0xFF, 0xEE, 0x00, 0x07, b'A', b'd', b'o', b'b', b'e'];
        for seg in [&jfif[..], &adobe[..]] {
            let mut b = good.clone();
            b.splice(2..2, seg.iter().copied());
            assert_eq!(jpeg_size(&b), Some((16, 16)), "{:#x}", seg[1]);
        }
        // Exif (APP1), ICC and XMP (APP1, APP2), any other APPn, and a comment can carry text, a
        // URL or a profile the room never needs.
        for m in [0xE1, 0xE2, 0xED, 0xEF, 0xFE] {
            let seg = [0xFF, m, 0x00, 0x06, b'h', b't', b't', b'p'];
            let mut b = good.clone();
            b.splice(2..2, seg);
            assert_eq!(jpeg_size(&b), None, "{m:#x} before the frame");
            assert_eq!(
                jpeg_size(&before_eoi(&good, &seg)),
                None,
                "{m:#x} after the scan"
            );
        }
    }

    #[test]
    fn text_follows_the_title_rules() {
        assert_eq!(check(&playing("x")), Ok(()));
        assert_eq!(check(&playing(&"é".repeat(128))), Ok(()));
        assert_eq!(check(&playing(&"é".repeat(129))), Err("bad title"));
        assert_eq!(check(&playing("")), Err("bad title"));
        assert_eq!(check(&playing("a\nb")), Err("bad title"));
        assert_eq!(check(&playing("a\u{202E}b")), Err("bad title"));
        let mut p = playing("Song");
        p.artist = String::new();
        assert_eq!(check(&p), Ok(()), "no artist is fine");
        p.artist = "x".repeat(129);
        assert_eq!(check(&p), Err("bad artist"));
        p.artist = "a\u{2066}b".into();
        assert_eq!(check(&p), Err("bad artist"));
        p.artist = "שלום".into();
        assert_eq!(check(&p), Ok(()));
    }

    #[test]
    fn a_title_or_artist_needs_something_visible() {
        for blank in [
            " ",
            " \u{3000} ",
            "\u{200D}",
            "\u{200B}\u{FE0F}",
            " \u{2060} ",
        ] {
            assert_eq!(check(&playing(blank)), Err("bad title"), "{blank:?}");
            let mut p = playing("Song");
            p.artist = blank.into();
            assert_eq!(check(&p), Err("bad artist"), "{blank:?}");
            assert!(!shows_text(blank));
        }
        // Joiners stay allowed inside visible text: emoji and Persian need them.
        assert_eq!(check(&playing("\u{1F469}\u{200D}\u{1F3A4}")), Ok(()));
        assert!(shows_text("می\u{200C}خواهم"));
    }

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    fn titles(b: &Board) -> Vec<(u8, &str)> {
        b.shown()
            .iter()
            .map(|(k, p)| (k.source.0, p.title.as_str()))
            .collect()
    }

    #[test]
    fn one_change_per_two_seconds_and_the_last_word_lands() {
        let mut b = Board::default();
        let k = key(1, 0);
        assert!(b.offer(k, Some(playing("a")), 1_000));
        // Too soon: held, then replaced by a newer one.
        assert!(!b.offer(k, Some(playing("b")), 1_500));
        assert!(!b.offer(k, Some(playing("c")), 2_000));
        assert_eq!(titles(&b), [(0, "a")]);
        assert!(!b.tick(2_999));
        assert!(b.tick(3_000));
        assert_eq!(titles(&b), [(0, "c")]);
        assert!(!b.tick(10_000), "nothing left to apply");
        // A clear waits like any change, and so does setting again after it.
        assert!(!b.offer(k, None, 4_000));
        assert!(b.tick(5_000));
        assert!(b.shown().is_empty());
        assert!(!b.offer(k, Some(playing("d")), 6_000));
        assert!(b.tick(7_000));
        assert_eq!(titles(&b), [(0, "d")]);
        // Once the gap has passed, a change lands at once.
        assert!(b.offer(k, Some(playing("e")), 9_000));
    }

    #[test]
    fn an_update_equal_to_what_shows_changes_nothing_and_drops_a_held_one() {
        let mut b = Board::default();
        let k = key(1, 0);
        assert!(b.offer(k, Some(playing("a")), 0));
        assert!(!b.offer(k, Some(playing("b")), 100));
        assert!(!b.offer(k, Some(playing("a")), 200), "back to what shows");
        assert!(!b.tick(5_000), "the held update was dropped");
        assert_eq!(titles(&b), [(0, "a")]);
        assert!(!b.offer(key(1, 1), None, 0), "clearing nothing");
    }

    #[test]
    fn pausing_and_playing_again_are_changes_the_limit_paces() {
        let mut b = Board::default();
        let k = key(1, 0);
        assert!(b.offer(k, Some(paused("a")), 0));
        assert!(b.shown()[&k].paused);
        assert!(!b.offer(k, Some(paused("a")), 100), "still paused");
        // Play, pause and play again within the gap: only the last word lands, after the gap.
        assert!(!b.offer(k, Some(playing("a")), 500));
        assert!(!b.offer(k, Some(paused("a")), 900));
        assert!(!b.offer(k, Some(playing("a")), 1_200));
        assert!(b.shown()[&k].paused, "held, not shown");
        assert!(!b.tick(1_999));
        assert!(b.tick(2_000));
        assert_eq!(titles(&b), [(0, "a")]);
        assert!(!b.shown()[&k].paused);
        // Pausing again within the gap of that flip waits too, and an update back to what shows
        // drops it.
        assert!(!b.offer(k, Some(paused("a")), 2_500));
        assert!(!b.offer(k, Some(playing("a")), 2_600));
        assert!(!b.tick(10_000));
        assert!(!b.shown()[&k].paused);
        assert!(b.offer(k, Some(paused("a")), 10_000), "the gap is over");
    }

    #[test]
    fn shares_are_limited_apart() {
        let mut b = Board::default();
        assert!(b.offer(key(1, 0), Some(playing("a")), 0));
        assert!(b.offer(key(1, 1), Some(playing("b")), 1));
        assert!(b.offer(key(2, 0), Some(playing("c")), 2));
        assert_eq!(b.shown().len(), 3);
    }

    #[test]
    fn a_clock_that_runs_backwards_only_waits() {
        let mut b = Board::default();
        let k = key(0, 0);
        assert!(b.offer(k, Some(playing("a")), 10_000));
        assert!(!b.offer(k, Some(playing("b")), 5), "the clock ran back");
        assert!(!b.tick(11_999));
        assert!(b.tick(12_000));
        assert_eq!(titles(&b), [(0, "b")]);
        // Near the end of time the gap saturates instead of wrapping.
        assert!(b.offer(k, Some(playing("c")), u64::MAX - 1));
        assert!(!b.offer(k, Some(playing("d")), 0));
        assert!(!b.tick(u64::MAX - 2));
        assert_eq!(titles(&b), [(0, "c")]);
    }

    #[test]
    fn unpublished_shares_and_leavers_are_forgotten() {
        let mut s = RoomState::default();
        let ann = join(&mut s, PeerId([1; 32]), "ann".into(), PeerAddr::default()).unwrap();
        let bo = join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        for who in [ann, bo] {
            apply(&mut s, who, Intent::Publish(SourceId(0), info.clone()), 0).unwrap();
        }
        let mut b = Board::default();
        assert!(b.offer(key(ann.0, 0), Some(playing("a")), 0));
        assert!(b.offer(key(bo.0, 0), Some(playing("b")), 0));
        assert!(!b.offer(key(bo.0, 0), Some(playing("c")), 1));
        assert!(!b.retain(&s), "both published");
        apply(&mut s, bo, Intent::Unpublish(SourceId(0)), 0).unwrap();
        assert!(b.retain(&s));
        assert_eq!(b.shown().len(), 1);
        assert!(!b.tick(10_000), "the held update went with its share");
        // bo republishes: its limit still holds, since it never left.
        apply(&mut s, bo, Intent::Publish(SourceId(0), info.clone()), 0).unwrap();
        assert!(!b.offer(key(bo.0, 0), Some(playing("d")), 1_000));
        assert!(b.tick(2_000));
        crate::room::leave(&mut s, bo);
        assert!(b.retain(&s));
        assert!(!b.changed_at.contains_key(&key(bo.0, 0)));
    }

    #[test]
    fn only_live_shares_carry_what_they_play() {
        assert!(may_carry(SourceId(0)));
        assert!(may_carry(SourceId(7)));
        assert!(!may_carry(SourceId::QUEUE));
    }
}

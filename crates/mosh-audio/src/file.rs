//! A local audio file as a source: decoded with `symphonia`, 48 kHz interleaved stereo out.

use std::fs::File;
use std::path::Path;

use mosh_core::wire::{CHANNELS, MAX_TITLE_CHARS, SAMPLE_RATE, clean_text};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag};
use symphonia::core::units::{Time, Timestamp};
use thiserror::Error;

use crate::resample::RATE_RANGE;

const RESAMPLE_CHUNK: usize = 1024;
const TITLE_FALLBACK: &str = "untitled";

#[derive(Debug, Error)]
pub enum FileError {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a supported audio file: {0}")]
    Format(#[from] DecodeError),
    #[error("the file holds no audio")]
    NoAudio,
    #[error("the sample rate {0} Hz is outside {lo} to {hi} Hz", lo = RATE_RANGE.start(), hi = RATE_RANGE.end())]
    Rate(u32),
    #[error("resampler: {0}")]
    Resampler(#[from] rubato::ResamplerConstructionError),
}

pub struct FileSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    native: Option<(u32, usize)>,
    resample: Option<Resample>,
    title: String,
    tagged: bool,
    artist: Option<String>,
    duration_ms: Option<u32>,
    ready: Vec<f32>,
    scratch: Vec<f32>,
    stereo: Vec<f32>,
    ended: bool,
    /// Where a seek asked to land, in the track's time base: a seek lands before it, and what
    /// decodes before it is dropped.
    seek_to: Option<Timestamp>,
}

impl FileSource {
    /// Opens `path` and decodes up to the first audio, so a file that cannot play fails here.
    pub fn open(path: &Path) -> Result<Self, FileError> {
        Self::open_as(path, path.extension().and_then(|e| e.to_str()))
    }

    /// [`FileSource::open`] for a file whose name says nothing, such as a download in a
    /// temporary file: `ext` is the media's real extension, a hint for the decoder.
    pub fn open_as(path: &Path, ext: Option<&str>) -> Result<Self, FileError> {
        let mss = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = ext {
            hint.with_extension(ext);
        }
        let mut format = symphonia::default::get_probe().probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or(FileError::NoAudio)?;
        let Some(CodecParameters::Audio(params)) = &track.codec_params else {
            return Err(FileError::NoAudio);
        };
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())?;
        let duration_ms = params
            .sample_rate
            .filter(|&r| r > 0)
            .zip(track.num_frames)
            .and_then(|(rate, frames)| {
                u32::try_from(frames.checked_mul(1000)? / u64::from(rate)).ok()
            });
        let track = track.id;
        let (tagged, artist) = format
            .metadata()
            .skip_to_latest()
            .map(|m| {
                let find = |want: fn(&StandardTag) -> Option<&str>| {
                    m.media
                        .tags
                        .iter()
                        .find_map(|t| t.std.as_ref().and_then(want))
                        .map(|s| clean_text(s, MAX_TITLE_CHARS))
                        .filter(|s| !s.is_empty())
                };
                let title = find(|t| match t {
                    StandardTag::TrackTitle(s) => Some(s.as_str()),
                    _ => None,
                });
                let artist = find(|t| match t {
                    StandardTag::Artist(s) => Some(s.as_str()),
                    _ => None,
                });
                (title, artist)
            })
            .unwrap_or_default();
        let has_tag = tagged.is_some();
        let title = tagged.unwrap_or_else(|| {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            Some(clean_text(&stem, MAX_TITLE_CHARS))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| TITLE_FALLBACK.into())
        });
        let mut file = Self {
            format,
            decoder,
            track,
            native: None,
            resample: None,
            title,
            tagged: has_tag,
            artist,
            duration_ms,
            ready: Vec::new(),
            scratch: Vec::new(),
            stereo: Vec::new(),
            ended: false,
            seek_to: None,
        };
        file.fill()?;
        if file.ready.is_empty() {
            return Err(FileError::NoAudio);
        }
        Ok(file)
    }

    /// The `TrackTitle` tag, else the file name without its extension. Always a valid wire title.
    pub fn title(&self) -> String {
        self.title.clone()
    }

    /// Whether [`FileSource::title`] came from a `TrackTitle` tag rather than the file name.
    pub fn titled_by_tag(&self) -> bool {
        self.tagged
    }

    /// The `Artist` tag, cleaned like the title, if the file has one.
    pub fn artist(&self) -> Option<&str> {
        self.artist.as_deref()
    }

    /// The length the container declares. `None` when it declares none, as some MP3s do not.
    pub fn duration_ms(&self) -> Option<u32> {
        self.duration_ms
    }

    /// Appends the next decoded audio to `out`, interleaved stereo at 48 kHz, and returns how many
    /// samples it appended. Returns 0 at the end, after a read error, or after a decoder error other
    /// than a bad packet. Bad packets are skipped.
    pub fn read(&mut self, out: &mut Vec<f32>) -> usize {
        while self.ready.is_empty() && !self.ended {
            if self.fill().is_err() {
                self.ended = true;
            }
        }
        let n = self.ready.len();
        out.append(&mut self.ready);
        n
    }

    /// Plays on from `at_ms` into the track, to the frame. Audio read before the seek and not yet
    /// taken is dropped. A file that cannot seek there fails, and plays on where it was.
    pub fn seek(&mut self, at_ms: u32) -> Result<(), FileError> {
        let to = SeekTo::Time {
            time: Time::from_millis_u64(at_ms.into()),
            track_id: Some(self.track),
        };
        let seeked = self.format.seek(SeekMode::Accurate, to)?;
        self.decoder.reset();
        self.ready.clear();
        self.ended = false;
        if let Some(r) = &self.resample {
            self.resample = Some(Resample::new(r.rate)?);
        }
        self.seek_to = Some(seeked.required_ts);
        Ok(())
    }

    /// The frames at the file's own rate from `from` to `to`, both in the track's time base.
    fn frames_between(&self, from: Timestamp, to: Timestamp) -> usize {
        let base = self
            .format
            .tracks()
            .iter()
            .find(|t| t.id == self.track)
            .and_then(|t| t.time_base);
        let (Some(base), Some((rate, _))) = (base, self.native) else {
            return 0;
        };
        let ticks = u128::try_from(to.get().saturating_sub(from.get())).unwrap_or(0);
        let frames =
            ticks * u128::from(base.numer.get()) * u128::from(rate) / u128::from(base.denom.get());
        usize::try_from(frames).unwrap_or(usize::MAX)
    }

    fn fill(&mut self) -> Result<(), FileError> {
        while self.ready.is_empty() {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.finish();
                    return Ok(());
                }
                Err(e) => {
                    self.finish();
                    return Err(e.into());
                }
            };
            if packet.track_id != self.track {
                continue;
            }
            let pts = packet.pts;
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                Err(DecodeError::DecodeError(_) | DecodeError::IoError(_)) => continue,
                Err(e) => {
                    self.finish();
                    return Err(e.into());
                }
            };
            if buf.frames() == 0 {
                continue;
            }
            let spec = (buf.spec().rate(), buf.spec().channels().count());
            let native = match self.native {
                Some(native) => native,
                None => {
                    let rate = spec.0;
                    if !RATE_RANGE.contains(&rate) {
                        return Err(FileError::Rate(rate));
                    }
                    if rate != SAMPLE_RATE {
                        self.resample = Some(Resample::new(rate)?);
                    }
                    *self.native.insert(spec)
                }
            };
            if spec != native || spec.1 == 0 {
                self.finish();
                return Err(DecodeError::Unsupported("the format changes mid-stream").into());
            }
            to_stereo(&buf, &mut self.scratch, &mut self.stereo);
            if let Some(to) = self.seek_to {
                // Timed by the packet, not by where the seek said it landed: a decoder such as
                // Vorbis gives nothing for the first packet after a reset.
                let frames = self.stereo.len() / CHANNELS;
                let early = self.frames_between(pts, to).min(frames);
                self.stereo.drain(..early * CHANNELS);
                if early < frames {
                    self.seek_to = None;
                }
            }
            match &mut self.resample {
                Some(r) => r.push(&self.stereo, &mut self.ready),
                None => self.ready.append(&mut self.stereo),
            }
        }
        Ok(())
    }

    fn finish(&mut self) {
        if !self.ended {
            self.ended = true;
            if let Some(r) = &mut self.resample {
                r.finish(&mut self.ready);
            }
        }
    }
}

fn to_stereo(buf: &GenericAudioBufferRef, scratch: &mut Vec<f32>, stereo: &mut Vec<f32>) {
    buf.copy_to_vec_interleaved(scratch);
    stereo.clear();
    match buf.spec().channels().count() {
        1 => stereo.extend(scratch.iter().flat_map(|&s| [s, s])),
        n => stereo.extend(scratch.chunks_exact(n).flat_map(|f| [f[0], f[1]])),
    }
}

struct Resample {
    fft: Fft<f32>,
    pending: Vec<f32>,
    out_buf: Vec<f32>,
    skip: usize,
    in_frames: u64,
    out_frames: u64,
    rate: u32,
}

impl Resample {
    fn new(rate: u32) -> Result<Self, FileError> {
        let fft = Fft::<f32>::new(
            rate as usize,
            SAMPLE_RATE as usize,
            RESAMPLE_CHUNK,
            CHANNELS,
            FixedSync::Input,
        )?;
        Ok(Self {
            out_buf: vec![0.0; fft.output_frames_max() * CHANNELS],
            skip: fft.output_delay(),
            fft,
            pending: Vec::new(),
            in_frames: 0,
            out_frames: 0,
            rate,
        })
    }

    fn push(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        self.pending.extend_from_slice(stereo);
        self.in_frames += (stereo.len() / CHANNELS) as u64;
        while self.pending.len() >= RESAMPLE_CHUNK * CHANNELS {
            self.chunk(out);
        }
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        let want = (self.in_frames * u64::from(SAMPLE_RATE)).div_ceil(u64::from(self.rate));
        let start = out.len();
        let before = self.out_frames;
        while self.out_frames < want {
            self.pending.resize(RESAMPLE_CHUNK * CHANNELS, 0.0);
            self.chunk(out);
        }
        let over = (self.out_frames - want) as usize;
        let keep = ((self.out_frames - before) as usize - over) * CHANNELS;
        out.truncate(start + keep);
        self.pending.clear();
    }

    fn chunk(&mut self, out: &mut Vec<f32>) {
        let input = InterleavedSlice::new(
            &self.pending[..RESAMPLE_CHUNK * CHANNELS],
            CHANNELS,
            RESAMPLE_CHUNK,
        )
        .expect("the slice holds one chunk");
        let out_cap = self.out_buf.len() / CHANNELS;
        let mut output = InterleavedSlice::new_mut(&mut self.out_buf, CHANNELS, out_cap)
            .expect("the buffer holds the largest output");
        let (_, written) = self
            .fft
            .process_into_buffer(&input, &mut output, None)
            .expect("buffers sized by the resampler");
        self.pending.drain(..RESAMPLE_CHUNK * CHANNELS);
        let skipped = self.skip.min(written);
        self.skip -= skipped;
        out.extend_from_slice(&self.out_buf[skipped * CHANNELS..written * CHANNELS]);
        self.out_frames += (written - skipped) as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    pub(crate) fn wav_bytes(
        hz: f64,
        secs: f64,
        rate: u32,
        channels: u16,
        title: Option<&str>,
    ) -> Vec<u8> {
        let frames = (f64::from(rate) * secs) as usize;
        let samples = (0..frames)
            .map(|i| ((TAU * hz * i as f64 / f64::from(rate)).sin() * 0.5 * 32767.0) as i16);
        riff(samples, rate, channels, title)
    }

    /// A 16-bit PCM WAV of `samples`, each in every channel.
    fn riff(
        samples: impl Iterator<Item = i16>,
        rate: u32,
        channels: u16,
        title: Option<&str>,
    ) -> Vec<u8> {
        let mut data = Vec::new();
        for s in samples {
            for _ in 0..channels {
                data.extend(s.to_le_bytes());
            }
        }
        // An ID3v2.4 tag in front of the RIFF header: symphonia 0.6 drops WAV INFO chunks.
        let mut b = Vec::new();
        if let Some(t) = title {
            let syncsafe = |n: u32| [21, 14, 7, 0].map(|shift| (n >> shift) as u8 & 0x7f);
            let frame_len = 1 + t.len() as u32;
            b.extend(b"ID3\x04\x00\x00");
            b.extend(syncsafe(10 + frame_len));
            b.extend(b"TIT2");
            b.extend(syncsafe(frame_len));
            b.extend([0, 0, 3]); // flags, then the UTF-8 text encoding
            b.extend(t.as_bytes());
        }
        let block = channels * 2;
        b.extend(b"RIFF");
        b.extend((4 + 24 + 8 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * u32::from(block)).to_le_bytes());
        b.extend(block.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    /// A scratch folder per test, removed when the test ends.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("mosh-file-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn decode_all(path: &Path) -> (FileSource, Vec<f32>) {
        let mut f = FileSource::open(path).unwrap();
        let mut out = Vec::new();
        while f.read(&mut out) > 0 {}
        (f, out)
    }

    fn left_hz(samples: &[f32]) -> f64 {
        let l: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let (a, b) = (l.len() / 10, l.len() * 9 / 10);
        let mut crossings = Vec::new();
        for i in a.max(1)..b {
            if l[i - 1] < 0.0 && l[i] >= 0.0 {
                crossings.push(i as f64 - 1.0 + f64::from(-l[i - 1] / (l[i] - l[i - 1])));
            }
        }
        (crossings.len() - 1) as f64 * f64::from(SAMPLE_RATE)
            / (crossings[crossings.len() - 1] - crossings[0])
    }

    #[test]
    fn a_48k_stereo_wav_decodes_to_440_hz() {
        let dir = Dir::new("tone48");
        let path = dir.write("tone48.wav", &wav_bytes(440.0, 1.0, 48_000, 2, None));
        let (f, out) = decode_all(&path);
        assert_eq!(out.len(), 2 * 48_000);
        assert!((left_hz(&out) - 440.0).abs() < 0.5, "{}", left_hz(&out));
        assert_eq!(f.duration_ms(), Some(1000));
        assert_eq!(out[0], out[1], "both channels carry the tone");
    }

    #[test]
    fn mono_and_other_rates_come_out_48k_stereo_with_the_same_length() {
        let dir = Dir::new("rates");
        for (rate, channels) in [
            (44_100, 1),
            (22_050, 2),
            (96_000, 1),
            (8_000, 2),
            (384_000, 2),
        ] {
            let path = dir.write(
                &format!("tone{rate}x{channels}.wav"),
                &wav_bytes(440.0, 2.0, rate, channels, None),
            );
            let (_, out) = decode_all(&path);
            assert_eq!(out.len(), 2 * 96_000, "{rate} Hz x{channels}");
            assert!(
                (left_hz(&out) - 440.0).abs() < 0.5,
                "{rate}: {}",
                left_hz(&out)
            );
            let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.45..0.55).contains(&peak), "{rate}: peak {peak}");
        }
    }

    #[test]
    fn a_rate_outside_8_to_384_khz_is_refused_before_it_is_resampled() {
        let dir = Dir::new("refused");
        for rate in [1, 7_999, 384_001] {
            let bytes = wav_bytes(440.0, 64.0 / f64::from(rate), rate, 2, None);
            let err = FileSource::open(&dir.write(&format!("rate{rate}.wav"), &bytes)).err();
            assert!(
                matches!(err, Some(FileError::Rate(r)) if r == rate),
                "{rate} Hz: {err:?}"
            );
        }
    }

    #[test]
    fn the_title_is_the_tag_else_the_file_name() {
        let dir = Dir::new("title");
        let tagged = dir.write(
            "tagged-name.wav",
            &wav_bytes(440.0, 0.1, 48_000, 2, Some("My Song")),
        );
        let file = FileSource::open(&tagged).unwrap();
        assert_eq!(
            (file.title().as_str(), file.titled_by_tag()),
            ("My Song", true)
        );
        let plain = dir.write("Plain Name.v2.wav", &wav_bytes(440.0, 0.1, 48_000, 2, None));
        let file = FileSource::open(&plain).unwrap();
        assert_eq!(
            (file.title().as_str(), file.titled_by_tag()),
            ("Plain Name.v2", false)
        );
    }

    #[test]
    fn the_artist_is_the_tag_cleaned_like_a_title() {
        let syncsafe = |n: u32| [21, 14, 7, 0].map(|shift| (n >> shift) as u8 & 0x7f);
        let mut frames = Vec::new();
        for (id, text) in [(b"TIT2", "Song"), (b"TPE1", " The\u{7} Band ")] {
            frames.extend(id);
            frames.extend(syncsafe(1 + text.len() as u32));
            frames.extend([0, 0, 3]);
            frames.extend(text.as_bytes());
        }
        let mut b = b"ID3\x04\x00\x00".to_vec();
        b.extend(syncsafe(frames.len() as u32));
        b.extend(frames);
        b.extend(wav_bytes(440.0, 0.1, 48_000, 2, None));
        let dir = Dir::new("artist");
        let file = FileSource::open(&dir.write("a.wav", &b)).unwrap();
        assert_eq!(
            (file.title().as_str(), file.artist()),
            ("Song", Some("The Band"))
        );
        let plain = dir.write("b.wav", &wav_bytes(440.0, 0.1, 48_000, 2, Some("x")));
        assert_eq!(FileSource::open(&plain).unwrap().artist(), None);
    }

    #[test]
    fn a_title_holds_nothing_the_wire_refuses_and_is_cut_to_128() {
        let dir = Dir::new("clean");
        let long = "x".repeat(200);
        let path = dir.write(
            &format!("{long}.wav"),
            &wav_bytes(440.0, 0.1, 48_000, 2, None),
        );
        let title = FileSource::open(&path).unwrap().title();
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        let rtl = dir.write(
            "rtl.wav",
            &wav_bytes(440.0, 0.1, 48_000, 2, Some("a\u{202E}b\u{7}c")),
        );
        assert_eq!(FileSource::open(&rtl).unwrap().title(), "abc");
        let blank = dir.write("\u{202E}.wav", &wav_bytes(440.0, 0.1, 48_000, 2, None));
        assert_eq!(FileSource::open(&blank).unwrap().title(), TITLE_FALLBACK);
    }

    #[test]
    fn a_file_with_no_extension_opens_with_a_hint() {
        let dir = Dir::new("hint");
        let path = dir.write("audiomosh-x.part", &wav_bytes(440.0, 0.5, 48_000, 2, None));
        let mut f = FileSource::open_as(&path, Some("wav")).unwrap();
        let mut out = Vec::new();
        while f.read(&mut out) > 0 {}
        assert_eq!(out.len(), 2 * 24_000);
    }

    #[test]
    fn a_file_cut_short_ends_the_track_and_garbage_is_refused() {
        let dir = Dir::new("cut");
        let mut bytes = wav_bytes(440.0, 1.0, 48_000, 2, None);
        bytes.truncate(bytes.len() / 2);
        let (_, out) = decode_all(&dir.write("cut.wav", &bytes));
        assert!(!out.is_empty() && out.len() < 2 * 48_000, "{}", out.len());
        for junk in [&b""[..], &b"not audio at all, just text"[..]] {
            assert!(FileSource::open(&dir.write("junk.wav", junk)).is_err());
        }
        assert!(FileSource::open(Path::new("/nonexistent/x.wav")).is_err());
    }

    fn ffmpeg_tone(
        dir: &Dir,
        name: &str,
        secs: u32,
        rate: u32,
        codec_args: &[&str],
    ) -> std::path::PathBuf {
        let path = dir.write(name, b"");
        std::fs::remove_file(&path).unwrap();
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=440:sample_rate={rate}:duration={secs}"
            ))
            .args(["-ac", "2"])
            .args(codec_args)
            .arg(&path)
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        path
    }

    #[test]
    #[ignore = "needs ffmpeg"]
    fn every_listed_format_decodes_to_440_hz() {
        let dir = Dir::new("formats");
        let cases: [(&str, &[&str]); 5] = [
            ("t.mp3", &["-c:a", "libmp3lame"]),
            ("t.flac", &["-c:a", "flac"]),
            ("t.ogg", &["-c:a", "libvorbis"]),
            ("t.m4a", &["-c:a", "aac"]),
            ("t.wav", &["-c:a", "pcm_s24le"]),
        ];
        for (name, args) in cases {
            for rate in [44_100, 48_000] {
                let path = ffmpeg_tone(&dir, name, 2, rate, args);
                let (f, out) = decode_all(&path);
                let secs = out.len() as f64 / 96_000.0;
                assert!((1.9..2.2).contains(&secs), "{name}@{rate}: {secs} s");
                assert!(
                    (left_hz(&out) - 440.0).abs() < 1.0,
                    "{name}@{rate}: {}",
                    left_hz(&out)
                );
                println!(
                    "{name}@{rate}: {secs:.3} s, duration {:?}, title {:?}",
                    f.duration_ms(),
                    f.title()
                );
            }
        }
    }

    #[test]
    #[ignore = "needs ffmpeg"]
    fn a_seek_in_every_listed_format_lands_where_it_was_asked() {
        let dir = Dir::new("seekformats");
        // Lossless: the very frame.
        let clock = clock(&dir, 44_100);
        let flac = dir.0.join("clock.flac");
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&clock)
            .args(["-c:a", "flac"])
            .arg(&flac)
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        for path in [&clock, &flac] {
            let mut f = FileSource::open(path).unwrap();
            f.seek(1_234).unwrap();
            let out = rest(&mut f);
            let frames = out.len() / CHANNELS;
            let mid = ms(out[frames / 2 * CHANNELS]);
            let want = 1_234.0 + (3_000.0 - 1_234.0) / 2.0;
            assert!((mid - want).abs() < 3.0, "{path:?}: {mid}, not {want}");
        }
        // Lossy: what is left after the seek.
        let cases: [(&str, &[&str]); 4] = [
            ("t.mp3", &["-c:a", "libmp3lame"]),
            ("t.ogg", &["-c:a", "libvorbis"]),
            ("t.m4a", &["-c:a", "aac"]),
            ("t.wav", &["-c:a", "pcm_s24le"]),
        ];
        for (name, args) in cases {
            let path = ffmpeg_tone(&dir, name, 2, 44_100, args);
            let whole = decode_all(&path).1.len() / CHANNELS;
            let mut f = FileSource::open(&path).unwrap();
            f.seek(1_500).unwrap();
            let left = rest(&mut f).len() / CHANNELS;
            println!("{name}: {left} of {whole} frames left after 1.5 s");
            assert!(
                (whole - left).abs_diff(1_500 * 48) <= 48 * 5,
                "{name}: {} frames skipped",
                whole - left
            );
        }
    }

    #[test]
    #[ignore = "needs ffmpeg, prints a timing"]
    fn decoding_an_mp3_runs_far_ahead_of_real_time() {
        let dir = Dir::new("speed");
        let path = ffmpeg_tone(
            &dir,
            "long.mp3",
            120,
            44_100,
            &["-c:a", "libmp3lame", "-b:a", "192k"],
        );
        let start = std::time::Instant::now();
        let (_, out) = decode_all(&path);
        let took = start.elapsed().as_secs_f64();
        let audio = out.len() as f64 / 96_000.0;
        println!(
            "decoded {audio:.1} s in {took:.3} s: {:.0}x real time",
            audio / took
        );
        assert!(audio / took > 20.0);
    }

    /// 3 s at `rate` whose every sample holds the millisecond it plays at.
    fn clock(dir: &Dir, rate: u32) -> std::path::PathBuf {
        let samples = (0..rate * 3).map(|i| (u64::from(i) * 1000 / u64::from(rate)) as i16);
        dir.write(&format!("clock{rate}.wav"), &riff(samples, rate, 1, None))
    }

    fn rest(f: &mut FileSource) -> Vec<f32> {
        let mut out = Vec::new();
        while f.read(&mut out) > 0 {}
        out
    }

    fn ms(sample: f32) -> f32 {
        sample * 32768.0
    }

    #[test]
    fn a_seek_plays_on_from_that_very_frame() {
        let dir = Dir::new("seek48");
        let mut f = FileSource::open(&clock(&dir, 48_000)).unwrap();
        let mut head = Vec::new();
        f.read(&mut head);
        f.seek(1_234).unwrap();
        let out = rest(&mut f);
        assert_eq!(ms(out[0]), 1_234.0, "it starts at the frame asked for");
        assert_eq!(out.len(), (3_000 - 1_234) * 48 * CHANNELS);
        // And back.
        f.seek(500).unwrap();
        let out = rest(&mut f);
        assert_eq!(ms(out[0]), 500.0);
        assert_eq!(out.len(), 2_500 * 48 * CHANNELS);
    }

    #[test]
    fn a_seek_in_a_file_at_another_rate_comes_out_48k_from_there() {
        let dir = Dir::new("seek441");
        let mut f = FileSource::open(&clock(&dir, 44_100)).unwrap();
        f.seek(2_000).unwrap();
        let out = rest(&mut f);
        let frames = out.len() / CHANNELS;
        assert!(
            frames.abs_diff(1_000 * 48) <= 48,
            "{frames} frames for the last second"
        );
        let mid = ms(out[frames / 2 * CHANNELS]);
        assert!((mid - 2_500.0).abs() < 3.0, "{mid}");
    }
}

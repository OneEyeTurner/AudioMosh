//! Minimal 16-bit stereo 48 kHz WAV writer whose header stays valid while recording.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

use mosh_core::wire::{CHANNELS, SAMPLE_RATE};

const HEADER_LEN: u32 = 44;
const FRAME_BYTES: u32 = CHANNELS as u32 * 2;
/// The largest data chunk, in whole frames, whose RIFF size (`36 + data_len`) fits a `u32`:
/// about 6.2 hours at this format.
const MAX_DATA_LEN: u32 = (u32::MAX - (HEADER_LEN - 8)) / FRAME_BYTES * FRAME_BYTES;

pub struct WavWriter {
    file: File,
    data_len: u32,
    pending: Vec<u8>,
    /// Set by the first failed sync, the size limit included. The writer then drops all samples,
    /// so the caller hears of the failure once and memory stays flat.
    stopped: bool,
}

impl WavWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut w = Self {
            file: File::create(path)?,
            data_len: 0,
            pending: Vec::new(),
            stopped: false,
        };
        w.file.write_all(&header(0))?;
        Ok(w)
    }

    pub fn push(&mut self, samples: &[f32]) {
        if self.stopped {
            return;
        }
        self.pending.extend(
            samples
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()),
        );
    }

    /// Writes the pending samples, then the sizes, so a crash leaves a file that reads up to the
    /// last sync. The header is rewritten after the data, never before it. Returns an error once,
    /// on the first failed write or when the file reaches the WAV size limit, then stops.
    pub fn sync(&mut self) -> io::Result<()> {
        if self.stopped {
            return Ok(());
        }
        let r = self.write_pending();
        self.pending.clear();
        self.stopped = r.is_err();
        r
    }

    fn write_pending(&mut self) -> io::Result<()> {
        let room = (MAX_DATA_LEN - self.data_len) as usize;
        let fits = &self.pending[..self.pending.len().min(room)];
        self.file.write_all(fits)?;
        self.data_len += fits.len() as u32;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.data_len))?;
        self.file.seek(SeekFrom::Start(
            u64::from(HEADER_LEN) + u64::from(self.data_len),
        ))?;
        if fits.len() < self.pending.len() {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "the WAV reached its 4 GiB size limit, recording stopped",
            ));
        }
        Ok(())
    }
}

fn header(data_len: u32) -> [u8; HEADER_LEN as usize] {
    let (ch, rate) = (CHANNELS as u16, SAMPLE_RATE);
    let mut h = Vec::with_capacity(HEADER_LEN as usize);
    h.extend(b"RIFF");
    h.extend((HEADER_LEN - 8 + data_len).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(ch.to_le_bytes());
    h.extend(rate.to_le_bytes());
    h.extend((rate * u32::from(ch) * 2).to_le_bytes());
    h.extend((ch * 2).to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(data_len.to_le_bytes());
    h.try_into().expect("header is 44 bytes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_wav() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("mosh-wav-{}.wav", rand::random::<u64>()))
    }

    /// File length, then the RIFF and data sizes from the header.
    fn sizes(path: &Path) -> (usize, u32, u32) {
        let b = std::fs::read(path).unwrap();
        let at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        (b.len(), at(4), at(40))
    }

    #[test]
    fn file_is_valid_after_every_sync() {
        let path = temp_wav();
        let mut w = WavWriter::create(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap().len(), 44);
        w.push(&[0.5, -0.5, 2.0, -2.0]);
        w.sync().unwrap();
        w.push(&[0.0, 0.0]);
        w.sync().unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(b.len(), 44 + 12);
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 36 + 12);
        assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()), 12);
        let s = |i: usize| i16::from_le_bytes(b[44 + 2 * i..46 + 2 * i].try_into().unwrap());
        assert_eq!([s(0), s(1), s(2), s(3)], [16384, -16384, 32767, -32767]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stops_at_the_size_limit() {
        let path = temp_wav();
        let mut w = WavWriter::create(&path).unwrap();
        // As if about 6 hours were recorded: two more frames fit.
        w.data_len = MAX_DATA_LEN - 2 * FRAME_BYTES;
        w.push(&[0.5; 4]);
        w.sync().unwrap();
        w.push(&[0.5; 4]);
        assert_eq!(w.sync().unwrap_err().kind(), io::ErrorKind::FileTooLarge);
        w.push(&[0.5; 4]);
        w.sync().expect("the limit is reported once");
        let (len, riff, data) = sizes(&path);
        std::fs::remove_file(path).unwrap();
        assert_eq!(len, 44 + 8, "nothing is written past the limit");
        assert_eq!((riff, data), (MAX_DATA_LEN + 36, MAX_DATA_LEN));
    }

    #[test]
    fn stops_after_a_write_error() {
        let path = temp_wav();
        let mut w = WavWriter::create(&path).unwrap();
        w.push(&[0.5; 2]);
        w.sync().unwrap();
        // A read-only handle fails every write, as a full disk does.
        w.file = File::open(&path).unwrap();
        w.push(&[0.5; 2]);
        assert!(w.sync().is_err());
        w.push(&[0.5; 2]);
        assert!(w.pending.is_empty(), "nothing is buffered after the error");
        w.sync().expect("the error is reported once");
        let (len, riff, data) = sizes(&path);
        std::fs::remove_file(path).unwrap();
        assert_eq!((len, riff, data), (44 + 4, 36 + 4, 4), "the last good sync");
    }
}

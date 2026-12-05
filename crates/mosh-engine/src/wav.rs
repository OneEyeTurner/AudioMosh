//! Minimal 16-bit stereo 48 kHz WAV writer whose header stays valid while recording.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

use mosh_core::wire::{CHANNELS, SAMPLE_RATE};

const HEADER_LEN: u32 = 44;

pub struct WavWriter {
    file: File,
    data_len: u32,
    pending: Vec<u8>,
}

impl WavWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut w = Self {
            file: File::create(path)?,
            data_len: 0,
            pending: Vec::new(),
        };
        w.file.write_all(&header(0))?;
        Ok(w)
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.pending.extend(
            samples
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()),
        );
    }

    /// Writes the pending samples, then the sizes, so a crash leaves a file that reads up to the
    /// last sync. The header is rewritten after the data, never before it.
    pub fn sync(&mut self) -> io::Result<()> {
        self.file.write_all(&self.pending)?;
        // A WAV data chunk caps at 4 GiB, about 6 hours at this format.
        self.data_len = self.data_len.saturating_add(self.pending.len() as u32);
        self.pending.clear();
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.data_len))?;
        self.file
            .seek(SeekFrom::Start(u64::from(HEADER_LEN + self.data_len)))?;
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

    #[test]
    fn file_is_valid_after_every_sync() {
        let path = std::env::temp_dir().join(format!("mosh-wav-{}.wav", rand::random::<u64>()));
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
}

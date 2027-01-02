//! Reads the WAVs the engine writes and measures them.
#![allow(dead_code)]

pub struct Wav {
    /// Interleaved stereo, scaled to -1..1.
    pub samples: Vec<f32>,
}

pub const RATE: f64 = 48_000.0;

/// A WAV in the temp folder, named for its test and this process, and removed when it drops, so a
/// test that panics leaves no file behind.
pub struct TempWav(std::path::PathBuf);

impl TempWav {
    pub fn new(name: &str) -> TempWav {
        TempWav(std::env::temp_dir().join(format!("mosh-{name}-{}.wav", std::process::id())))
    }
}

impl std::ops::Deref for TempWav {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn read(path: &std::path::Path) -> Wav {
    let b = std::fs::read(path).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..16], b"WAVEfmt ");
    assert_eq!(u16::from_le_bytes([b[22], b[23]]), 2, "stereo");
    assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 48_000);
    assert_eq!(u16::from_le_bytes([b[34], b[35]]), 16);
    assert_eq!(&b[36..40], b"data");
    let len = u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize;
    assert_eq!(b.len(), 44 + len, "header length matches the file");
    assert_eq!(
        u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize,
        36 + len
    );
    let samples = b[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
        .collect();
    Wav { samples }
}

impl Wav {
    pub fn left(&self) -> Vec<f32> {
        self.samples.iter().step_by(2).copied().collect()
    }

    /// Index of the first frame louder than `thresh`.
    pub fn first_sound(&self, thresh: f32) -> Option<usize> {
        self.left().iter().position(|s| s.abs() > thresh)
    }

    /// Frequency from rising zero crossings with linear interpolation, over `from..`.
    pub fn frequency(&self, from: usize) -> f64 {
        let l = self.left();
        let mut crossings = Vec::new();
        for i in from.max(1)..l.len() {
            if l[i - 1] < 0.0 && l[i] >= 0.0 {
                crossings.push(i as f64 - 1.0 + f64::from(-l[i - 1] / (l[i] - l[i - 1])));
            }
        }
        assert!(crossings.len() > 10, "no tone found");
        (crossings.len() - 1) as f64 * RATE / (crossings[crossings.len() - 1] - crossings[0])
    }

    /// Longest run of frames where both channels are exactly zero, from `from`, in ms.
    pub fn longest_zero_run_ms(&self, from: usize) -> f64 {
        let (mut best, mut run) = (0usize, 0usize);
        for f in self.samples[from * 2..].as_chunks::<2>().0 {
            run = if f[0] == 0.0 && f[1] == 0.0 {
                run + 1
            } else {
                0
            };
            best = best.max(run);
        }
        best as f64 * 1000.0 / RATE
    }

    /// The frames of each run of digital silence at least `min_ms` long.
    pub fn zero_runs(&self, min_ms: f64) -> Vec<std::ops::Range<usize>> {
        let min = (min_ms * RATE / 1000.0) as usize;
        let frames = self.samples.as_chunks::<2>().0;
        let mut runs = Vec::new();
        let mut start = None;
        for (i, f) in frames.iter().enumerate() {
            match (f[0] == 0.0 && f[1] == 0.0, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    if i - s >= min {
                        runs.push(s..i);
                    }
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start.filter(|&s| frames.len() - s >= min) {
            runs.push(s..frames.len());
        }
        runs
    }
}

impl Wav {
    /// Amplitude of the `hz` component of the left channel: the mean Goertzel magnitude over
    /// blocks of 20 cycles. The receiver's drift correction may play a tone up to 0.5% off pitch,
    /// which one Goertzel over a long window reads as near silence. A 20-cycle block loses under
    /// 2% at that offset, and its main lobe still ends 5% either side of `hz`.
    pub fn amplitude_at(&self, hz: f64) -> f64 {
        let l = self.left();
        let blocks = l.chunks_exact((20.0 * RATE / hz).round() as usize);
        let n = blocks.len();
        assert!(n > 0, "the audio is shorter than 20 cycles of {hz} Hz");
        blocks.map(|b| magnitude(b, hz)).sum::<f64>() / n as f64
    }
}

/// Amplitude of the `hz` component over all of `mono`: one Goertzel magnitude.
pub fn magnitude(mono: &[f32], hz: f64) -> f64 {
    let w = std::f64::consts::TAU * hz / RATE;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, s) in mono.iter().enumerate() {
        re += f64::from(*s) * (w * i as f64).cos();
        im += f64::from(*s) * (w * i as f64).sin();
    }
    2.0 * (re * re + im * im).sqrt() / mono.len() as f64
}

pub fn write_tone(path: &std::path::Path, hz: f64, secs: f64) {
    let (pcm, channels, bits) = (1u16, 1u16, 16u16);
    let block = channels * bits / 8;
    let frames = (RATE * secs) as usize;
    let data: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f64::consts::TAU * hz * i as f64 / RATE).sin() * 0.5;
            ((s * 32767.0) as i16).to_le_bytes()
        })
        .collect();
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(pcm.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend((RATE as u32).to_le_bytes());
    b.extend((RATE as u32 * u32::from(block)).to_le_bytes());
    b.extend(block.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    std::fs::write(path, b).unwrap();
}

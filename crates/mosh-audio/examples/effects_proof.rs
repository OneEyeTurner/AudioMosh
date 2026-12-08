//! Renders test signals before and after each effect preset, through the same `Chain` the queue
//! playback thread runs, for the verify skill's effects charts. Writes 16-bit 48 kHz stereo WAVs:
//!
//! - `nightcore-{before,after}.wav`: 4 s of 440 Hz, then at 125 % speed.
//! - `slowed-{before,after}.wav`: 2 s of 440 Hz, then at 85 % with 40 % reverb and its tail.
//! - `bass-tones-{before,after}.wav`: 60 Hz and 1 kHz together, then with the +9 dB bass boost.
//! - `bass-noise-{before,after}.wav`: white noise, then with the bass boost, for its response.
//!
//! `cargo run -p mosh-audio --example effects_proof -- <dir>`

use std::f64::consts::TAU;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use mosh_audio::codec::FRAME_LEN;
use mosh_audio::effects::Chain;
use mosh_core::room::Effects;

const RATE: f64 = 48_000.0;

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).expect("usage: effects_proof <dir>"));
    std::fs::create_dir_all(&dir)?;
    let fx = |speed, bass_db, reverb| Effects {
        speed,
        pitch: None,
        bass_db,
        reverb,
    };
    let apart = |speed, pitch| Effects {
        speed,
        pitch: Some(pitch),
        ..Effects::NONE
    };
    // A tone with 10 ms fades, so its ends do not click across the spectrum.
    let tone = |hz: f64, secs: f64, amp: f64| -> Vec<f32> {
        let n = (RATE * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let fade = (i.min(n - i) as f64 / 480.0).min(1.0);
                let s = ((TAU * hz * i as f64 / RATE).sin() * amp * fade) as f32;
                [s, s]
            })
            .collect()
    };
    let mix =
        |a: Vec<f32>, b: Vec<f32>| -> Vec<f32> { a.iter().zip(&b).map(|(x, y)| x + y).collect() };

    let nightcore = tone(440.0, 4.0, 0.5);
    pair(&dir, "nightcore", &nightcore, fx(125, 0, 0))?;

    // No silence after the tone: the chain rings the reverb's tail out on its own.
    let slowed = tone(440.0, 2.0, 0.5);
    pair(&dir, "slowed", &slowed, fx(85, 0, 40))?;

    // The pitch and the speed apart: an octave up at the same speed, and faster at the same pitch.
    pair(&dir, "pitch", &tone(440.0, 2.0, 0.5), apart(100, 12))?;
    pair(&dir, "tempo", &tone(440.0, 4.0, 0.5), apart(125, 0))?;

    let tones = mix(tone(60.0, 3.0, 0.2), tone(1000.0, 3.0, 0.2));
    pair(&dir, "bass-tones", &tones, fx(100, 9, 0))?;

    // A fixed xorshift, so every run draws the same chart.
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let noise: Vec<f32> = (0..(RATE * 4.0) as usize)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let s = ((x >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) as f32 * 0.1;
            [s, s]
        })
        .collect();
    pair(&dir, "bass-noise", &noise, fx(100, 9, 0))
}

/// Writes `input` as `<name>-before.wav` and its run through `fx` as `<name>-after.wav`.
fn pair(dir: &Path, name: &str, input: &[f32], fx: Effects) -> std::io::Result<()> {
    write_wav(&dir.join(format!("{name}-before.wav")), input)?;
    let mut chain = Chain::new(fx);
    let mut pieces = input.chunks(2 * 1152);
    let mut read = |buf: &mut Vec<f32>| match pieces.next() {
        Some(p) => {
            buf.extend_from_slice(p);
            p.len()
        }
        None => 0,
    };
    let (mut out, mut frame) = (Vec::new(), vec![0.0; FRAME_LEN]);
    while chain.frame(&mut read, &mut frame) {
        out.extend_from_slice(&frame);
    }
    write_wav(&dir.join(format!("{name}-after.wav")), &out)
}

fn write_wav(path: &Path, samples: &[f32]) -> std::io::Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    let data = (samples.len() * 2) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&2u16.to_le_bytes())?;
    w.write_all(&48_000u32.to_le_bytes())?;
    w.write_all(&(48_000u32 * 4).to_le_bytes())?;
    w.write_all(&4u16.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())?;
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&v.to_le_bytes())?;
    }
    w.flush()
}

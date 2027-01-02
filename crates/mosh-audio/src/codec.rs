//! Opus encoder and decoder at the wire format: 48 kHz, stereo, 20 ms frames.

use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, MAX_OPUS_PAYLOAD, SAMPLE_RATE};
use opus::{Application, Bitrate, Channels};
use thiserror::Error;

/// Interleaved samples in one 20 ms frame.
pub const FRAME_LEN: usize = FRAME_SAMPLES * CHANNELS;
/// Packets a decoder that joins a stream must hear before it plays like one that heard them all. Opus codes a packet
/// against the ones before it, so [`OpusEncoder`] codes at least every third one alone.
pub const JOIN_PACKETS: usize = 3;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("opus: {0}")]
    Opus(#[from] opus::Error),
    #[error("expected {FRAME_LEN} interleaved samples, got {0}")]
    BadFrameLen(usize),
    #[error("packet decodes to {0} samples per channel, expected {FRAME_SAMPLES}")]
    BadPacketDuration(usize),
}

pub struct OpusEncoder {
    enc: opus::Encoder,
    /// How many packets in a row lean on the ones before them.
    leaning: usize,
}

impl OpusEncoder {
    pub fn new() -> Result<Self, CodecError> {
        let mut enc = opus::Encoder::new(SAMPLE_RATE, Channels::Stereo, Application::Audio)?;
        enc.set_bitrate(Bitrate::Bits(128_000))?;
        enc.set_inband_fec(true)?;
        enc.set_packet_loss_perc(5)?;
        Ok(Self { enc, leaning: 0 })
    }

    /// Encodes one interleaved frame into `out`, replacing its contents. The payload is at most `MAX_OPUS_PAYLOAD`.
    ///
    /// Music is coded alone all the time, which costs it next to nothing. A packet of a voice that is coded alone cannot
    /// carry the FEC of the one before it, so a voice gets only as many as a join needs.
    pub fn encode(&mut self, frame: &[f32], out: &mut Vec<u8>) -> Result<(), CodecError> {
        if frame.len() != FRAME_LEN {
            return Err(CodecError::BadFrameLen(frame.len()));
        }
        let alone = self.leaning + 1 >= JOIN_PACKETS;
        self.enc.set_prediction_disabled(alone)?;
        out.resize(MAX_OPUS_PAYLOAD, 0);
        match self.enc.encode_float(frame, out) {
            Ok(n) => {
                out.truncate(n);
                self.leaning = match out.first() {
                    // Configurations 16 and up are CELT alone, the mode for music (RFC 6716, 3.1).
                    Some(toc) if toc >> 3 >= 16 => JOIN_PACKETS,
                    _ if alone => 0,
                    _ => self.leaning + 1,
                };
                Ok(())
            }
            Err(e) => {
                out.clear();
                Err(e.into())
            }
        }
    }
}

pub struct OpusDecoder {
    dec: opus::Decoder,
}

impl OpusDecoder {
    pub fn new() -> Result<Self, CodecError> {
        Ok(Self {
            dec: opus::Decoder::new(SAMPLE_RATE, Channels::Stereo)?,
        })
    }

    fn run(
        &mut self,
        packet: &[u8],
        out: &mut [f32; FRAME_LEN],
        fec: bool,
    ) -> Result<(), CodecError> {
        match self.dec.decode_float(packet, out, fec)? {
            FRAME_SAMPLES => Ok(()),
            n => Err(CodecError::BadPacketDuration(n)),
        }
    }

    /// Decodes the packet for this frame.
    pub fn decode(&mut self, packet: &[u8], out: &mut [f32; FRAME_LEN]) -> Result<(), CodecError> {
        self.run(packet, out, false)
    }

    /// Recovers the frame *before* `next_packet` from its in-band FEC.
    /// Packets without FEC (common for CELT-mode music) fall back to concealment inside libopus.
    pub fn decode_fec(
        &mut self,
        next_packet: &[u8],
        out: &mut [f32; FRAME_LEN],
    ) -> Result<(), CodecError> {
        self.run(next_packet, out, true)
    }

    /// Synthesizes one frame for a lost packet.
    pub fn conceal(&mut self, out: &mut [f32; FRAME_LEN]) -> Result<(), CodecError> {
        self.run(&[], out, false)
    }

    /// Forgets every packet so far, for a stream that starts over with a new encoder.
    pub fn reset(&mut self) -> Result<(), CodecError> {
        Ok(self.dec.reset_state()?)
    }
}

/// Tone helpers shared by the crate's tests.
#[cfg(test)]
pub(crate) mod testutil {
    use std::f64::consts::TAU;

    /// `n` interleaved stereo frames of a sine, starting at frame `start`.
    pub fn sine_stereo(freq: f64, rate: f64, amp: f32, start: usize, n: usize) -> Vec<f32> {
        (start..start + n)
            .flat_map(|i| {
                let s = (amp as f64 * (TAU * freq * i as f64 / rate).sin()) as f32;
                [s, s]
            })
            .collect()
    }

    /// Hann-windowed Goertzel scan of `mono` over `lo..=hi` Hz. Returns (peak Hz, peak amplitude).
    pub fn peak(mono: &[f32], rate: f64, lo: f64, hi: f64) -> (f64, f64) {
        let n = mono.len() as f64;
        let w: Vec<f64> = (0..mono.len())
            .map(|i| 0.5 - 0.5 * (TAU * i as f64 / n).cos())
            .collect();
        let wsum: f64 = w.iter().sum();
        let mut best = (0.0, 0.0);
        let mut f = lo;
        while f <= hi {
            let (mut re, mut im) = (0.0, 0.0);
            let step = TAU * f / rate;
            for (i, (&x, &wi)) in mono.iter().zip(&w).enumerate() {
                let (s, c) = (step * i as f64).sin_cos();
                re += x as f64 * wi * c;
                im += x as f64 * wi * s;
            }
            let amp = 2.0 * (re * re + im * im).sqrt() / wsum;
            if amp > best.1 {
                best = (f, amp);
            }
            f += 0.1;
        }
        best
    }

    pub fn left(interleaved: &[f32]) -> Vec<f32> {
        interleaved.iter().step_by(2).copied().collect()
    }

    /// A 16-bit PCM WAV file of interleaved stereo samples.
    #[cfg(not(target_os = "linux"))]
    pub fn wav(rate: u32, stereo: &[f32]) -> Vec<u8> {
        const PCM: u16 = 1;
        const CHANNELS: u16 = 2;
        const BYTES_PER_FRAME: u16 = 4;
        const BITS: u16 = 16;
        let data_len = stereo.len() as u32 * 2;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(PCM.to_le_bytes());
        bytes.extend(CHANNELS.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * u32::from(BYTES_PER_FRAME)).to_le_bytes());
        bytes.extend(BYTES_PER_FRAME.to_le_bytes());
        bytes.extend(BITS.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for &sample in stereo {
            bytes.extend(((sample * 32_767.0) as i16).to_le_bytes());
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    #[test]
    fn sine_survives_roundtrip() {
        let (mut enc, mut dec) = (OpusEncoder::new().unwrap(), OpusDecoder::new().unwrap());
        let (mut payload, mut pcm) = (Vec::new(), [0.0; FRAME_LEN]);
        let mut decoded = Vec::new();
        for k in 0..100 {
            let frame = sine_stereo(440.0, 48_000.0, 0.5, k * FRAME_SAMPLES, FRAME_SAMPLES);
            enc.encode(&frame, &mut payload).unwrap();
            assert!(!payload.is_empty() && payload.len() <= MAX_OPUS_PAYLOAD);
            dec.decode(&payload, &mut pcm).unwrap();
            decoded.extend_from_slice(&pcm);
        }
        // Skip the codec's startup frames.
        let (freq, amp) = peak(&left(&decoded[20 * FRAME_LEN..]), 48_000.0, 435.0, 445.0);
        let db = 20.0 * (amp / 0.5).log10();
        assert!((freq - 440.0).abs() <= 1.0, "freq {freq}");
        assert!(db.abs() <= 1.0, "level off by {db} dB");
    }

    #[test]
    fn fec_and_conceal_always_produce_a_frame() {
        let (mut enc, mut dec) = (OpusEncoder::new().unwrap(), OpusDecoder::new().unwrap());
        let (mut payload, mut pcm) = (Vec::new(), [0.0; FRAME_LEN]);
        for k in 0..5 {
            let frame = sine_stereo(440.0, 48_000.0, 0.5, k * FRAME_SAMPLES, FRAME_SAMPLES);
            enc.encode(&frame, &mut payload).unwrap();
            dec.decode(&payload, &mut pcm).unwrap();
        }
        dec.conceal(&mut pcm).unwrap();
        dec.decode_fec(&payload, &mut pcm).unwrap();
    }

    #[test]
    fn rejects_bad_input() {
        let (mut enc, mut dec) = (OpusEncoder::new().unwrap(), OpusDecoder::new().unwrap());
        assert!(enc.encode(&[0.0; 10], &mut Vec::new()).is_err());
        assert!(dec.decode(&[0xff; 7], &mut [0.0; FRAME_LEN]).is_err());
    }

    /// `cargo test --release -p mosh-audio -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn perf_encode_plus_decode_per_frame() {
        let (mut enc, mut dec) = (OpusEncoder::new().unwrap(), OpusDecoder::new().unwrap());
        let (mut payload, mut pcm) = (Vec::new(), [0.0; FRAME_LEN]);
        let frames: Vec<Vec<f32>> = (0..1000)
            .map(|k| sine_stereo(440.0, 48_000.0, 0.5, k * FRAME_SAMPLES, FRAME_SAMPLES))
            .collect();
        let t = std::time::Instant::now();
        for f in &frames {
            enc.encode(f, &mut payload).unwrap();
            dec.decode(&payload, &mut pcm).unwrap();
        }
        let mean = t.elapsed() / 1000;
        println!("encode + decode: {mean:?} per frame");
        assert!(mean < std::time::Duration::from_millis(1), "{mean:?}");
    }
}

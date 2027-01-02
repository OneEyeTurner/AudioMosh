//! Send pipeline: 48 kHz stereo samples in, 20 ms Opus frames out.

use crate::codec::{FRAME_LEN, OpusEncoder};

pub struct Sender {
    enc: OpusEncoder,
    seq: u32,
    pending: Vec<f32>,
    payload: Vec<u8>,
}

impl Sender {
    pub fn new(start_seq: u32) -> Self {
        Self {
            enc: OpusEncoder::new().expect("opus encoder with fixed valid settings"),
            seq: start_seq,
            pending: Vec::with_capacity(2 * FRAME_LEN),
            payload: Vec::new(),
        }
    }

    /// Emits one frame of silence that a listener who joins at it is soon in step with: see
    /// [`OpusEncoder::encode_silence`]. It follows a whole number of frames.
    pub fn push_silence(&mut self, mut emit: impl FnMut(u32, &[u8])) {
        debug_assert!(self.pending.is_empty(), "silence in the middle of a frame");
        let seq = self.seq;
        self.seq = seq.wrapping_add(1);
        if self.enc.encode_silence(&mut self.payload).is_ok() {
            emit(seq, &self.payload);
        }
    }

    /// Buffers interleaved 48 kHz stereo samples and calls `emit(seq, payload)` for each full frame.
    pub fn push(&mut self, samples: &[f32], mut emit: impl FnMut(u32, &[u8])) {
        self.pending.extend_from_slice(samples);
        let mut used = 0;
        while self.pending.len() - used >= FRAME_LEN {
            let frame = &self.pending[used..used + FRAME_LEN];
            used += FRAME_LEN;
            let seq = self.seq;
            self.seq = seq.wrapping_add(1);
            // The frame length is fixed, so a failure is a libopus fault. Skip the seq and let the receiver conceal it.
            if self.enc.encode(frame, &mut self.payload).is_ok() {
                emit(seq, &self.payload);
            }
        }
        self.pending.drain(..used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::wire::MAX_OPUS_PAYLOAD;

    #[test]
    fn emits_one_packet_per_frame_with_wrapping_seq() {
        let mut s = Sender::new(u32::MAX);
        let mut got = Vec::new();
        // 2.5 frames, then 0.5 frame more in odd-sized pieces.
        for n in [1000, 2840, 1001, 999] {
            s.push(&vec![0.1; n], |seq, p| got.push((seq, p.len())));
        }
        let seqs: Vec<u32> = got.iter().map(|g| g.0).collect();
        assert_eq!(seqs, [u32::MAX, 0, 1]);
        assert!(got.iter().all(|g| g.1 > 0 && g.1 <= MAX_OPUS_PAYLOAD));
    }
}

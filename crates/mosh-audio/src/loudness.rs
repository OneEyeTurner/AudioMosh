//! How loud a track is, and the one gain that brings it to the target. Integrated loudness by
//! ITU-R BS.1770-5 over 48 kHz interleaved stereo: K-weighting, the two channels' mean squares
//! summed in 400 ms blocks that overlap by 75 %, the absolute gate at -70 LUFS and the relative
//! gate 10 LU below the mean of what passes it. Pure: no I/O, no threads, no clock.

use crate::effects::CEILING;

/// Where a levelled track sits: the ReplayGain 2 reference level. It is low enough that a track
/// whose peaks stand up to 17 dB over its loudness reaches it before the ceiling stops the raise.
pub const TARGET_LUFS: f64 = -18.0;

/// How far over what plays the stage bars and the beat detector read a queued track, in dB. They
/// read levels on a fixed scale, and levelling turns a track down by up to 12 dB, for a master at
/// -6 LUFS. 6 dB is the middle of that loss, so a track that was turned down stands within 6 dB of
/// where it stood unlevelled: 0.15 of a bar's height. Measured on seven files from -8 to -35 LUFS,
/// levelled: with 6 dB no file loses more than one beat it showed unlevelled, and the bass bar is
/// at full height under 4 % of the time. With none, a passage 16 dB down loses 8 of its 21 beats.
/// From 10 dB the bass bar is at full height so often that beats go unseen again: a quiet
/// recording loses 48 of 420.
pub const METER_MAKEUP_DB: f32 = 6.0;

/// A block is 400 ms, and a new one starts every 100 ms.
const STEP: usize = 4_800;
const STEPS_PER_BLOCK: usize = 4;
const ABSOLUTE_GATE_LUFS: f64 = -70.0;
const RELATIVE_GATE_LU: f64 = -10.0;
const OFFSET: f64 = -0.691;

/// One biquad, in transposed direct form II.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    const fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The head-shelf and the high-pass of the K-weighting, from the standard's 48 kHz tables.
#[derive(Clone, Copy)]
struct KWeight([Biquad; 2]);

impl KWeight {
    const fn new() -> Self {
        Self([
            Biquad::new(
                [1.53512485958697, -2.69169618940638, 1.19839281085285],
                [-1.69065929318241, 0.73248077421585],
            ),
            Biquad::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
        ])
    }

    fn run(&mut self, x: f32) -> f64 {
        let [shelf, high_pass] = &mut self.0;
        high_pass.run(shelf.run(f64::from(x)))
    }
}

/// What a track measured: its integrated loudness and its sample peak.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// `None` when nothing passed the absolute gate: silence, or less than one block.
    pub lufs: Option<f64>,
    /// The largest absolute sample.
    pub peak: f32,
    /// False when only the start of the track was measured, so later peaks are unknown.
    pub whole: bool,
}

impl Loudness {
    /// The one gain that brings the track to [`TARGET_LUFS`]. A raise stops where the peak meets
    /// the effects ceiling, so a quiet track is lifted as far as its peaks allow and nothing
    /// clips. Silence plays as it is. A track measured in part is only turned down.
    pub fn gain(&self) -> f32 {
        let Some(lufs) = self.lufs else { return 1.0 };
        let want = 10f64.powf((TARGET_LUFS - lufs) / 20.0) as f32;
        let capped = if want > 1.0 {
            want.min(CEILING / self.peak).max(1.0)
        } else {
            want
        };
        if self.whole { capped } else { capped.min(1.0) }
    }
}

/// Takes interleaved 48 kHz stereo in chunks of any size. It keeps one energy per block, not the
/// samples, so an hour of audio is a few hundred kilobytes.
pub struct Meter {
    filters: [KWeight; 2],
    /// The left sample of a frame whose right sample has not come yet.
    left: Option<f32>,
    peak: f32,
    /// Filtered energy of the step in progress, and its frames.
    step: f64,
    frames: usize,
    /// The energies of the last steps of a block.
    recent: [f64; STEPS_PER_BLOCK],
    steps: usize,
    /// The two channels' mean squares, summed, of each full block.
    blocks: Vec<f64>,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Self {
        Self {
            filters: [KWeight::new(); 2],
            left: None,
            peak: 0.0,
            step: 0.0,
            frames: 0,
            recent: [0.0; STEPS_PER_BLOCK],
            steps: 0,
            blocks: Vec::new(),
        }
    }

    pub fn push(&mut self, stereo: &[f32]) {
        for &s in stereo {
            self.peak = self.peak.max(s.abs());
            match self.left.take() {
                None => self.left = Some(s),
                Some(l) => self.frame(l, s),
            }
        }
    }

    fn frame(&mut self, l: f32, r: f32) {
        let [fl, fr] = &mut self.filters;
        let (l, r) = (fl.run(l), fr.run(r));
        self.step += l * l + r * r;
        self.frames += 1;
        if self.frames == STEP {
            self.recent[self.steps % STEPS_PER_BLOCK] = self.step;
            self.steps += 1;
            self.step = 0.0;
            self.frames = 0;
            if self.steps >= STEPS_PER_BLOCK {
                let sum: f64 = self.recent.iter().sum();
                self.blocks.push(sum / (STEP * STEPS_PER_BLOCK) as f64);
            }
        }
    }

    /// The measure of everything pushed. `whole` says whether that was the whole track.
    pub fn finish(self, whole: bool) -> Loudness {
        Loudness {
            lufs: integrated(&self.blocks),
            peak: self.peak,
            whole,
        }
    }
}

fn lufs(mean_square: f64) -> f64 {
    OFFSET + 10.0 * mean_square.log10()
}

fn mean(blocks: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = blocks.fold((0.0, 0usize), |(s, n), e| (s + e, n + 1));
    (n > 0).then_some(sum / n as f64)
}

fn integrated(blocks: &[f64]) -> Option<f64> {
    let loud = |&&e: &&f64| lufs(e) > ABSOLUTE_GATE_LUFS;
    let relative = lufs(mean(blocks.iter().filter(loud).copied())?) + RELATIVE_GATE_LU;
    let kept = |&&e: &&f64| lufs(e) > ABSOLUTE_GATE_LUFS && lufs(e) > relative;
    mean(blocks.iter().filter(kept).copied()).map(lufs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine(hz: f64, db: f64, secs: f64, both: bool) -> Vec<f32> {
        let amp = 10f64.powf(db / 20.0);
        let n = (48_000.0 * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let x = (amp * (TAU * hz * i as f64 / 48_000.0).sin()) as f32;
                [x, if both { x } else { 0.0 }]
            })
            .collect()
    }

    fn measure(x: &[f32]) -> Loudness {
        let mut m = Meter::new();
        m.push(x);
        m.finish(true)
    }

    #[test]
    fn a_full_scale_1_khz_sine_in_one_channel_reads_minus_3_01_lufs() {
        // BS.1770 defines this level: 0 dBFS at 997 Hz in one channel is -3.01 LUFS.
        let l = measure(&sine(997.0, 0.0, 10.0, false)).lufs.unwrap();
        assert!((l + 3.01).abs() < 0.05, "{l}");
    }

    #[test]
    fn the_same_sine_in_both_channels_reads_3_db_louder() {
        let l = measure(&sine(1000.0, -20.0, 10.0, true)).lufs.unwrap();
        assert!((l + 20.0).abs() < 0.1, "{l}");
    }

    #[test]
    fn chunk_sizes_do_not_change_the_reading() {
        let x = sine(440.0, -18.0, 5.0, true);
        let whole = measure(&x);
        let mut m = Meter::new();
        for c in x.chunks(1_001) {
            m.push(c);
        }
        assert_eq!(m.finish(true), whole);
    }

    #[test]
    fn silence_and_a_blip_shorter_than_a_block_measure_as_no_loudness() {
        assert_eq!(measure(&vec![0.0; 96_000]).lufs, None);
        assert_eq!(measure(&sine(1000.0, -6.0, 0.3, true)).lufs, None);
        assert_eq!(measure(&vec![0.0; 96_000]).gain(), 1.0);
    }

    #[test]
    fn a_quiet_passage_under_the_relative_gate_does_not_pull_the_reading_down() {
        let mut x = sine(1000.0, -20.0, 10.0, true);
        let alone = measure(&x).lufs.unwrap();
        x.extend(sine(1000.0, -50.0, 10.0, true));
        let l = measure(&x).lufs.unwrap();
        // The blocks that straddle the change are not gated out, so a little leaks in.
        assert!((l - alone).abs() < 0.1, "{l} vs {alone}");
    }

    #[test]
    fn a_loud_track_is_turned_down_to_the_target() {
        let m = measure(&sine(1000.0, -6.0, 5.0, true));
        let after = m.lufs.unwrap() + 20.0 * f64::from(m.gain()).log10();
        assert!((after - TARGET_LUFS).abs() < 0.01, "{after}");
    }

    #[test]
    fn a_quiet_track_is_raised_only_as_far_as_its_peaks_allow() {
        let m = measure(&sine(1000.0, -40.0, 5.0, true));
        let raise = 10f64.powf((TARGET_LUFS + 40.0) / 20.0);
        assert!((f64::from(m.gain()) - raise).abs() < 0.1);
        // Peaky and quiet: the peak stops the raise before the target.
        let peaky = Loudness {
            lufs: Some(-40.0),
            peak: 0.5,
            whole: true,
        };
        assert!((peaky.peak * peaky.gain() - CEILING).abs() < 1e-6);
        // A track whose peak is already over the ceiling is never raised.
        let hot = Loudness {
            lufs: Some(-30.0),
            peak: 0.95,
            whole: true,
        };
        assert_eq!(hot.gain(), 1.0);
    }

    #[test]
    fn a_track_measured_in_part_is_only_turned_down() {
        let quiet = Loudness {
            lufs: Some(-30.0),
            peak: 0.1,
            whole: false,
        };
        assert_eq!(quiet.gain(), 1.0);
        let loud = Loudness {
            lufs: Some(-8.0),
            ..quiet
        };
        assert!(loud.gain() < 0.5);
    }

    #[test]
    #[ignore = "needs ffmpeg"]
    fn it_agrees_with_ffmpegs_ebur128_within_0_2_lu() {
        let dir = std::env::temp_dir().join(format!("mosh-lufs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, src) in [
            ("sine", "sine=f=1000:d=20"),
            ("pink", "anoisesrc=c=pink:r=48000:d=20:a=0.3"),
            (
                "mixed",
                "anoisesrc=c=pink:r=48000:d=20:a=0.1,aeval=val(0)+0.2*sin(2*PI*220*t)*(0.6+0.4*sin(2*PI*3*t))|val(0)",
            ),
        ] {
            let path = dir.join(format!("{name}.raw"));
            let ok = std::process::Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-f", "lavfi", "-i", src])
                .args(["-ac", "2", "-ar", "48000", "-f", "f32le"])
                .arg(&path)
                .status()
                .expect("ffmpeg")
                .success();
            assert!(ok, "{name}");
            let out = std::process::Command::new("ffmpeg")
                .args(["-nostats", "-f", "f32le", "-ar", "48000", "-ac", "2", "-i"])
                .arg(&path)
                .args(["-filter_complex", "ebur128", "-f", "null", "-"])
                .output()
                .expect("ffmpeg");
            let text = String::from_utf8_lossy(&out.stderr);
            let theirs: f64 = text
                .rsplit("I:")
                .next()
                .and_then(|t| t.split_whitespace().next())
                .and_then(|t| t.parse().ok())
                .expect("ffmpeg prints I:");
            let samples: Vec<f32> = std::fs::read(&path)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            let ours = measure(&samples).lufs.unwrap();
            assert!(
                (ours - theirs).abs() < 0.2,
                "{name}: ours {ours}, ffmpeg {theirs}"
            );
        }
    }
}

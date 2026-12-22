//! Gain ramp and peak limiter, mirrored from `mosh-audio`, where both are private.

use mosh_core::wire::SAMPLE_RATE;

/// `GAIN_RAMP_MS` in `crates/mosh-audio/src/receive.rs`.
pub const GAIN_RAMP_MS: u32 = 20;
/// `MIX_CEILING` in `crates/mosh-audio/src/receive.rs`.
pub const MIX_CEILING: f32 = 1.0;
/// `HOLD_BASS_HZ` in `crates/mosh-audio/src/effects.rs`.
const HOLD_BASS_HZ: u32 = 40;
/// The release time of `Limiter` in `crates/mosh-audio/src/effects.rs`.
const RELEASE_S: f32 = 0.1;
const RAMP_FRAMES: u32 = SAMPLE_RATE * GAIN_RAMP_MS / 1000;

/// `GainRamp` in `crates/mosh-audio/src/receive.rs`.
#[derive(Debug, Clone, Copy)]
pub struct GainRamp {
    now: f32,
    to: f32,
    step: f32,
    frames_left: u32,
}

impl GainRamp {
    pub fn at(gain: f32) -> Self {
        Self {
            now: gain,
            to: gain,
            step: 0.0,
            frames_left: 0,
        }
    }

    pub fn set(&mut self, gain: f32) {
        self.to = gain;
        self.step = (gain - self.now) / RAMP_FRAMES as f32;
        self.frames_left = RAMP_FRAMES;
    }

    pub fn jump(&mut self, gain: f32) {
        *self = Self::at(gain);
    }

    pub fn silent(&self) -> bool {
        self.frames_left == 0 && self.to == 0.0
    }

    pub fn next(&mut self) -> f32 {
        let g = self.now;
        if self.frames_left > 0 {
            self.frames_left -= 1;
            self.now = if self.frames_left == 0 {
                self.to
            } else {
                self.now + self.step
            };
        }
        g
    }
}

/// `Limiter` in `crates/mosh-audio/src/effects.rs`: stereo-linked, instant attack, a hold, then a release.
#[derive(Debug, Clone, Copy)]
pub struct Limiter {
    env: f32,
    hold: u32,
    release: f32,
}

impl Limiter {
    pub fn new() -> Self {
        Self {
            env: 0.0,
            hold: 0,
            release: (-1.0 / (RELEASE_S * SAMPLE_RATE as f32)).exp(),
        }
    }

    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs());
        if peak >= self.env {
            (self.env, self.hold) = (peak, SAMPLE_RATE / HOLD_BASS_HZ);
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.env = (self.env * self.release).max(peak);
        }
        let c = MIX_CEILING;
        if self.env <= c {
            (l, r)
        } else {
            let g = c / self.env;
            ((l * g).clamp(-c, c), (r * g).clamp(-c, c))
        }
    }
}

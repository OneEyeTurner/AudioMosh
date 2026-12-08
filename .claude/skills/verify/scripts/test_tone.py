#!/usr/bin/env python3
"""Tests for tone.py: run `python3 -I test_tone.py`. Needs numpy, as tone.py does.

Each test writes a WAV the way `Output::Wav` would and runs tone.py on it, so the WAV reader, the
frequency estimate and the tolerance are all in the loop.
"""
import os
import struct
import subprocess
import sys
import tempfile
import unittest

import numpy as np

TONE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tone.py")
RATE = 48000
SECONDS = 10.5
AMP = 0.5


def write_wav(path, x, rate, float32=True):
    """Writes mono samples `x` as a stereo WAV that claims `rate`."""
    st = np.repeat(np.asarray(x, dtype=np.float64), 2)
    if float32:
        tag, bits, pcm = 3, 32, st.astype("<f4").tobytes()
    else:
        tag, bits, pcm = 1, 16, (np.clip(st, -1, 1) * 32767).astype("<i2").tobytes()
    block = 2 * bits // 8
    fmt = struct.pack("<HHIIHH", tag, 2, rate, rate * block, block, bits)
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt + b"data" + struct.pack("<I", len(pcm)) + pcm
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", len(body)) + body)


def tone(hz, rate=RATE, seconds=SECONDS, ratio=None):
    """A sine at `hz` sampled at `rate`. `ratio(t)` scales the frequency over time, as drift correction does."""
    t = np.arange(int(rate * seconds)) / rate
    f = hz * (ratio(t) if ratio else np.ones_like(t))
    return AMP * np.sin(2 * np.pi * np.cumsum(f) / rate)


class ToneCheck(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.dir.cleanup()

    def run_tone(self, x, want, rate=RATE, float32=True):
        path = os.path.join(self.dir.name, "t.wav")
        write_wav(path, x, rate, float32)
        r = subprocess.run([sys.executable, "-I", TONE, path, str(want)], capture_output=True, text=True)
        return r.returncode, r.stdout.strip()

    def assert_pass(self, x, want, **kw):
        rc, out = self.run_tone(x, want, **kw)
        self.assertEqual(rc, 0, out)

    def assert_fail(self, x, want, **kw):
        rc, out = self.run_tone(x, want, **kw)
        self.assertEqual(rc, 1, out)

    def test_exact_tone_passes_in_both_formats(self):
        self.assert_pass(tone(440), 440)
        self.assert_pass(tone(440), 440, float32=False)

    def test_drift_correction_at_its_limit_passes(self):
        # DriftController clamps the resample ratio to 1 +- 0.005 for as long as the fill is off.
        for r in (0.995, 1.005):
            for hz in (440, 523, 660):
                self.assert_pass(tone(hz, ratio=lambda t, r=r: np.full_like(t, r)), hz)

    def test_drift_correction_that_eases_off_passes(self):
        # A fill 20 ms short at the start: clamped for 4 s, then steered back, as in the run that read 438.99 Hz.
        self.assert_pass(tone(440, ratio=lambda t: 1 - 0.005 * np.clip(1 - (t - 4) / 4, 0, 1)), 440)

    def test_the_flaky_run_passes(self):
        self.assert_pass(tone(438.99), 440)

    def test_wrong_sample_rate_fails(self):
        # 44.1 kHz audio written as 48 kHz moves 440 Hz to 479 Hz, and the reverse to 404 Hz.
        self.assert_fail(tone(440, rate=44100), 440, rate=48000)
        self.assert_fail(tone(440, rate=48000), 440, rate=44100)

    def test_just_past_the_tolerance_fails(self):
        self.assert_fail(tone(440 * 1.0065), 440)
        self.assert_fail(tone(440 * 0.9935), 440)

    def test_silence_and_a_tone_that_stops_fail(self):
        self.assert_fail(np.zeros(int(RATE * SECONDS)), 440)
        x = tone(440)
        x[RATE * 4 :] = 0
        self.assert_fail(x, 440)


if __name__ == "__main__":
    unittest.main()

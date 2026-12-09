#!/usr/bin/env python3
"""Tests for beat.py's hush: run `python3 -I test_beat.py`. Needs numpy.

Journey G plays the hushed beat so that two aliens hear a quiet part and a loud one, and journey T
plays the plain beat. The plain beat must not change, the hush must be deep enough for the engine's
ear, and it must put no click in the band levels, which the ear would count as an onset.
"""
import hashlib
import os
import subprocess
import sys
import tempfile
import unittest

import numpy as np

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import beat  # noqa: E402
from tone import read_wav  # noqa: E402

BEAT_PY = os.path.join(HERE, "beat.py")
HUSH = (118, 158)
SILENT = 0.05  # a reading below this is silence to the engine's ear: it counts no time
FRAME = 100  # frames a second
# sha256 of the WAV that `beat.py make` wrote before --hush existed.
PLAIN_SHA256 = "f6584b662a257f1c2a88962e1d6d1d46c208f36b8e235255fed13a0f05bcc8e4"


def mean_level(levels, a, b):
    """The mean over the seven bands and the frames of seconds a to b."""
    return float(levels[round(a * FRAME) : round(b * FRAME)].mean())


def make(path, *args):
    return subprocess.run([sys.executable, "-I", BEAT_PY, "make", path, *args], capture_output=True)


class Hush(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.plain = beat.render()
        cls.hushed = beat.render(HUSH)
        cls.levels = beat.input_levels(cls.hushed, beat.RATE)

    def test_the_plain_beat_is_byte_for_byte_what_it_was(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "beat.wav")
            self.assertEqual(make(path).returncode, 0)
            with open(path, "rb") as f:
                self.assertEqual(hashlib.sha256(f.read()).hexdigest(), PLAIN_SHA256)

    def test_the_hushed_beat_is_as_long_as_the_plain_one(self):
        self.assertEqual(len(self.hushed), len(self.plain))
        self.assertEqual(len(self.hushed), beat.SECONDS * beat.RATE)

    def test_the_hushed_span_is_a_quarter_down_on_the_scale_from_before_and_from_after(self):
        before = mean_level(self.levels, 78, 118)
        hushed = mean_level(self.levels, 120, 156)
        after = mean_level(self.levels, 160, 178)
        self.assertGreaterEqual(before - hushed, 0.25, f"before {before:.3f}, hushed {hushed:.3f}")
        self.assertGreaterEqual(after - hushed, 0.25, f"after {after:.3f}, hushed {hushed:.3f}")

    def test_the_hushed_span_still_counts_as_sound_to_the_ear(self):
        # Silence counts no time, so a hush the ear read as silence could never hold.
        span = self.levels.mean(axis=1)[round(120 * FRAME) : round(156 * FRAME)]
        self.assertGreaterEqual(float((span >= SILENT).mean()), 0.7)
        self.assertGreaterEqual(float(np.median(span[span >= SILENT])), 0.1)

    def test_the_bars_bands_keep_the_beats_shape_before_the_hush(self):
        # Bass 0, mid 3 and treble 6 follow the pattern as before, which G still checks, and the
        # bed leaves the lowest band alone, which counts the onsets.
        plain = beat.input_levels(self.plain[: 100 * beat.RATE], beat.RATE)
        hushed = self.levels[: len(plain)]
        for band in (0, 3, 6):
            r = np.corrcoef(plain[:, band], hushed[:, band])[0, 1]
            self.assertGreaterEqual(r, 0.995, f"band {band}")
            self.assertLessEqual(float(np.abs(plain[:, band] - hushed[:, band]).max()), 0.05, f"band {band}")

    def test_the_rests_still_fall_to_the_floor_in_every_band(self):
        # The 2 s rest at 8 to 10 s: every band at 0 from 0.3 s after it starts.
        self.assertEqual(float(self.levels[round(8.3 * FRAME) : round(9.9 * FRAME)].max()), 0.0)

    def test_the_hush_puts_no_click_in_any_band(self):
        # Around each edge the bands move no faster than the plain beat's own hits do, and a
        # click would be a spike in one frame.
        plain = beat.input_levels(self.plain, beat.RATE)
        for edge in HUSH:
            a, b = round((edge - 0.5) * FRAME), round((edge + 0.6) * FRAME)
            step = float(np.abs(np.diff(self.levels[a:b], axis=0)).max())
            ref = float(np.abs(np.diff(plain[a:b], axis=0)).max())
            self.assertLessEqual(step, max(0.2, 1.5 * ref), f"at {edge} s")

    def test_the_gain_is_one_outside_the_span_and_its_fades(self):
        fade = round(beat.HUSH_FADE_S * beat.RATE)
        gain = beat.hush_gain(len(self.hushed), HUSH)
        edge = np.zeros(len(gain), bool)
        edge[round(HUSH[0] * beat.RATE) - fade : round(HUSH[1] * beat.RATE) + fade] = True
        self.assertTrue(np.all(gain[~edge] == 1.0))
        self.assertTrue(np.all(gain[edge] < 1.0 + 1e-12))
        self.assertGreaterEqual(beat.HUSH_FADE_S, 0.05)

    def test_the_command_line_writes_the_hush_and_refuses_a_bad_span(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "hushed.wav")
            self.assertEqual(make(path, "--hush", "118:158").returncode, 0)
            x, rate = read_wav(path)
            self.assertEqual((rate, len(x)), (beat.RATE, beat.SECONDS * beat.RATE))
            for bad in ("158:118", "0:5", "100:180", "x", "118-158"):
                self.assertEqual(make(path, "--hush", bad).returncode, 2, bad)


if __name__ == "__main__":
    unittest.main()

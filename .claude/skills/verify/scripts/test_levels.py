#!/usr/bin/env python3
"""Tests for levels.py: run `python3 -I test_levels.py`. Needs numpy and ImageMagick's `convert`.

Each test turns E's fixture into recordings the way the journey makes them, a delay and the app's
volume steps applied, and runs levels.py on them, so the WAV reader, the step finding and the
verdicts are all in the loop.
"""
import os
import subprocess
import sys
import tempfile
import unittest

import numpy as np

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from tone import read_wav  # noqa: E402
from test_tone import write_wav  # noqa: E402
from levels import SECS  # noqa: E402

LEVELS = os.path.join(HERE, "levels.py")
RATE = 48000
STEP = 3 * RATE
EDGES = np.cumsum([0] + [int(s * RATE) for s in SECS])


def recording(tone, gains, delay_s):
    """`tone` with each step scaled by its gain, after `delay_s` of silence."""
    x = tone.copy()
    for k, g in enumerate(gains):
        x[EDGES[k] : EDGES[k + 1]] *= g
    return np.concatenate([np.zeros(int(delay_s * RATE)), x])


class Levels(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        d = self.dir.name
        subprocess.run([sys.executable, "-I", LEVELS, "fixture", os.path.join(d, "tone.wav")], check=True)
        self.tone, rate = read_wav(os.path.join(d, "tone.wav"))
        self.assertEqual(rate, RATE)

    def tearDown(self):
        self.dir.cleanup()

    def run_levels(self, friend, app):
        d = self.dir.name
        for name, x in (("friend.wav", friend), ("app.wav", app)):
            write_wav(os.path.join(d, name), x, RATE)
        r = subprocess.run(
            [sys.executable, "-I", LEVELS, *(os.path.join(d, f) for f in ("friend.wav", "app.wav", "chart.png"))],
            capture_output=True,
            text=True,
        )
        self.assertTrue(os.path.getsize(os.path.join(d, "chart.png")) > 0)
        return r.returncode, r.stdout

    def test_a_friend_at_full_level_passes(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1, 1, 1, 0, 1], 1.3), app)
        self.assertEqual(rc, 0, out)
        self.assertIn("step=0.1 hz=660 friend=-6.02 app=-26.02", out)
        self.assertIn("step=muted hz=770 friend=silent app=silent", out)
        self.assertIn("held=1 silent=1 followed=1", out)

    def test_a_friend_who_hears_the_app_volume_fails(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1, 0.5, 0.1, 0, 1], 1.3), app)
        self.assertEqual(rc, 1, out)
        self.assertIn("held=0 silent=1 followed=1", out)

    def test_a_leaked_mute_fails(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1, 1, 1, 0.01, 1], 1.3), app)
        self.assertEqual(rc, 1, out)
        self.assertIn("held=1 silent=0 followed=1", out)

    def test_a_volume_that_never_changed_proves_nothing(self):
        flat = recording(self.tone, [1, 1, 1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1, 1, 1, 0, 1], 1.3), flat)
        self.assertEqual(rc, 1, out)
        self.assertIn("held=1 silent=1 followed=0", out)

    def test_a_friend_off_by_the_same_amount_at_every_step_fails(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1.5, 1.5, 1.5, 0, 1.5], 1.3), app)
        self.assertEqual(rc, 1, out)
        self.assertIn("step=1.0 hz=440 friend=-2.50 app=-6.02", out)
        self.assertIn("held=0 silent=1 followed=1", out)

    def test_a_stray_window_does_not_stretch_a_step(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        # 0.1 s of the first step's 440 Hz, at the 0.1 step's level, in the middle of that step.
        at = int(0.2 * RATE) + EDGES[2] + int(1.5 * RATE)
        n = int(0.1 * RATE)
        app[at : at + n] = 0.05 * np.sin(2 * np.pi * 440 * np.arange(n) / RATE)
        rc, out = self.run_levels(recording(self.tone, [1, 1, 1, 0, 1], 1.3), app)
        self.assertEqual(rc, 0, out)
        self.assertIn("step=1.0 hz=440 friend=-6.02 app=-6.02", out)

    def test_a_missing_step_fails(self):
        app = recording(self.tone, [1, 0.5, 0.1, 0, 1], 0.2)
        rc, out = self.run_levels(recording(self.tone, [1, 1, 1, 0, 1], 0.0)[: 2 * STEP], app)
        self.assertEqual(rc, 1, out)
        self.assertIn("step=0.1 hz=660 friend=missing", out)


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Tests for levels.py: run `python3 -I test_levels.py`. Needs numpy and ImageMagick's `convert`.

Each test turns E's fixture into recordings the way the journey makes them, a delay and the app's
volume steps applied, and runs levels.py on them, so the WAV reader, the step finding and the
verdicts are all in the loop.
"""
import contextlib
import io
import os
import re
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
import beat  # noqa: E402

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


class Beat(unittest.TestCase):
    """beat.py's verdict is about the bars. The chart is a picture of it and never changes it."""

    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.TemporaryDirectory()
        cls.wav = os.path.join(cls.dir.name, "beat.wav")
        beat.make(cls.wav)
        x, rate = read_wav(cls.wav)
        cls.levels = np.maximum(beat.input_levels(x, rate), beat.REST)

    @classmethod
    def tearDownClass(cls):
        cls.dir.cleanup()

    def log(self, bars):
        """An app log of `bars`, one row of seven heights every 10 ms, as beat.js reports them."""
        rows = [f"{10 * i}:" + ",".join(f"{v:.3f}" for v in row) for i, row in enumerate(bars)]
        path = os.path.join(self.dir.name, "app.log")
        with open(path, "w") as f:
            for i in range(0, len(rows), 25):
                f.write("E2E BEATS " + ";".join(rows[i : i + 25]) + "\n")
        return path

    def check(self, bars, chart):
        real, beat.chart = beat.chart, chart
        out, err = io.StringIO(), io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                rc = beat.check(self.wav, self.log(bars), os.path.join(self.dir.name, "chart.png"))
        finally:
            beat.chart = real
        return rc, out.getvalue(), err.getvalue()

    def following(self):
        return self.levels[300:1500]

    def test_bars_that_follow_the_beat_pass_whatever_the_chart_does(self):
        def boom(*_):
            raise RuntimeError("no usable font")

        for chart in (boom, lambda *_: (_ for _ in ()).throw(ImportError("matplotlib")), lambda *_: (_ for _ in ()).throw(MemoryError())):
            rc, out, err = self.check(self.following(), chart)
            self.assertEqual(rc, 0, out + err)
            self.assertIn("chart=skipped", out)
        self.assertIn("the verdict is unchanged", self.check(self.following(), boom)[2], "a failing chart says so on stderr")

    def test_bars_that_ignore_the_beat_fail_whatever_the_chart_does(self):
        rng = np.random.default_rng(3)
        rc, out, _ = self.check(rng.random((1200, 7)), lambda *_: None)
        self.assertEqual(rc, 1, out)

    def test_the_beat_outlasts_the_host_that_plays_it(self):
        with open(os.path.join(HERE, "verify.sh")) as f:
            text = f.read()
        host = re.search(r"host --name h --mode queue --queue \"\$beat\".*--duration (\d+)", text)
        self.assertIsNotNone(host)
        self.assertGreater(beat.SECONDS, int(host.group(1)))
        self.assertGreater(int(host.group(1)), 60, "the journey now runs the styles too")


if __name__ == "__main__":
    unittest.main()

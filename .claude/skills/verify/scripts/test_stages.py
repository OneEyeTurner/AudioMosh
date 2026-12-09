#!/usr/bin/env python3
"""Tests for stages.py: run `python3 -I test_stages.py`. Needs numpy and ImageMagick's `convert`.

Each test builds what journey H records, the app's stage timeline and the guest's WAV, and runs
stages.py on them, so the timeline parsing, the run finding and the verdict are all in the loop.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

import numpy as np

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from test_tone import write_wav  # noqa: E402
from stages import TRACK_S  # noqa: E402

STAGES = os.path.join(HERE, "stages.py")
RATE = 48000
# ada's share from 0 s, the guest's queue from 4 s, free from 10.3 s, ada again from 14 s, to 18 s.
GOOD = [[0, "none"], [40, "0:0"], [4000, "1:255"], [10300, "none"], [14000, "0:0"], [18000, "end"]]
# L: ada's share from 0 s, the guest's queue from 4 s once it wins the vote, ada's share from 10.3 s.
ELECTED = [[0, "none"], [40, "0:0"], [4000, "1:255"], [10300, "0:0"], [14000, "end"]]


def tone(hz, secs, amp=0.5):
    return amp * np.sin(2 * np.pi * hz * np.arange(int(secs * RATE)) / RATE)


def silence(secs):
    return np.zeros(int(secs * RATE))


def heard(one=TRACK_S, gap=0.05, two=TRACK_S, free=3.5):
    """The guest's recording: ada, track 1, a gap, track 2, the free stage, ada again."""
    return np.concatenate([silence(0.4), tone(523, 2), tone(440, one), silence(gap), tone(660, two), silence(free), tone(523, 3)])


class Stages(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.dir.cleanup()

    def run_stages(self, timeline, wav, *journey):
        d = self.dir.name
        with open(os.path.join(d, "timeline.json"), "w") as f:
            json.dump(timeline, f)
        write_wav(os.path.join(d, "join.wav"), wav, RATE)
        files = (os.path.join(d, f) for f in ("timeline.json", "join.wav", "chart.png"))
        r = subprocess.run(
            [sys.executable, "-I", STAGES, *journey, *files],
            capture_output=True,
            text=True,
        )
        return r.returncode, r.stdout

    def chart_made(self):
        return os.path.getsize(os.path.join(self.dir.name, "chart.png")) > 0

    def test_a_queue_turn_then_a_free_stage_passes(self):
        rc, out = self.run_stages(GOOD, heard())
        self.assertEqual(rc, 0, out)
        self.assertIn("timeline=0:0,1:255,none,0:0 held=6.30 free=3.70 heard=523,440,660,523", out)
        self.assertIn("track1=3.00 track2=3.00 gap=0.05 silent=3.50", out)
        self.assertIn("ok=1", out)
        self.assertTrue(self.chart_made())

    def test_a_guest_that_takes_the_stage_before_it_hears_ada_passes(self):
        rc, out = self.run_stages(GOOD, heard()[int(2.4 * RATE) :])
        self.assertEqual(rc, 0, out)
        self.assertIn("heard=440,660,523 track1=3.00", out)

    def test_another_stream_between_the_tracks_fails(self):
        wav = np.concatenate([tone(440, TRACK_S), silence(0.05), tone(523, 2), tone(660, TRACK_S), silence(3), tone(523, 3)])
        rc, out = self.run_stages(GOOD, wav)
        self.assertEqual(rc, 1, out)

    def test_a_live_share_that_takes_the_stage_at_once_fails(self):
        timeline = [[0, "0:0"], [4000, "1:255"], [10300, "0:0"], [18000, "end"]]
        rc, out = self.run_stages(timeline, heard(free=0.1))
        self.assertEqual(rc, 1, out)
        self.assertIn("timeline=0:0,1:255,0:0 held=missing free=missing", out)
        self.assertIn("ok=0", out)
        self.assertTrue(self.chart_made())

    def test_a_free_stage_too_short_to_claim_fails(self):
        timeline = [[0, "0:0"], [4000, "1:255"], [10300, "none"], [10500, "0:0"], [18000, "end"]]
        rc, out = self.run_stages(timeline, heard())
        self.assertEqual(rc, 1, out)
        self.assertIn("free=0.20", out)

    def test_a_cut_short_track_fails(self):
        rc, out = self.run_stages(GOOD, heard(one=1.5))
        self.assertEqual(rc, 1, out)
        self.assertIn("track1=1.50", out)

    def test_a_long_gap_between_the_tracks_fails(self):
        rc, out = self.run_stages(GOOD, heard(gap=1.2))
        self.assertEqual(rc, 1, out)
        self.assertIn("gap=1.20", out)

    def test_a_missing_track_fails(self):
        wav = np.concatenate([tone(523, 2), tone(440, TRACK_S), silence(3), tone(523, 3)])
        rc, out = self.run_stages(GOOD, wav)
        self.assertEqual(rc, 1, out)
        self.assertIn("heard=523,440,523 track1=3.00 track2=missing gap=missing", out)

    def test_in_elected_a_queue_that_wins_then_falls_to_the_next_vote_passes(self):
        rc, out = self.run_stages(ELECTED, heard(free=0.4), "elected")
        self.assertEqual(rc, 0, out)
        self.assertIn("timeline=0:0,1:255,0:0 held=6.30 heard=523,440,660,523", out)
        self.assertIn("track1=3.00 track2=3.00 gap=0.05 silent=0.40", out)
        self.assertIn("ok=1", out)
        self.assertTrue(self.chart_made())

    def test_in_elected_a_free_stage_after_the_queue_fails(self):
        rc, out = self.run_stages(GOOD, heard(), "elected")
        self.assertEqual(rc, 1, out)
        self.assertIn("timeline=0:0,1:255,none,0:0", out)

    def test_in_elected_a_long_silence_before_the_next_vote_fails(self):
        rc, out = self.run_stages(ELECTED, heard(free=3.5), "elected")
        self.assertEqual(rc, 1, out)
        self.assertIn("silent=3.50", out)

    def test_a_timeline_without_an_end_is_refused(self):
        rc, out = self.run_stages(GOOD[:-1], heard())
        self.assertEqual(rc, 1, out)
        self.assertIn("stages: the timeline has no end", out)


if __name__ == "__main__":
    unittest.main()

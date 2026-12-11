#!/usr/bin/env python3
"""Tests for songgap.py: run `python3 -I test_songgap.py`. Needs numpy."""
import contextlib
import io
import os
import sys
import tempfile
import unittest

import numpy as np

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import songgap as S  # noqa: E402
from songgap import RATE  # noqa: E402

FIRST, SECOND = S.SONGS


def part(song, a, b):
    """The song from `a` to `b` seconds."""
    return S.song_samples(song)[int(a * RATE):int(b * RATE)]


def quiet(seconds):
    return np.zeros(int(seconds * RATE))


def other(seconds=S.OTHER_S):
    """The other member's turn, with the room's gap after it."""
    return np.concatenate([S.tone_samples(S.OTHER_HZ, seconds), quiet(0.4)])


def heard(leak=0.0, start=0.0, cut=0.0, turns=4):
    """What a listener hears of `turns` turns of the player between the other member's tones: each
    turn plays its song from `start` s (the first from 1.4 s) to `cut` s before its end, then
    `leak` s of the next song. The last turn stops 6 s in, as the journey's does. A little noise
    stands for the codec."""
    out, songs = [other(5.0)], (FIRST, SECOND)
    for n in range(turns):
        song, nxt = songs[n % 2], songs[(n + 1) % 2]
        last = n == turns - 1
        out.append(part(song, 1.4 if n == 0 else start, 6.0 if last else S.SONG_S - cut))
        if not last:
            out += [part(nxt, 0.0, leak), quiet(0.2), other()]
    x = np.concatenate(out)
    return x + np.random.default_rng(7).normal(0, 1e-3, len(x))


def failed(x):
    """The names of the checks that fail on recording `x`."""
    turns, _ = S.measure(x)
    return [name for ok, name, _ in S.verdicts(turns) if not ok]


class Verdict(unittest.TestCase):
    def test_a_player_that_stops_between_its_songs_passes(self):
        turns, _ = S.measure(heard())
        self.assertEqual([t.main.song for t in turns], [FIRST, SECOND, FIRST, SECOND])
        for a, b in zip(turns, turns[1:]):
            self.assertAlmostEqual(a.main.end_s, S.SONG_S, delta=0.03)
            self.assertAlmostEqual(a.leak_s, 0.0, delta=0.03)
            self.assertAlmostEqual(b.first.start_s, 0.0, delta=0.03)
        self.assertEqual(failed(heard()), [])

    def test_the_numbers_are_the_ones_built_in(self):
        turns, _ = S.measure(heard(leak=0.2, start=0.25, cut=0.15))
        self.assertAlmostEqual(turns[0].main.end_s, S.SONG_S - 0.15, delta=0.03)
        self.assertAlmostEqual(turns[0].leak_s, 0.2, delta=0.03)
        self.assertAlmostEqual(turns[0].leak_to_s, 0.2, delta=0.03)
        self.assertAlmostEqual(turns[1].first.start_s, 0.25, delta=0.03)
        self.assertEqual(failed(heard(leak=0.2, start=0.25, cut=0.15)), [])

    def test_a_player_that_runs_on_into_its_next_song_fails_the_leak_and_the_start(self):
        # What main does: the pause lands 1.2 s after the stage moves.
        names = failed(heard(leak=0.35, start=1.4))
        self.assertEqual(len(names), 6, names)
        self.assertTrue(all("is not heard before the turn passes" in n or "from its start" in n for n in names), names)

    def test_a_late_start_alone_fails_only_the_start(self):
        names = failed(heard(start=0.9))
        self.assertEqual(len(names), 3, names)
        self.assertTrue(all("from its start" in n for n in names), names)

    def test_a_song_cut_before_its_end_fails(self):
        names = failed(heard(cut=0.4))
        self.assertEqual(len(names), 3, names)
        self.assertTrue(all("is heard to its end" in n for n in names), names)

    def test_two_turns_are_too_few(self):
        self.assertEqual(failed(heard(turns=2)), ["songgap hears the player's turns"])

    def test_a_recording_with_no_turn_fails(self):
        self.assertEqual(failed(np.concatenate([other(5.0), quiet(3.0)])), ["songgap hears the player's turns"])


class Check(unittest.TestCase):
    def run_check(self, x):
        with tempfile.TemporaryDirectory() as d:
            wav = os.path.join(d, "songgap-heard.wav")
            S.write_wav(wav, x)
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = S.check(wav, os.path.join(d, "songgap-heard.png"))
        return code, out.getvalue().splitlines()

    def test_check_prints_a_line_per_turn_and_per_verdict(self):
        code, lines = self.run_check(heard())
        self.assertEqual(code, 0, lines)
        self.assertEqual(sum(line.startswith("turn ") for line in lines), 4, lines)
        self.assertEqual(sum(line.startswith("check ok ") for line in lines), 10, lines)
        self.assertFalse([line for line in lines if line.startswith("check FAIL")], lines)

    def test_check_fails_what_main_plays(self):
        code, lines = self.run_check(heard(leak=0.35, start=1.4))
        self.assertEqual(code, 1, lines)
        self.assertTrue(any(line.startswith("check FAIL songgap boundary 1: the next turn starts Second Wind") for line in lines), lines)


if __name__ == "__main__":
    unittest.main()

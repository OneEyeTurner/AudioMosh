#!/usr/bin/env python3
"""Tests for multi.py: run `python3 -I test_multi.py`. Needs numpy and ImageMagick's `convert`.

`verdict` is tested on level series built the way the journey would measure them: each tone's level
in each stretch of time, with the real transitions between. One end-to-end test writes the three
WAVs and the app's log line and runs multi.py on them.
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
from test_tone import write_wav  # noqa: E402
import multi  # noqa: E402
from multi import BO, CY, WIN_S, Recording, Steps  # noqa: E402

RATE = 48000
SEATED, LEVEL, YOURS, END = 10.0, 16.0, 22.0, 28.0
STEPS = Steps(SEATED, LEVEL, YOURS, END)
FULL = -14.0  # a tone's level at 100% everywhere
SEAT = 20 * np.log10(0.25)
YOUR = 20 * np.log10(0.5)
OFF = -120.0


def series(before, seat, yours, start=0.0, end=END + 3):
    """One tone's dB per window from `start` s: `before` until the seat level moves, `seat` until
    Your level moves, `yours` after, each change a 0.4 s ramp as a fading mixer makes it."""
    t = start + np.arange(int((end - start) / WIN_S)) * WIN_S
    out = np.full(len(t), before, dtype=float)
    for at, to in ((LEVEL, seat), (YOURS, yours)):
        ramp = np.clip((t - at) / 0.4, 0, 1)
        out = np.where(t >= at, out + (to - out) * ramp, out)
    return out.tolist()


def recs(app=((FULL, FULL + SEAT, FULL + SEAT + YOUR), (FULL, FULL, FULL + YOUR)),
         bo=((OFF, OFF, OFF), (FULL, FULL, FULL)),
         cy=((FULL, FULL + SEAT, FULL + SEAT), (OFF, OFF, OFF))):
    """What each member hears: (440 Hz's three stretches, 660 Hz's three stretches)."""
    return {n: Recording(0.0, {BO: series(*t440), CY: series(*t660)}) for n, (t440, t660) in zip(("app", "bo", "cy"), (app, bo, cy))}


def failed(checks):
    return [c.name for c in checks if not c.ok]


class Verdict(unittest.TestCase):
    def test_the_levels_the_room_promises_pass(self):
        checks = multi.verdict(recs(), STEPS)
        self.assertEqual(failed(checks), [])
        self.assertEqual(len(checks), 11)

    def test_a_tone_a_peer_hears_of_its_own_seat_fails(self):
        loop = recs(bo=((FULL, FULL, FULL), (FULL, FULL, FULL)))
        self.assertEqual(failed(multi.verdict(loop, STEPS)), ["bo hears the other seat's 660 Hz and not its own 440 Hz"])

    def test_a_seat_the_app_does_not_hear_fails(self):
        deaf = recs(app=((FULL, FULL + SEAT, FULL + SEAT + YOUR), (OFF, OFF, OFF)))
        self.assertIn("the app hears both seats at 100%", failed(multi.verdict(deaf, STEPS)))

    def test_a_seat_level_that_only_the_host_hears_fails(self):
        local = recs(cy=((FULL, FULL, FULL), (OFF, OFF, OFF)))
        self.assertEqual(failed(multi.verdict(local, STEPS)), ["bo's seat level at 25% takes 440 Hz down 12.0 dB in cy's recording"])

    def test_a_seat_level_the_app_does_not_follow_fails(self):
        stuck = recs(app=((FULL, FULL, FULL + YOUR), (FULL, FULL, FULL + YOUR)))
        self.assertEqual(failed(multi.verdict(stuck, STEPS)), ["bo's seat level at 25% takes 440 Hz down 12.0 dB in the app's recording"])

    def test_a_seat_level_that_moves_the_other_seat_fails(self):
        both = recs(app=((FULL, FULL + SEAT, FULL + SEAT + YOUR), (FULL, FULL + SEAT, FULL + SEAT + YOUR)))
        self.assertEqual(failed(multi.verdict(both, STEPS)), ["660 Hz does not change in the app's recording when bo's seat level moves"])

    def test_a_drop_off_by_more_than_the_tolerance_fails(self):
        off = FULL + SEAT + 1.6
        self.assertEqual(len(failed(multi.verdict(recs(cy=((FULL, off, off), (OFF, OFF, OFF))), STEPS))), 1)
        near = FULL + SEAT + 1.4
        self.assertEqual(failed(multi.verdict(recs(cy=((FULL, near, near), (OFF, OFF, OFF))), STEPS)), [])

    def test_your_level_that_everyone_hears_fails(self):
        shared = recs(bo=((OFF, OFF, OFF), (FULL, FULL, FULL + YOUR)))
        self.assertEqual(failed(multi.verdict(shared, STEPS)), ["Your level does not change what bo hears"])

    def test_your_level_that_only_one_tone_follows_fails(self):
        half = recs(app=((FULL, FULL + SEAT, FULL + SEAT + YOUR), (FULL, FULL, FULL)))
        self.assertEqual(failed(multi.verdict(half, STEPS)), ["Your level at 50% takes 660 Hz down 6.0 dB in the app's recording"])

    def test_a_recording_that_ends_before_a_step_fails_instead_of_passing_empty(self):
        short = {n: Recording(0.0, {hz: v[: int(LEVEL / WIN_S)] for hz, v in r.db.items()}) for n, r in recs().items()}
        self.assertGreater(len(failed(multi.verdict(short, STEPS))), 5)

    def test_a_recording_that_starts_later_is_read_at_its_own_clock(self):
        late = {n: Recording(4.0, {hz: series(*[v for v in (FULL, FULL, FULL)], start=4.0) for hz in (BO, CY)}) for n in ("app", "bo", "cy")}
        late["app"] = Recording(4.0, {BO: series(FULL, FULL + SEAT, FULL + SEAT + YOUR, start=4.0), CY: series(FULL, FULL, FULL + YOUR, start=4.0)})
        late["bo"] = Recording(4.0, {BO: series(OFF, OFF, OFF, start=4.0), CY: series(FULL, FULL, FULL, start=4.0)})
        late["cy"] = Recording(4.0, {BO: series(FULL, FULL + SEAT, FULL + SEAT, start=4.0), CY: series(OFF, OFF, OFF, start=4.0)})
        self.assertEqual(failed(multi.verdict(late, STEPS)), [])


class Measure(unittest.TestCase):
    def test_a_half_scale_sine_reads_minus_six_db_and_the_other_tone_is_off(self):
        x = 0.5 * np.sin(2 * np.pi * BO * np.arange(RATE) / RATE)
        db = multi.window_levels(x, RATE)
        self.assertAlmostEqual(float(np.median(db[BO])), -6.02, delta=0.1)
        self.assertLess(max(db[CY]), -80)

    def test_the_steps_line_is_read_in_epoch_seconds(self):
        log = "E2E MODE ok\nE2E STEPS seated=1000500 level=1006500 yours=1012500 end=1018500\n"
        self.assertEqual(multi.parse_steps(log), Steps(1000.5, 1006.5, 1012.5, 1018.5))
        with self.assertRaises(AssertionError):
            multi.parse_steps("E2E MODE ok\n")


class Journey(unittest.TestCase):
    def test_three_recordings_and_a_log_give_a_verdict_and_a_chart(self):
        with tempfile.TemporaryDirectory() as d:
            t = np.arange(int(RATE * (END + 3))) / RATE
            ramp = lambda at, to: np.where(t < at, 1.0, 1.0 + (to - 1.0) * np.clip((t - at) / 0.4, 0, 1))  # noqa: E731
            tone = lambda hz, gain: 0.2 * gain * np.sin(2 * np.pi * hz * t)  # noqa: E731
            seat = ramp(LEVEL, 0.25)
            yours = ramp(YOURS, 0.5)
            wavs = {
                "app": tone(BO, seat * yours) + tone(CY, yours),
                "bo": tone(CY, np.ones_like(t)),
                "cy": tone(BO, seat),
            }
            for n, x in wavs.items():
                write_wav(os.path.join(d, n + ".wav"), x, RATE)
            birth = multi.birth_s(os.path.join(d, "app.wav"))
            ms = lambda s: int(round((birth + s) * 1000))  # noqa: E731
            with open(os.path.join(d, "app.log"), "w") as f:
                f.write(f"E2E STEPS seated={ms(SEATED)} level={ms(LEVEL)} yours={ms(YOURS)} end={ms(END)}\n")
            r = subprocess.run(
                [sys.executable, "-I", os.path.join(HERE, "multi.py"), *(os.path.join(d, f) for f in ("app.log", "app.wav", "bo.wav", "cy.wav", "chart.png"))],
                capture_output=True,
                text=True,
            )
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual(r.stdout.count("check ok"), 11, r.stdout)
            self.assertIn("level cy 440 before=-13.98", r.stdout)
            self.assertGreater(os.path.getsize(os.path.join(d, "chart.png")), 1000)


if __name__ == "__main__":
    unittest.main()

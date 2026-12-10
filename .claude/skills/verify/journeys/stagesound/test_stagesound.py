#!/usr/bin/env python3
"""Tests for stagesound.py: run `python3 -I test_stagesound.py`. Needs numpy and ffmpeg."""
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
import stagesound as S  # noqa: E402
from stagesound import RATE  # noqa: E402

ORDER = ("quiet", "loud", "fx", "after")
GAP = np.zeros(RATE)
LOG = """E2E JOINED saved=100 stage-slider=false
E2E LEVEL_SET via=settings saved=30 slider=30
E2E QUEUED 1
E2E TRACK title=stagesound-quiet owner=ann slider=30 pct=30% saved=30 canEffects=true
E2E TRACK title=stagesound-loud owner=bo slider=30 pct=30% saved=30 canEffects=true
E2E TRACK title=stagesound-fx owner=cy slider=30 pct=30% saved=30 canEffects=true
E2E EFFECTS button=true mine=false chip=Nightcore speed=125 entry=125 pressed=true open=true
E2E DONE
"""
AGAIN = """E2E JOINED saved=30 stage-slider=false
E2E RESTART saved=30 settings=30
E2E TRACK title=stagesound-after owner=dee slider=30 pct=30% saved=30 canEffects=true
E2E DONE
"""

songs = {}


def setUpModule():
    songs["dir"] = tempfile.TemporaryDirectory()
    S.make_tracks(songs["dir"].name)
    for n in ORDER:
        x = S.read_wav(os.path.join(songs["dir"].name, f"stagesound-{n}.wav"))[0]
        songs[n] = x


def tearDownModule():
    songs["dir"].cleanup()


def levelled(n, to=S.TARGET_LUFS):
    """The song as the owner's queue plays it: its loudness brought to `to`, as the room hears it."""
    x = songs[n]
    return x * 10 ** ((to - S.ffmpeg_lufs(x)) / 20)


def chain(*parts):
    """The songs one after another with a second of silence before, between and after them."""
    return np.concatenate([GAP] + [y for part in parts for y in (part, GAP)])


def write(path, x):
    S.write_wav(path, x)


class Case(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.heard = {n: levelled(n) for n in ORDER}
        # Nightcore, set a few seconds in, plays the 24 s song out in about 20 s.
        self.heard["fx"] = self.heard["fx"][: int(19.8 * RATE)]

    def path(self, name):
        return os.path.join(self.tmp.name, name)

    def judge(self, ref=None, app1=None, app2=None, log=LOG, again=AGAIN):
        h = self.heard
        ref = ref if ref is not None else chain(h["quiet"], h["loud"], h["fx"], h["after"])
        app1 = app1 if app1 is not None else chain(*[0.3 * h[n] for n in ("quiet", "loud", "fx")])
        app2 = app2 if app2 is not None else chain(0.3 * h["after"])
        for name, x, text in (("ref", ref, None), ("app1", app1, None), ("app2", app2, None), ("a.log", None, log), ("b.log", None, again)):
            if x is not None:
                write(self.path(name + ".wav"), x)
            else:
                with open(self.path(name), "w") as f:
                    f.write(text)
        with contextlib.redirect_stdout(io.StringIO()):
            out = S.judge(self.path("a.log"), self.path("b.log"), self.path("ref.wav"), self.path("app1.wav"), self.path("app2.wav"), songs["dir"].name)
        return {c.name: c for c in out}

    def failed(self, checks):
        return sorted(n.removeprefix("stagesound ") for n, c in checks.items() if not c.ok)


class Songs(unittest.TestCase):
    def test_the_two_measured_songs_start_far_apart_and_the_quiet_one_can_reach_the_target(self):
        loud = {n: S.ffmpeg_lufs(songs[n]) for n in ORDER}
        self.assertGreaterEqual(loud["loud"] - loud["quiet"], S.APART_DB)
        self.assertLess(S.peak_db(songs["quiet"]) - loud["quiet"], S.HEADROOM_DB)

    def test_each_song_is_one_stretch_of_sound_that_opens_on_its_loudest_hit(self):
        for n in ORDER:
            x = songs[n]
            self.assertEqual(len(S.tracks_in(x)), 1, n)
            self.assertGreaterEqual(np.abs(x[: int(S.FIRST_S * RATE)]).max(), 0.99 * np.abs(x).max(), n)

    def test_the_songs_run_as_long_as_the_journey_says(self):
        for n, (secs, *_) in S.SONGS.items():
            self.assertAlmostEqual(len(songs[n]) / RATE, secs, places=2)


class Tracks(unittest.TestCase):
    def test_a_silence_ends_a_track_and_a_click_is_not_one(self):
        x = np.concatenate([np.zeros(RATE), 0.1 * np.ones(4 * RATE), np.zeros(RATE // 2), 0.1 * np.ones(5 * RATE), np.zeros(RATE), [0.5], np.zeros(RATE)])
        found = S.tracks_in(x)
        self.assertEqual([(a // 480, b // 480) for a, b in found], [(100, 500), (550, 1050)])

    def test_a_dip_shorter_than_the_gap_stays_inside_one_track(self):
        x = 0.1 * np.ones(8 * RATE)
        x[3 * RATE : 3 * RATE + 2400] = 0
        self.assertEqual(len(S.tracks_in(x)), 1)

    def test_silence_has_no_tracks(self):
        self.assertEqual(S.tracks_in(np.zeros(5 * RATE)), [])


class Verdict(Case):
    def test_every_check_passes_when_the_app_plays_at_30_percent(self):
        checks = self.judge()
        self.assertEqual(self.failed(checks), [])
        self.assertEqual(len(checks), 13)

    def test_a_song_the_queue_did_not_level_fails_the_loudness_check(self):
        self.heard["quiet"] = levelled("quiet", -30.0)
        checks = self.judge()
        self.assertEqual(self.failed(checks), ["the quiet and the loud song are heard within 2.0 LU of each other"])

    def test_an_app_that_plays_the_stage_at_full_level_fails_every_level_and_first_frame_check(self):
        h = self.heard
        checks = self.judge(app1=chain(h["quiet"], h["loud"], h["fx"]), app2=chain(h["after"]))
        self.assertEqual(self.failed(checks), sorted(
            [f"level: the app plays {n} at 30% of the stage" for n in S.LEVELLED] +
            [f"first frame: {n} opens at 30% and no louder" for n in S.LEVELLED]))

    def test_a_first_frame_at_full_level_fails_though_the_rest_plays_at_30_percent(self):
        h = self.heard
        loud = 0.3 * h["loud"]
        loud[:480] = h["loud"][:480]
        checks = self.judge(app1=chain(0.3 * h["quiet"], loud, 0.3 * h["fx"]))
        self.assertEqual(self.failed(checks), ["first frame: loud opens at 30% and no louder"])

    def test_a_level_a_little_off_still_passes_and_one_far_off_fails(self):
        h = self.heard
        near = chain(0.32 * h["quiet"], 0.28 * h["loud"], 0.3 * h["fx"])
        self.assertEqual(self.failed(self.judge(app1=near)), [])
        far = chain(0.3 * h["quiet"], 0.4 * h["loud"], 0.3 * h["fx"])
        self.assertEqual(self.failed(self.judge(app1=far)), ["first frame: loud opens at 30% and no louder", "level: the app plays loud at 30% of the stage"])

    def test_a_song_the_app_misses_fails_the_count_and_stops_the_audio_checks(self):
        h = self.heard
        checks = self.judge(app1=chain(0.3 * h["quiet"], 0.3 * h["fx"]))
        self.assertEqual(self.failed(checks), ["each recording holds one stretch of sound per song"])
        self.assertNotIn("stagesound the quiet and the loud song are heard within 2.0 LU of each other", checks)

    def test_a_song_the_room_plays_at_its_full_length_fails_the_effects_check(self):
        h = self.heard
        full = levelled("fx")
        checks = self.judge(ref=chain(h["quiet"], h["loud"], full, h["after"]), app1=chain(0.3 * h["quiet"], 0.3 * h["loud"], 0.3 * full))
        self.assertEqual(self.failed(checks), ["effects reach what the room hears: the song plays faster"])


class Log(Case):
    def test_a_slider_that_reads_another_value_on_one_song_fails(self):
        bad = LOG.replace("title=stagesound-loud owner=bo slider=30 pct=30%", "title=stagesound-loud owner=bo slider=100 pct=100%")
        self.assertEqual(self.failed(self.judge(log=bad)), ["the stage bar's slider reads 30 on every song, whoever holds the stage"])

    def test_two_songs_of_one_owner_do_not_show_the_stage_moving(self):
        bad = LOG.replace("owner=bo", "owner=ann")
        self.assertEqual(self.failed(self.judge(log=bad)), ["the stage bar's slider reads 30 on every song, whoever holds the stage"])

    def test_a_level_that_is_lost_on_the_restart_fails(self):
        bad = AGAIN.replace("saved=30 settings=30", "saved=100 settings=100").replace("slider=30 pct=30% saved=30", "slider=100 pct=100% saved=100")
        self.assertEqual(self.failed(self.judge(again=bad)), [
            "the level is 30 after the app quits and starts again",
            "the stage bar's slider reads 30 on every song, whoever holds the stage"])

    def test_no_restart_line_fails_the_restart_check(self):
        self.assertIn("the level is 30 after the app quits and starts again", self.failed(self.judge(again="E2E JOINED saved=30\n")))

    def test_an_effects_button_the_guest_does_not_get_fails(self):
        bad = LOG.replace("button=true", "button=false")
        self.assertEqual(self.failed(self.judge(log=bad)), ["effects: a guest sets the effects of a song that another member plays, and the room shows them"])

    def test_the_guest_changing_its_own_song_is_not_the_case_under_test(self):
        bad = LOG.replace("mine=false", "mine=true")
        self.assertEqual(self.failed(self.judge(log=bad)), ["effects: a guest sets the effects of a song that another member plays, and the room shows them"])

    def test_effects_the_room_does_not_show_fail(self):
        bad = LOG.replace("entry=125", "entry=100")
        self.assertEqual(self.failed(self.judge(log=bad)), ["effects: a guest sets the effects of a song that another member plays, and the room shows them"])


class Fields(unittest.TestCase):
    def test_a_field_is_read_by_its_whole_name(self):
        self.assertEqual(S.field("TRACK title=x slider=30 pct=30%", "slider"), "30")
        self.assertEqual(S.field("RESTART saved=30 settings=30", "settings"), "30")
        self.assertIsNone(S.field("RESTART saved=30", "slider"))
        self.assertEqual(S.field("EFFECTS pressed=true open=true", "open"), "true")


if __name__ == "__main__":
    unittest.main()

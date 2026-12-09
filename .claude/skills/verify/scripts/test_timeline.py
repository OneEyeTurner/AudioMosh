#!/usr/bin/env python3
"""Tests for timeline.py: run `python3 -I test_timeline.py`. Needs ImageMagick's `convert`.

Each test writes the app's log and the guests' stderr the way journey I makes them and runs
timeline.py on them, so the parsing, the checks and the chart are all in the loop. A run the floor
kept to its limits passes, and each way a broken floor would show fails the check that names it.
"""
import os
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
TIMELINE = os.path.join(HERE, "timeline.py")
T0 = 21000  # the first song change, in ms since the script started


def run(shown, guests=None, cues=None):
    """timeline.py's output and exit code for bubbles `shown`: (t after the first cue, id, from,
    kind). Each guest sees them all unless `guests` says what each saw, as CLI lines."""
    with tempfile.TemporaryDirectory() as d:
        log = ["E2E MEMBERS 0:ada,1:bo,2:cy", "E2E POP t=14100 id=1 from=1 reaction=ufo"]
        for i, t in enumerate(cues if cues is not None else [k * 5000 for k in range(16)]):
            log.append(f"E2E CUE t={T0 + t} kind=songChange entry={i + 1}")
        log.append(f"E2E CUE t={T0 + 80000} kind=stageEmpty")
        lines = []
        for t, i, f, k in shown:
            # A reply is given as the CLI says it, "reply to <id> line <n>"; the app logs its kind.
            log.append(f"E2E BUBBLE t={T0 + t} id={i} from={f} kind={k.split()[0]}")
            name = ["ada", "bo", "cy"][f]
            # A quip is a song's unless its cue is given, as "quip join".
            what = {"quip": "quip songChange 0", "words": "words (5 graphemes)"}.get(k, k)
            what = f"{k} 0" if k.startswith("quip ") else what
            lines.append(f'bubble {i} from "{name}": {what}')
        log.append("E2E HUSHED 4 drops={}")
        paths = [os.path.join(d, "app.log")]
        with open(paths[0], "w") as f:
            f.write("\n".join(log) + "\n")
        for n, g in enumerate(guests if guests is not None else [lines, lines]):
            paths.append(os.path.join(d, f"g{n}.err"))
            with open(paths[-1], "w") as f:
                f.write("joined as member 1: x\n" + "\n".join(g) + "\n")
        png = os.path.join(d, "t.png")
        r = subprocess.run([sys.executable, "-I", TIMELINE, paths[0], png] + paths[1:],
                           capture_output=True, text=True)
        drawn = os.path.getsize(png) > 1000 if os.path.exists(png) else False
        return r.stdout, r.returncode, drawn


def verdict(out, key):
    return next(line.split()[0] for line in out.splitlines() if line.startswith(key + "="))


GOOD = [(150, 3, 0, "quip"), (7450, 4, 1, "reply to 3 line 2"), (13000, 5, 0, "words")]


class Timeline(unittest.TestCase):
    def test_a_quiet_room_passes_and_is_drawn(self):
        out, code, drawn = run(GOOD)
        self.assertEqual(code, 0, out)
        self.assertTrue(drawn)
        for k in ("quip", "answer", "apart", "same"):
            self.assertEqual(verdict(out, k), k + "=1", out)
        self.assertIn("songs=16 automatic=2 words=1 reactions=1 hushed=4", out)

    def test_a_quip_logged_just_before_the_polled_song_change_passes(self):
        out, code, _ = run([(-100, 3, 0, "quip"), (7200, 4, 1, "reply to 3 line 2")])
        self.assertEqual((code, verdict(out, "quip")), (0, "quip=1"), out)

    def test_a_quip_far_from_any_song_change_fails(self):
        out, code, _ = run([(150, 3, 0, "quip")], cues=[-20000, -15000])
        self.assertEqual((code, verdict(out, "quip")), (1, "quip=0"), out)

    def test_a_song_change_with_no_quip_fails(self):
        out, code, _ = run([(13000, 5, 0, "words")])
        self.assertEqual((code, verdict(out, "quip")), (1, "quip=0"), out)

    def test_an_answer_before_the_quip_has_gone_fails(self):
        out, code, _ = run([(150, 3, 0, "quip"), (4000, 4, 1, "reply to 3 line 2")])
        self.assertEqual((code, verdict(out, "answer")), (1, "answer=0"), out)
        self.assertEqual(verdict(out, "apart"), "apart=0", out)

    def test_two_answers_to_one_quip_fail(self):
        out, code, _ = run(GOOD + [(15000, 6, 2, "reply to 3 line 1")])
        self.assertEqual((code, verdict(out, "answer")), (1, "answer=0"), out)

    def test_an_alien_that_speaks_again_within_two_minutes_fails(self):
        out, code, _ = run(GOOD + [(40000, 6, 0, "quip")])
        self.assertEqual((code, verdict(out, "apart")), (1, "apart=0"), out)

    def test_a_welcome_answered_before_the_music_then_a_song_quip_passes(self):
        welcome = [(-12000, 0, 0, "quip join"), (-4600, 1, 1, "reply to 0 line 9")]
        song = [(40100, 2, 2, "quip songChange")]
        out, code, _ = run(welcome + song)
        self.assertEqual(code, 0, out)
        self.assertIn("cue=songChange", out)

    def test_a_welcome_alone_is_no_quip_about_a_song(self):
        out, code, _ = run([(150, 3, 0, "quip join"), (7450, 4, 1, "reply to 3 line 2")])
        self.assertEqual((code, verdict(out, "quip")), (1, "quip=0"), out)

    def test_a_guest_that_joined_after_the_first_bubble_passes(self):
        late = ['bubble 4 from "bo": reply to 3 line 2', 'bubble 5 from "ada": words (5 graphemes)']
        full = ['bubble 3 from "ada": quip songChange 0'] + late
        out, code, _ = run(GOOD, guests=[full, late])
        self.assertEqual((code, verdict(out, "same")), (0, "same=1"), out)

    def test_a_guest_that_missed_a_bubble_after_its_first_fails(self):
        gap = ['bubble 3 from "ada": quip songChange 0', 'bubble 5 from "ada": words (5 graphemes)']
        out, code, _ = run(GOOD, guests=[gap, gap])
        self.assertEqual((code, verdict(out, "same")), (1, "same=0"), out)

    def test_a_guest_that_saw_other_bubbles_fails(self):
        seen = ['bubble 3 from "ada": quip songChange 0', 'bubble 4 from "bo": reply to 3 line 2']
        out, code, _ = run(GOOD, guests=[seen, seen])
        self.assertEqual((code, verdict(out, "same")), (1, "same=0"), out)

    def test_the_measured_line_counts_in_english(self):
        sys.path.insert(0, HERE)
        import timeline
        got = [timeline.count(1, "try", "tries"), timeline.count(2, "try", "tries"),
               timeline.count(0, "quip"), timeline.count(1, "typed line")]
        self.assertEqual(got, ["1 try", "2 tries", "0 quips", "1 typed line"])


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Tests for pwdump.py and verify.sh's Discord check: run `python3 -I test_pwdump.py`.

testdata/pw-dump-removals-*.txt are two outputs pw-dump 1.0.5 printed while clients came and went,
with each removal as an array of its own: two before the full array, and two after it. They are cut
down to the objects and fields verify.sh reads. The doctor tests run `verify.sh doctor` with a fake
`pw-dump` first on PATH, so discord_live's own code decides "no Discord share live". That check
failing stops `verify.sh run` before any journey, and `loud_player` and the player and tone
launchers refuse on the same discord_live.
"""
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pwdump  # noqa: E402

PWDUMP = os.path.join(HERE, "pwdump.py")
VERIFY = os.path.join(HERE, "verify.sh")
CAPTURES = {
    name: open(os.path.join(HERE, "testdata", f"pw-dump-removals-{name}.txt")).read()
    for name in ("before", "after")
}
DISCORD = {
    "id": 77,
    "type": "PipeWire:Interface:Node",
    "version": 3,
    "info": {"props": {"node.name": "discord_capture", "media.class": "Stream/Input/Audio"}},
}


def arrays(text):
    """The JSON arrays of a capture, in order, with each array's span in the text."""
    dec, out, i = json.JSONDecoder(), [], pwdump.SPACE.match(text).end()
    while i < len(text):
        doc, end = dec.raw_decode(text, i)
        out.append((doc, i, end))
        i = pwdump.SPACE.match(text, end).end()
    return out


def dump(docs):
    """Prints arrays the way pw-dump does: one after another, each on lines of its own."""
    return "".join(json.dumps(d, indent=2) + "\n" for d in docs)


def removals_only(text):
    return dump([d for d, _, _ in arrays(text) if all(o.get("info", 0) is None for o in d)])


def with_discord_in(text, k):
    """The capture with a discord_capture node added to its k-th array."""
    docs = [d for d, _, _ in arrays(text)]
    docs[k] = docs[k] + [DISCORD]
    return dump(docs)


def cut(text):
    """The capture as a `timeout` might leave it: stopped in the middle of its full array."""
    full = next((s, e) for d, s, e in arrays(text) if any(o.get("type") == "PipeWire:Interface:Core" for o in d))
    return text[: (full[0] + full[1]) // 2]


class Objects(unittest.TestCase):
    def test_reads_every_array_of_a_capture(self):
        for name, text in CAPTURES.items():
            docs = arrays(text)
            self.assertEqual(len(docs), 3, name)
            objs = pwdump.objects(text)
            self.assertEqual(objs, [o for d, _, _ in docs for o in d], name)
            self.assertEqual(sum(o.get("info", 0) is None for o in objs), 2, name)

    def test_refuses_every_cut_inside_an_array(self):
        for name, text in CAPTURES.items():
            for _, start, end in arrays(text):
                for p in range(start + 1, end):
                    with self.assertRaises(ValueError, msg=f"{name} cut at {p}"):
                        pwdump.objects(text[:p])

    def test_refuses_output_without_the_core(self):
        for name, text in CAPTURES.items():
            with self.assertRaises(ValueError, msg=name):
                pwdump.objects(removals_only(text))
        for text in ("", " \n", "{}", "[1]", "[[]]", '{"type": "PipeWire:Interface:Core"}', "not json"):
            with self.assertRaises(ValueError, msg=repr(text)):
                pwdump.objects(text)


class Command(unittest.TestCase):
    def run_pwdump(self, stdin):
        return subprocess.run([sys.executable, "-I", PWDUMP], input=stdin, capture_output=True)

    def test_prints_one_array_of_every_object(self):
        for name, text in CAPTURES.items():
            r = self.run_pwdump(text.encode())
            self.assertEqual(r.returncode, 0, name)
            self.assertEqual(json.loads(r.stdout), pwdump.objects(text), name)

    def test_exits_1_with_nothing_on_stdout_when_unreadable(self):
        text = CAPTURES["before"]
        for label, stdin in (
            ("empty", b""),
            ("cut", cut(text).encode()),
            ("removals only", removals_only(text).encode()),
            ("not UTF-8", b"\xff\xfe["),
        ):
            r = self.run_pwdump(stdin)
            self.assertEqual((r.returncode, r.stdout), (1, b""), label)


class FakePwDump(unittest.TestCase):
    """A `pw-dump` first on PATH that prints a given output, then exits with a given status."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        fake = os.path.join(cls.tmp.name, "pw-dump")
        with open(fake, "w") as f:
            f.write('#!/bin/sh\ncat "$FAKE_PW_DUMP"\nexit "${FAKE_PW_DUMP_RC:-0}"\n')
        os.chmod(fake, stat.S_IRWXU)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def env(self, text, rc=None):
        out = os.path.join(self.tmp.name, "out.txt")
        with open(out, "w") as f:
            f.write(text or "")
        env = {k: v for k, v in os.environ.items() if k != "VERIFY_CI"}
        env.update(PATH=f"{self.tmp.name}:{env['PATH']}", FAKE_PW_DUMP=out)
        if rc is not None:
            env["FAKE_PW_DUMP_RC"] = str(rc)
        return env


class Doctor(FakePwDump):
    """`verify.sh doctor` with a pw-dump that prints a given output, or fails."""

    def discord_check(self, text=None, rc=None):
        env = self.env(text, rc)
        r = subprocess.run([VERIFY, "doctor"], cwd=HERE, env=env, capture_output=True, text=True, timeout=60)
        lines = [l for l in r.stdout.splitlines() if " no Discord share live" in l]
        self.assertEqual(len(lines), 1, r.stdout + r.stderr)
        return lines[0].split()[0]

    def test_passes_a_capture_with_no_share(self):
        for name, text in CAPTURES.items():
            self.assertEqual(self.discord_check(text), "PASS", name)

    def test_a_discord_node_in_any_array_stops_the_run(self):
        for name, text in CAPTURES.items():
            for k in range(len(arrays(text))):
                self.assertEqual(self.discord_check(with_discord_in(text, k)), "FAIL", f"{name} array {k}")

    def test_an_unreadable_pipewire_stops_the_run(self):
        text = CAPTURES["after"]
        for label, kw in (
            ("empty", {"text": ""}),
            ("cut", {"text": cut(text)}),
            ("removals only", {"text": removals_only(text)}),
            ("pw-dump fails after a clean dump", {"text": text, "rc": 1}),
        ):
            self.assertEqual(self.discord_check(**kw), "FAIL", label)


class NullSink(FakePwDump):
    """verify.sh's null_sink and its pw_objects, cut out with sed, since running verify.sh runs journeys."""

    SINK = {
        "id": 501,
        "type": "PipeWire:Interface:Node",
        "version": 3,
        "info": {"props": {"node.name": "mosh-verify-null", "factory.name": "support.null-audio-sink"}},
    }
    GONE = {"id": 501, "info": None}

    def null_sink(self, docs):
        script = 'set -uo pipefail; HERE=$1; source <(sed -n "/^pw_objects()/p; /^null_sink() {/,/^}/p" "$2"); null_sink mosh-verify-null'
        return subprocess.run(["bash", "-c", script, "-", HERE, VERIFY], env=self.env(dump(docs)), timeout=30).returncode

    def with_sink(self, name):
        docs = [d for d, _, _ in arrays(CAPTURES[name])]
        k = next(i for i, d in enumerate(docs) if any(o.get("type") == "PipeWire:Interface:Core" for o in d))
        docs[k] = docs[k] + [self.SINK]
        return docs

    def test_counts_a_sink_the_full_array_holds(self):
        for name in CAPTURES:
            self.assertEqual(self.null_sink(self.with_sink(name)), 0, name)

    def test_skips_a_sink_a_later_removal_names(self):
        docs = self.with_sink("after")
        self.assertEqual(self.null_sink(docs + [[self.GONE]]), 1, "in an array of its own")
        docs[-1] = docs[-1] + [self.GONE]
        self.assertEqual(self.null_sink(docs), 1, "beside another removal")

    def test_counts_a_sink_whose_id_an_earlier_removal_named(self):
        self.assertEqual(self.null_sink([[self.GONE]] + self.with_sink("before")), 0)


if __name__ == "__main__":
    unittest.main()

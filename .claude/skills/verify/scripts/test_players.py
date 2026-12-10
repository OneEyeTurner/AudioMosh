#!/usr/bin/env python3
"""Tests for how verify.sh starts, turns up and ends its players: run `python3 -I test_players.py`.

Each test cuts the functions it needs out of verify.sh and runs them in bash. Stand-ins replace
everything that would touch PipeWire. A `pactl`, `mpv` or `pw-play` comes first on PATH, and a
`sleep` plays mpv. `null_sink`, `discord_live` and `mpv_ipc` are redefined after the cut. No sound plays.
"""
import os
import signal
import stat
import subprocess
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
VERIFY = os.path.join(HERE, "verify.sh")


def functions(*names):
    """The source of each named function in verify.sh: one line, or up to the `}` that closes it."""
    with open(VERIFY) as f:
        lines = f.read().splitlines()
    out = []
    for name in names:
        start = next(i for i, line in enumerate(lines) if line.startswith(f"{name}() {{"))
        end = start
        if lines[start].rstrip().endswith("{"):
            end = next(i for i in range(start + 1, len(lines)) if lines[i] == "}")
        out += lines[start : end + 1]
    return "\n".join(out) + "\n"


class Shell(unittest.TestCase):
    """A temp dir $T with stand-in programs in $T/bin, first on PATH."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = self.tmp.name
        os.mkdir(os.path.join(self.dir, "bin"))

    def tearDown(self):
        self.tmp.cleanup()

    def stub(self, name, body):
        path = os.path.join(self.dir, "bin", name)
        with open(path, "w") as f:
            f.write("#!/bin/sh\n" + body)
        os.chmod(path, stat.S_IRWXU)

    def read(self, name):
        path = os.path.join(self.dir, name)
        if not os.path.exists(path):
            return ""
        with open(path) as f:
            return f.read()

    def bash(self, names, body):
        with open(os.path.join(self.dir, "lib.sh"), "w") as f:
            f.write(functions(*names))
        script = (
            "set -uo pipefail\n"
            'PIDS=(); PLAYERS=(); NULL_MODULE=; MEDIA_SINK=; MPV_DIR=; SECRET="$T/secret"\n'
            'source "$T/lib.sh"\n' + body
        )
        env = dict(os.environ, PATH=f"{self.dir}/bin:{os.environ['PATH']}", T=self.dir)
        return subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=60)


CLEANUP = ["players_alive", "end_players", "cleanup", "mpv_quiet", "mpv_ipc"]
# Records what pactl was asked, and whether the process $WATCH was still alive then.
PACTL = 'if kill -0 "$WATCH" 2>/dev/null; then s=alive; else s=gone; fi\necho "$* player=$s" >>"$T/pactl.log"\n'


class Cleanup(Shell):
    """cleanup unloads the null sink only once every player has exited."""

    def setUp(self):
        super().setUp()
        self.stub("pactl", PACTL)

    def cleanup_with(self, player):
        r = self.bash(CLEANUP, f"""
{player} &
p=$!; PIDS+=("$p"); PLAYERS+=("$p"); export WATCH=$p
for _ in $(seq 50); do [ -e "$T/ready" ] && break; sleep 0.1; done
NULL_MODULE=42 MEDIA_SINK=mosh-verify-null
cleanup
kill -0 "$p" 2>/dev/null && echo "player alive" || echo "player gone"
""")
        return r.stdout, self.read("pactl.log")

    def test_unloads_after_a_player_that_exits_on_sigterm(self):
        out, pactl = self.cleanup_with("bash -c 'touch \"$T/ready\"; exec sleep 30'")
        self.assertEqual(pactl, "unload-module 42 player=gone\n")
        self.assertIn("player gone", out)

    def test_kills_a_player_that_ignores_sigterm_before_it_unloads(self):
        out, pactl = self.cleanup_with("bash -c 'trap \"\" TERM; touch \"$T/ready\"; exec sleep 30'")
        self.assertEqual(pactl, "unload-module 42 player=gone\n")
        self.assertIn("player gone", out)


class LaunchPlayer(Shell):
    """launch_player starts mpv at volume 0 into a null sink only, on a stream that never moves."""

    def setUp(self):
        super().setUp()
        self.stub("mpv", 'printf "%s\\n" "$PIPEWIRE_PROPS" >"$T/mpv.props"\nprintf "%s\\n" "$@" >"$T/mpv.args"\n')

    def launch(self, null_sink=0, discord_live=1):
        return self.bash(["launch_player"], f"""
null_sink() {{ return {null_sink}; }}; discord_live() {{ return {discord_live}; }}; mpris_plugin() {{ echo /dev/null; }}
launch_player mosh-verify-null "$T/ipc" "$T/mpv.log" track.flac
wait "$LAUNCHED"
[ "${{PLAYERS[*]}}" = "$LAUNCHED" ] && echo "mpv in PLAYERS"
""")

    def test_mpv_never_moves_to_another_sink(self):
        r = self.launch()
        props, args = self.read("mpv.props"), self.read("mpv.args").splitlines()
        self.assertRegex(props, r"node\.dont-reconnect\s*=\s*true")
        self.assertRegex(props, r"node\.dont-fallback\s*=\s*true")
        self.assertIn("--audio-device=pipewire/mosh-verify-null", args)
        self.assertIn("--volume=0", args)
        self.assertIn("mpv in PLAYERS", r.stdout)

    def test_refuses_a_sink_that_is_not_null(self):
        r = self.launch(null_sink=1)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.read("mpv.args"), "")

    def test_refuses_while_a_share_is_live(self):
        r = self.launch(discord_live=0)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.read("mpv.args"), "")


class LoudPlayer(Shell):
    """loud_player's guard: a share stops a loud mpv, and the guard ends with mpv."""

    # A share is live while $T/share exists. mpv answers over IPC unless $T/deaf exists.
    STANDINS = """
discord_live() { [ -e "$T/share" ]; }
mpv_ipc() { [ -e "$T/deaf" ] && return 1; echo "$2" >>"$T/ipc.log"; }
sleep 30 & m=$!
gone() { for _ in $(seq 60); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.1; done; return 1; }
# The guard sets its EXIT trap first, so once it sleeps in its loop, the trap is set.
in_loop() { for _ in $(seq 50); do pgrep -P "$1" -x sleep >/dev/null && return 0; sleep 0.1; done; return 1; }
"""

    def loud(self, body):
        r = self.bash(["mpv_quiet", "loud_player", "quiet_player"], self.STANDINS + body + """
kill "$m" "${LOUD_GUARD:-}" 2>/dev/null
""")
        return r.stdout, self.read("ipc.log").splitlines(), self.read("why")

    def test_a_share_during_the_loud_play_stops_mpv(self):
        out, ipc, why = self.loud("""
loud_player "$m" "$T/ipc" "$T/why" || echo refused
touch "$T/share"
gone "$m" && echo "mpv stopped"
""")
        self.assertEqual(ipc[:1], ['["set_property", "volume", 100]'])
        self.assertIn("mpv stopped", out)
        self.assertIn("so mpv was stopped", why)

    def test_refuses_while_a_share_is_live(self):
        out, ipc, why = self.loud("""
touch "$T/share"
loud_player "$m" "$T/ipc" "$T/why" || echo refused
""")
        self.assertIn("refused", out)
        self.assertNotIn('["set_property", "volume", 100]', ipc)
        self.assertIn("mpv stays at volume 0", why)

    def test_the_guard_ends_once_mpv_has_exited(self):
        out, _, _ = self.loud("""
loud_player "$m" "$T/ipc" "$T/why"
kill "$m"
gone "$LOUD_GUARD" && echo "guard ended"
""")
        self.assertIn("guard ended", out)

    def test_a_guard_killed_from_outside_turns_mpv_down(self):
        out, ipc, _ = self.loud("""
loud_player "$m" "$T/ipc" "$T/why"
in_loop "$LOUD_GUARD"
kill "$LOUD_GUARD"; gone "$LOUD_GUARD"
kill -0 "$m" 2>/dev/null && echo "mpv plays"
""")
        self.assertEqual(ipc, ['["set_property", "volume", 100]', '["set_property", "volume", 0]'])
        self.assertIn("mpv plays", out)

    def test_quiet_player_turns_mpv_down_and_ends_the_guard(self):
        out, ipc, _ = self.loud("""
loud_player "$m" "$T/ipc" "$T/why"
guard=$LOUD_GUARD
quiet_player "$m" "$T/ipc"
gone "$guard" && echo "guard ended"
kill -0 "$m" 2>/dev/null && echo "mpv plays"
""")
        self.assertEqual(ipc[:2], ['["set_property", "volume", 100]', '["set_property", "volume", 0]'])
        self.assertIn("guard ended", out)
        self.assertIn("mpv plays", out)

    def test_quiet_player_stops_an_mpv_that_does_not_answer(self):
        out, _, _ = self.loud("""
touch "$T/deaf"
quiet_player "$m" "$T/ipc"
gone "$m" && echo "mpv stopped"
""")
        self.assertIn("mpv stopped", out)


class LaunchTone(Shell):
    """launch_tone's pw-play is a player cleanup can kill, and it stops after 40 s."""

    def tearDown(self):
        pid = self.read("tone.pid")  # a stand-in that ignores SIGTERM outlives a failed test
        if pid:
            try:
                os.kill(int(pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
        super().tearDown()

    def launch(self, pw_play, body):
        self.stub("pw-play", pw_play)
        self.stub("pactl", PACTL)
        return self.bash(["launch_tone"] + CLEANUP, """
null_sink() { return 0; }; discord_live() { return 1; }; now() { echo 0; }
""" + body)

    def test_cleanup_kills_a_tone_that_ignores_sigterm_before_it_unloads(self):
        r = self.launch('trap "" TERM\necho $$ >"$T/tone.pid"\nexec sleep 30\n', """
launch_tone mosh-verify-null "$T/tone.wav" "$T/tone.log"
for _ in $(seq 50); do [ -s "$T/tone.pid" ] && break; sleep 0.1; done
export WATCH=$(cat "$T/tone.pid")
NULL_MODULE=42 MEDIA_SINK=mosh-verify-null
cleanup
""")
        self.assertEqual(self.read("pactl.log"), "unload-module 42 player=gone\n", r.stderr)

    def test_stops_the_tone_after_40_ticks(self):
        start = time.monotonic()
        r = self.launch('echo $$ >"$T/tone.pid"\nexec sleep 30\n', """
sleep() { command sleep 0.01; }
launch_tone mosh-verify-null "$T/tone.wav" "$T/tone.log"
wait "$LAUNCHED"; echo "rc=$?"
""")
        self.assertIn(f"rc={128 + signal.SIGTERM}", r.stdout)
        self.assertLess(time.monotonic() - start, 15)

    def test_kills_a_tone_that_ignores_sigterm_at_the_limit(self):
        start = time.monotonic()
        r = self.launch('trap "" TERM\necho $$ >"$T/tone.pid"\nexec sleep 30\n', """
sleep() { command sleep 0.01; }
launch_tone mosh-verify-null "$T/tone.wav" "$T/tone.log"
wait "$LAUNCHED"; echo "rc=$?"
""")
        self.assertIn(f"rc={128 + signal.SIGKILL}", r.stdout)
        self.assertLess(time.monotonic() - start, 15)

    def test_the_40_s_limit_ends_once_the_tone_has_exited(self):
        r = self.launch("exit 0\n", """
launch_tone mosh-verify-null "$T/tone.wav" "$T/tone.log"
limit=${PIDS[-1]}
wait "$LAUNCHED"
for _ in $(seq 30); do kill -0 "$limit" 2>/dev/null || break; sleep 0.1; done
kill -0 "$limit" 2>/dev/null && echo "limit waits" || echo "limit ended"
""")
        self.assertIn("limit ended", r.stdout)


if __name__ == "__main__":
    unittest.main()

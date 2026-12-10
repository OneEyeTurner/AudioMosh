#!/usr/bin/env python3
"""stagesound.py: the stagesound journey's songs and its verdict.

    stagesound.py tracks <dir>
        Writes stagesound-quiet.wav, stagesound-loud.wav, stagesound-fx.wav and stagesound-after.wav
        into <dir>: music-like, 48 kHz mono, each starting on a struck chord, the quiet one 18 LU
        under the loud one. Prints each file's name, length, loudness and peak.
    stagesound.py check <first.log> <again.log> <ref.wav> <app1.wav> <app2.wav> <dir>
        Judges the journey. The logs are the app's two launches. <ref.wav> is what the host heard
        at 100%, <app1.wav> what the app heard before it quit and <app2.wav> after it started again,
        <dir> the folder `tracks` wrote.

`check` prints each file's source loudness and each track's heard loudness, `level`, ratio and
first-frame lines, then one line per verdict, `check ok <name>: <detail>` or
`check FAIL <name>: <detail>`. Exit 0 when every check passes.

Loudness is ITU-R BS.1770 integrated loudness, measured by `ffmpeg -filter_complex ebur128` on the
samples as a centered stereo pair, which is how the queue's own meter hears a mono file.
"""
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "scripts"))
from tone import read_wav  # noqa: E402

RATE = 48000
TARGET_LUFS = -18.0
LEVEL = 0.30
LEVEL_TOL = 0.03
FIRST_S = 0.1
FIRST_SLACK = 1.1
SAME_LU = 2.0
APART_DB = 15.0
HEADROOM_DB = 17.0
FRAME_S = 0.01
FLOOR = 3e-4
SQUASH = 2.2
GAP_S = 0.1
MIN_TRACK_S = 3.0
SPEEDS_UP_BY = 0.92

# name, seconds, loudness the file is scaled to (dual mono), seed, chords (root MIDI notes), beat
SONGS = {
    "quiet": (12.0, -34.0, 1, (57, 53, 48, 55), 0.55),
    "loud": (12.0, -16.0, 2, (62, 58, 53, 60), 0.4),
    "fx": (24.0, -26.0, 3, (52, 57, 55, 50), 0.5),
    "after": (12.0, -26.0, 4, (55, 52, 48, 50), 0.45),
}
# what each recording holds, in order
APP1 = ("quiet", "loud", "fx")
PAIRS = (("app1", "quiet", 0, 0), ("app1", "loud", 1, 1), ("app1", "fx", 2, 2), ("app2", "after", 0, 3))
LEVELLED = ("quiet", "loud", "after")


def hz(midi):
    return 440.0 * 2 ** ((midi - 69) / 12)


def pluck(freq, secs, decay, bright):
    t = np.arange(int(secs * RATE)) / RATE
    x = np.zeros_like(t)
    for h in range(1, 7):
        x += np.sin(2 * np.pi * freq * h * t + h) * (bright ** (h - 1)) / h
    return x * np.minimum(1.0, t / 0.003) * np.exp(-t / decay)


def music(secs, seed, chords, beat):
    """Chords struck on the bar, a melody on the beat, a bass, hats and a pad that holds the sound
    between notes. The first event is the loudest, so the first 100 ms holds the track's peak."""
    rng = np.random.default_rng(seed)
    n = int(secs * RATE)
    out = np.zeros(n)

    def add(at, sig, gain):
        i = int(at * RATE)
        if i < n:
            out[i : i + len(sig)] += sig[: n - i] * gain

    bar = beat * 4
    for b in range(int(secs / bar) + 1):
        root = chords[b % len(chords)]
        at = b * bar
        for k, step in enumerate((0, 4, 7, 12)):
            add(at + 0.012 * k, pluck(hz(root + step), bar, 0.9, 0.7), 1.0 if b == 0 else 0.62)
        add(at, pluck(hz(root - 12), bar, 0.5, 0.5), 1.3 if b == 0 else 0.8)
        for beat_i in range(4):
            note = root + (0, 7, 12, 7, 4, 9)[rng.integers(0, 6)] + 12
            add(at + beat_i * beat, pluck(hz(note), beat * 1.5, 0.22, 0.6), 0.5)
            hat = np.diff(rng.standard_normal(int(0.04 * RATE)), prepend=0) * np.exp(-np.arange(int(0.04 * RATE)) / (0.008 * RATE))
            add(at + beat_i * beat + beat / 2, hat, 0.12)
    t = np.arange(n) / RATE
    for b in range(int(secs / bar) + 1):
        i, j = int(b * bar * RATE), min(n, int((b + 1) * bar * RATE))
        tt = t[i:j] - t[i] if j > i else t[i:j]
        out[i:j] += 0.12 * np.sin(2 * np.pi * hz(chords[b % len(chords)]) * tt) * np.minimum(1.0, tt / 0.05)
    out *= np.minimum(1.0, (secs - t) / 0.2)
    out /= np.abs(out).max()
    return np.tanh(SQUASH * out) / np.tanh(SQUASH)


def ffmpeg_lufs(x):
    """Integrated loudness in LUFS of mono samples `x`, heard as a centered stereo pair."""
    pair = np.repeat(np.asarray(x, "<f4")[:, None], 2, axis=1)
    r = subprocess.run(
        ["ffmpeg", "-nostdin", "-nostats", "-hide_banner", "-f", "f32le", "-ar", str(RATE), "-ac", "2", "-i", "pipe:0",
         "-filter_complex", "ebur128", "-f", "null", "-"],
        input=pair.tobytes(), capture_output=True, check=True,
    )
    summary = r.stderr.decode(errors="replace").rsplit("Summary:", 1)[-1]
    m = re.search(r"\bI:\s+(-?[\d.]+|-inf)\s+LUFS", summary)
    if not m:
        raise RuntimeError("ffmpeg ebur128 printed no loudness: " + summary[-300:])
    return float(m.group(1))


def write_wav(path, x):
    import wave

    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(np.round(np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())


def make_tracks(folder):
    """Writes the four songs and returns {name: (loudness, peak)} as they were written."""
    os.makedirs(folder, exist_ok=True)
    made = {}
    for name, (secs, lufs, seed, chords, beat) in SONGS.items():
        x = music(secs, seed, chords, beat)
        x = x * 10 ** ((lufs - ffmpeg_lufs(x)) / 20)
        peak = float(np.abs(x).max())
        assert peak <= 0.98, f"{name} clips at {peak}"
        path = os.path.join(folder, f"stagesound-{name}.wav")
        write_wav(path, x)
        made[name] = (ffmpeg_lufs(read_wav(path)[0]), peak)
    return made


def peak_db(x):
    return 20 * np.log10(max(float(np.abs(x).max()), 1e-9))


def tracks_in(x, rate=RATE):
    """The stretches of sound in `x` as (start, end) sample indices: frames above the floor, a
    silence of GAP_S or more ending one, and a run shorter than MIN_TRACK_S counted as a click."""
    n = int(FRAME_S * rate)
    frames = np.sqrt(np.mean(x[: len(x) // n * n].reshape(-1, n) ** 2, axis=1))
    live = np.flatnonzero(frames > FLOOR)
    out, gap = [], int(GAP_S / FRAME_S)
    for i in live:
        if out and i - out[-1][1] <= gap:
            out[-1][1] = i
        else:
            out.append([i, i])
    return [(a * n, (b + 1) * n) for a, b in out if (b + 1 - a) * FRAME_S >= MIN_TRACK_S]


def rms(x):
    return float(np.sqrt(np.mean(np.square(x)))) if len(x) else 0.0


@dataclass(frozen=True)
class Check:
    name: str
    ok: bool
    detail: str


def lines(log):
    with open(log, errors="replace") as f:
        return [ln[4:] for ln in f.read().splitlines() if ln.startswith("E2E ")]


def field(line, key):
    m = re.search(rf"(?:^| ){key}=(\S*)", line)
    return m.group(1) if m else None


def say(text):
    print(text)


def judge_log(rows):
    """The checks a person could see in the app's window, from the script's own lines."""
    out = []
    tracks = [r for r in rows if r.startswith("TRACK ")]
    seen = [(field(r, "title"), field(r, "slider"), field(r, "pct"), field(r, "saved")) for r in tracks]
    out.append(Check(
        "stagesound the stage bar's slider reads 30 on every song, whoever holds the stage",
        [t for t, *_ in seen] == [f"stagesound-{n}" for n in ("quiet", "loud", "fx", "after")]
        and all(s == "30" and p == "30%" and v == "30" for _, s, p, v in seen)
        and len({field(r, "owner") for r in tracks[:3]}) == 3,
        " | ".join(f"{t} by {field(r, 'owner')} slider={s} {p} saved={v}" for r, (t, s, p, v) in zip(tracks, seen)) or "no TRACK line"))
    first = next((r for r in rows if r.startswith("LEVEL_SET ")), "")
    again = next((r for r in rows if r.startswith("RESTART ")), "")
    out.append(Check(
        "stagesound the level is 30 after the app quits and starts again",
        field(first, "saved") == "30" and field(again, "saved") == "30" and field(again, "settings") == "30"
        and bool(seen) and seen[-1][1:] == ("30", "30%", "30"),
        f"first launch: {first or 'no LEVEL_SET line'}; second launch: {again or 'no RESTART line'}; "
        f"song after it: {' '.join(seen[-1][1:3]) if seen else 'none'}"))
    fx = next((r for r in rows if r.startswith("EFFECTS ")), "")
    out.append(Check(
        "stagesound effects: a guest sets the effects of a song that another member plays, and the room shows them",
        field(fx, "mine") == "false" and field(fx, "button") == "true" and field(fx, "chip") == "Nightcore"
        and field(fx, "speed") == "125" and field(fx, "entry") == "125" and field(fx, "pressed") == "true",
        fx or "no EFFECTS line"))
    return out


def judge(first_log, again_log, ref, app1, app2, folder):
    checks = judge_log(lines(first_log) + lines(again_log))

    def add(name, ok, detail):
        checks.append(Check(name, bool(ok), detail))

    src = {n: read_wav(os.path.join(folder, f"stagesound-{n}.wav"))[0] for n in SONGS}
    loud = {n: ffmpeg_lufs(x) for n, x in src.items()}
    crest = {n: peak_db(x) - loud[n] for n, x in src.items()}
    for n in SONGS:
        say(f"source {n} {loud[n]:.1f} LUFS peak {peak_db(src[n]):.1f} dBFS crest {crest[n]:.1f} dB")
    apart = loud["loud"] - loud["quiet"]
    add("stagesound the two measured songs start far apart and the quiet one can reach the target",
        apart >= APART_DB and crest["quiet"] < HEADROOM_DB,
        f"quiet {loud['quiet']:.1f} LUFS, loud {loud['loud']:.1f} LUFS, {apart:.1f} dB apart (at least {APART_DB:.0f}); "
        f"quiet's peak is {crest['quiet']:.1f} dB over its loudness (under {HEADROOM_DB:.0f})")

    rec = {}
    for name, path in (("ref", ref), ("app1", app1), ("app2", app2)):
        x, rate = read_wav(path)
        assert rate == RATE, f"{path} is {rate} Hz"
        rec[name] = (x, tracks_in(x))
        say(f"found {name} " + " ".join(f"{a / RATE:.1f}-{b / RATE:.1f}s" for a, b in rec[name][1]))
    want = {"ref": 4, "app1": 3, "app2": 1}
    found = {k: len(v[1]) for k, v in rec.items()}
    add("stagesound each recording holds one stretch of sound per song", found == want,
        "found ref/app1/app2 " + "/".join(str(found[k]) for k in want) + " stretches, want " + "/".join(str(want[k]) for k in want))
    if found != want:
        return checks

    seg = {}
    for who, name, i, j in PAIRS:
        a, b = rec[who][1][i]
        r0, r1 = rec["ref"][1][j]
        seg[name] = (rec[who][0][a:b], rec["ref"][0][r0:r1])
    heard = {n: ffmpeg_lufs(seg[n][1]) for n in seg}
    for n in seg:
        say(f"heard {n} in the reference {heard[n]:.1f} LUFS, {len(seg[n][1]) / RATE:.1f} s")
    gap = abs(heard["loud"] - heard["quiet"])
    add("stagesound the quiet and the loud song are heard within 2.0 LU of each other", gap <= SAME_LU,
        f"quiet {heard['quiet']:.1f} LUFS, loud {heard['loud']:.1f} LUFS, {gap:.2f} LU apart (source {apart:.1f} LU); "
        f"each file's target is {TARGET_LUFS:.0f}")

    for n in LEVELLED:
        mine, theirs = seg[n]
        ratio = rms(mine) / rms(theirs)
        say(f"level {n} app {rms(mine):.4f} reference {rms(theirs):.4f} ratio {ratio:.3f}")
        add(f"stagesound level: the app plays {n} at 30% of the stage", abs(ratio - LEVEL) <= LEVEL_TOL,
            f"app RMS {rms(mine):.4f} over reference RMS {rms(theirs):.4f} is {ratio:.3f} (want {LEVEL} +- {LEVEL_TOL})")
        first = float(np.abs(mine[: int(FIRST_S * RATE)]).max())
        top = float(np.abs(theirs).max())
        first_ref = float(np.abs(theirs[: int(FIRST_S * RATE)]).max())
        limit = LEVEL * FIRST_SLACK * top
        say(f"first {n} app {first:.4f} reference track peak {top:.4f} reference first 100 ms {first_ref:.4f}")
        add(f"stagesound first frame: {n} opens at 30% and no louder", first <= limit,
            f"app's first 100 ms peaks at {first:.4f}, at most {limit:.4f} ({LEVEL} x {FIRST_SLACK} x the reference track's peak {top:.4f}); "
            f"the reference's own first 100 ms peaks at {first_ref:.4f}, so {first / first_ref:.2f} of it")
    mine, theirs = seg["fx"]
    say(f"level fx app {rms(mine):.4f} reference {rms(theirs):.4f} ratio {rms(mine) / rms(theirs):.3f}")
    length = len(theirs) / RATE
    add("stagesound effects reach what the room hears: the song plays faster", length <= SPEEDS_UP_BY * SONGS["fx"][0],
        f"the reference plays the {SONGS['fx'][0]:.0f} s song for {length:.1f} s (at most {SPEEDS_UP_BY * SONGS['fx'][0]:.1f} s)")
    return checks


def main(argv):
    if len(argv) == 3 and argv[1] == "tracks":
        for name, (lufs, peak) in make_tracks(argv[2]).items():
            print(f"stagesound-{name}.wav {SONGS[name][0]:.0f} s {lufs:.1f} LUFS peak {peak:.3f}")
        return 0
    if len(argv) == 8 and argv[1] == "check":
        if not shutil.which("ffmpeg"):
            print("check FAIL stagesound measures loudness: ffmpeg is not installed")
            return 1
        checks = judge(*argv[2:])
        for c in checks:
            print(f"check {'ok' if c.ok else 'FAIL'} {c.name}: {c.detail}")
        return 0 if checks and all(c.ok for c in checks) else 1
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))

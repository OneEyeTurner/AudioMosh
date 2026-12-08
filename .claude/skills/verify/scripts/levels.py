#!/usr/bin/env python3
"""levels.py <friend.wav> <app.wav> <chart.png>: journey E's levels, and its chart.
levels.py fixture <out.wav>: E's tone, the five steps below at amplitude 0.5, 48 kHz stereo float.

E's tone app plays five steps, each at its own frequency, so each step can be found in a recording
whatever its delay: 440 Hz at stream volume 1.0, 550 Hz at 0.5, 660 Hz at 0.1, 770 Hz muted, 3 s
each, and 880 Hz at 1.0 again for 5 s, so the last volume change lands well before the tone ends.
`friend.wav` is what `mosh join` received. `app.wav` is the app's own output, recorded from the
null sink's monitor: the level after the app's volume, which is what AudioMosh sent before it
undid that volume.

Prints one line per step, `step=0.5 hz=550 friend=-6.02 app=-12.04`, in dBFS where a full-scale sine
is 0 (`silent` under -90), then `held=1 silent=1 followed=1`: the friend heard every unmuted step
within 0.5 dB of the first and the first within 1 dB of the app at full volume, heard the muted
step as silence, and the app's own output followed its volume within 0.5 dB, so the volume really
changed. Writes a bar chart of both. Exit 0 when all three hold, 1 when one fails or a file cannot
be read. Reads WAV the way tone.py does.
"""
import math
import os
import shutil
import struct
import subprocess
import sys

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tone import read_wav  # noqa: E402

STEPS = [("1.0", 440, 1.0), ("0.5", 550, 0.5), ("0.1", 660, 0.1), ("muted", 770, 0.0), ("1.0 again", 880, 1.0)]
SECS = [3.0, 3.0, 3.0, 3.0, 5.0]  # each step's length in the fixture
WIN = 0.05  # seconds per analysis window
TRIM = 10  # windows dropped at each end of a step, 0.5 s, where the volume may still be changing
GAP = 4  # windows of another label a step's run may bridge, 0.2 s, such as a codec transient
SILENT_DB = -90.0


def windows(x, rate):
    n = int(rate * WIN)
    w = x[: len(x) // n * n].reshape(-1, n)
    t = np.arange(n) / rate
    rms = np.sqrt((w.astype(np.float64) ** 2).mean(axis=1))
    # Each window's amplitude at each step's frequency, and the strongest one when a tone plays.
    amps = np.stack([2 * np.abs(w @ np.exp(-2j * np.pi * hz * t)) / n for _, hz, _ in STEPS], axis=1)
    label = np.where(amps.max(axis=1) > 1e-3, amps.argmax(axis=1), -1)
    return rms, label


def db(rms):
    return SILENT_DB if rms <= 0 else max(SILENT_DB, 20 * math.log10(rms * math.sqrt(2)))


def run_of(label, k):
    """The first and last window of the longest stretch labelled k, bridging gaps of up to GAP
    windows, so a stray window elsewhere does not stretch the step over its neighbours."""
    idx = np.flatnonzero(label == k)
    if not len(idx):
        return None
    breaks = np.flatnonzero(np.diff(idx) > GAP + 1)
    starts, ends = np.r_[idx[0], idx[breaks + 1]], np.r_[idx[breaks], idx[-1]]
    j = int(np.argmax(ends - starts))
    return int(starts[j]), int(ends[j])


def levels(path):
    """dBFS per step, or None when the step is not in the recording."""
    x, rate = read_wav(path)
    rms, label = windows(x, rate)
    runs = {k: r for k in range(len(STEPS)) if (r := run_of(label, k)) is not None}
    out = []
    for k, (name, _, _) in enumerate(STEPS):
        if name == "muted":
            # Muted, the step has no tone to find: it lies between the steps around it.
            if k - 1 not in runs or k + 1 not in runs:
                out.append(None)
                continue
            lo, hi = runs[k - 1][1] + 1, runs[k + 1][0] - 1
        elif k in runs:
            lo, hi = runs[k]
        else:
            out.append(None)
            continue
        seg = rms[lo + TRIM : hi - TRIM + 1]
        out.append(db(float(np.median(seg))) if len(seg) else None)
    return out


def show(v):
    return "missing" if v is None else "silent" if v <= SILENT_DB else f"{v:.2f}"


def chart(path, friend, app):
    """Grouped bars from -40 to 0 dBFS: the app's own output and what the friend heard, per step."""
    w, h, left, top, bottom = 900, 420, 70, 70, 360
    lo, hi = -40.0, 0.0
    y = lambda v: bottom - (min(max(v, lo), hi) - lo) / (hi - lo) * (bottom - top)  # noqa: E731
    draw = []
    text = []
    for d in range(0, -41, -10):
        draw += ["-stroke", "#d0d0d8", "-draw", f"line {left},{y(d):.0f} {w - 20},{y(d):.0f}"]
        text += [("#555555", 13, left - 48, y(d) + 5, f"{d} dB")]
    group = (w - 20 - left) / len(STEPS)
    for k, (name, hz, _) in enumerate(STEPS):
        x0 = left + k * group + group * 0.18
        for j, (vals, color) in enumerate(((app, "#9aa0ad"), (friend, "#8b5cf6"))):
            v = vals[k]
            bx = x0 + j * group * 0.33
            if v is not None and v > SILENT_DB:
                draw += ["-stroke", "none", "-fill", color, "-draw",
                         f"rectangle {bx:.0f},{y(v):.0f} {bx + group * 0.3:.0f},{bottom}"]
            text += [("#222222", 13, bx, (y(v) if v is not None and v > SILENT_DB else bottom) - 6, show(v))]
        text += [("#222222", 14, left + k * group + group * 0.18, bottom + 22, f"volume {name}"),
                 ("#666666", 12, left + k * group + group * 0.18, bottom + 40, f"{hz} Hz")]
    text += [("#111111", 17, left, 28, "E: what a friend hears as the shared app's volume changes"),
             ("#9aa0ad", 14, left, 52, "grey: the app's own output, which AudioMosh sent before"),
             ("#8b5cf6", 14, left + 420, 52, "purple: what the friend hears now")]
    cmd = [shutil.which("convert") or "convert", "-size", f"{w}x{h}", "xc:white"]
    fc = shutil.which("fc-match")
    font = fc and subprocess.run([fc, "-f", "%{file}", "sans"], capture_output=True, text=True).stdout
    if font and os.path.isfile(font):
        cmd += ["-font", font]
    cmd += draw
    for color, size, tx, ty, s in text:
        cmd += ["-stroke", "none", "-fill", color, "-pointsize", str(size), "-annotate", f"+{tx:.0f}+{ty:.0f}", s]
    cmd += ["-strip", path]
    subprocess.run(cmd, check=True)


def fixture(path):
    rate = 48_000
    parts, phase = [], 0.0
    for (_, hz, _), secs in zip(STEPS, SECS):
        t = np.arange(int(rate * secs))
        parts.append(0.5 * np.sin(phase + 2 * np.pi * hz * t / rate))
        phase += 2 * np.pi * hz * len(t) / rate  # no click between steps
    mono = np.concatenate(parts).astype("<f4")
    pcm = np.repeat(mono, 2).tobytes()
    fmt = struct.pack("<HHIIHH", 3, 2, rate, rate * 8, 8, 32)
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt + b"data" + struct.pack("<I", len(pcm)) + pcm
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", len(body)) + body)


def main():
    if sys.argv[1:2] == ["fixture"]:
        fixture(sys.argv[2])
        return 0
    friend_wav, app_wav, png = sys.argv[1:4]
    try:
        friend, app = levels(friend_wav), levels(app_wav)
    except (OSError, AssertionError, ValueError) as e:
        print(f"levels: {e}")
        return 1
    for (name, hz, _), f, a in zip(STEPS, friend, app):
        print(f"step={name.replace(' ', '-')} hz={hz} friend={show(f)} app={show(a)}")
    tones = [k for k, (_, _, vol) in enumerate(STEPS) if vol > 0]
    # Every unmuted step at the first one's level, and the first at the app's own full level, so a
    # friend level off by the same amount at every step fails too.
    held = (
        all(friend[k] is not None for k in tones)
        and app[0] is not None
        and abs(friend[0] - app[0]) <= 1.0
        and all(abs(friend[k] - friend[0]) <= 0.5 for k in tones)
    )
    silent = friend[3] is not None and friend[3] <= SILENT_DB
    followed = all(app[k] is not None for k in tones) and all(
        abs(app[k] - app[0] - 20 * math.log10(STEPS[k][2])) <= 0.5 for k in tones
    )
    print(f"held={int(held)} silent={int(silent)} followed={int(followed)}")
    chart(png, friend, app)
    return 0 if held and silent and followed else 1


if __name__ == "__main__":
    sys.exit(main())

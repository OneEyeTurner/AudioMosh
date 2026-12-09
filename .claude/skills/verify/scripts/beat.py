#!/usr/bin/env python3
"""beat.py: journey G's beat, and the check that the stage bars follow it.

  beat.py make <wav> [--hush <from>:<to>]
      Writes the beat: 180 s of 48 kHz mono. A kick, a mid hit and a hi-hat fall on a 125 ms grid
      in a fixed random pattern, and every fifth 2 s bar rests, so the bars must also fall.
      With --hush, journey G's aliens hear a quiet part and then a loud one. The pattern is the
      same, and a steady bed of noise joins it in four bands it leaves bare (the analyzer's bands
      1, 2, 4 and 5, each clear of its edges, with the lowest band, which counts the onsets, and
      the mid and treble bars' bands left alone), gated off in the rests. The pattern alone sounds in
      so few bands that the mean of the seven band levels is about 0.17, and no hush could take
      0.25 off it. Seconds <from> to <to> then play 16 dB down, with 100 ms raised-cosine fades at
      both ends: the mean falls by about 0.27, from about 0.42 to 0.15 for journey G's 40:75, and keeps above the 0.05
      that the engine's ear counts as sound. test_beat.py measures it.
  beat.py check <wav> <log> [<chart.png>]
      Reads the bar heights from the app's `E2E BEATS` lines and the input's band levels from the
      WAV the app recorded. Finds the offset where they line up best, then prints one line of
      Pearson correlations, bar height against input level, for the bass, mid and treble bars.
      Exits 0 when the bass and treble bars follow their bands with r >= 0.8. Draws the chart
      when matplotlib is installed. The chart never changes the verdict: any failure drawing it
      is said on stderr and skipped.

The input's band levels use the analyzer's bands and scale (crates/mosh-audio/src/levels.rs): a
50 ms Hann window every 10 ms, each band's power in dB, -50 to -10 dB mapped onto 0 to 1. Unlike
the bars, they have no attack or fall. Both sides are floored at the bars' resting height, 0.08,
because a bar never shows less.
"""
import os
import re
import sys

import numpy as np

# Import tone.py beside this file without leaving a __pycache__ in the repo.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tone import read_wav  # noqa: E402

RATE = 48000
EDGES = [20, 88, 194, 426, 937, 2062, 4537, 16000]
FLOOR_DB, FULL_DB = -50.0, -10.0
REST = 0.08  # FLOOR in app/src/lib/levels.ts
HOP_S = 0.01
WINDOW_S = 0.05
SHOWN = [(0, "Bass bar", "20–88 Hz"), (3, "Mid bar", "426–937 Hz"), (6, "Treble bar", "4.5–16 kHz")]
PASS_R = 0.8
SECONDS = 180  # the beat's length: C's and G's late guests read 3:00 on the line
HUSH_DB = -16.0  # the hushed span's gain; the mean band level falls by more than 0.25 (test_beat.py)
BED_DB = -11.0  # the bed's level in each band it fills, before the hush, in the analyzer's dB
BED_GAIN = 1.0  # calibrated against input_levels: each band of the bed reads BED_DB there
BED_BANDS = [(125, 175), (260, 360), (1150, 1850), (2400, 3600)]  # Hz, inside the analyzer's bands 1, 2, 4 and 5, clear of their edges
HUSH_FADE_S = 0.1  # a fade this slow puts no click in the band levels for the engine to count as an onset


def hush_gain(n, hush):
    """The gain of each of `n` samples, 1 but for the span `hush` = (from, to) in seconds and its fades."""
    g = np.ones(n)
    a, b = (round(t * RATE) for t in hush)
    fade = round(HUSH_FADE_S * RATE)
    low = 10 ** (HUSH_DB / 20)
    g[a:b] = low
    ramp = 0.5 + 0.5 * np.cos(np.pi * np.arange(fade) / fade)  # 1 down to 0
    g[a - fade : a] = low + (1 - low) * ramp
    g[b : b + fade] = low + (1 - low) * (1 - ramp)
    return g


def bed(n):
    """Steady noise in BED_BANDS at BED_DB per band, off in the pattern's rests, as `n` floats."""
    rng = np.random.default_rng(11)
    spec = np.fft.rfft(rng.standard_normal(n))
    f = np.fft.rfftfreq(n, 1 / RATE)
    shape = np.zeros_like(f)
    for lo, hi in BED_BANDS:  # the same power in each band, whatever its width
        shape[(f >= lo) & (f < hi)] = 1 / np.sqrt(hi - lo)
    noise = np.fft.irfft(spec * shape, n)
    noise *= 10 ** (BED_DB / 20) * BED_GAIN / noise.std()
    gate, step, edge = np.ones(n), RATE // 8, RATE // 20
    ramp = 0.5 + 0.5 * np.cos(np.pi * np.arange(edge) / edge)  # 1 down to 0
    for k in range(n // step - 8):
        if (k // 16) % 5 == 4:
            a, b = k * step, (k + 1) * step
            gate[a:b] = 0
            if k % 16 == 0:
                gate[a - edge : a] = ramp
            if k % 16 == 15:
                gate[b : b + edge] = 1 - ramp
    return noise * gate


def render(hush=None):
    """The beat as floats in [-1, 1]; `hush` is (from, to) in seconds, or None for the plain beat."""
    rng = np.random.default_rng(7)
    n, step = RATE * SECONDS, RATE // 8

    def env(seconds, tau):
        t = np.arange(int(RATE * seconds)) / RATE
        return t, np.exp(-t / tau)

    t, e = env(0.5, 0.2)
    kick = e * np.sin(2 * np.pi * np.cumsum(50 + 60 * np.exp(-t / 0.03)) / RATE)
    t, e = env(0.4, 0.15)
    mid = 0.7 * e * np.sin(2 * np.pi * 640 * t)
    t, e = env(0.3, 0.1)
    spec = np.fft.rfft(rng.standard_normal(len(t)))
    f = np.fft.rfftfreq(len(t), 1 / RATE)
    spec[(f < 6000) | (f > 12000)] = 0
    hat = np.fft.irfft(spec, len(t))
    hat = 0.4 * e * hat / np.sqrt(np.mean(hat**2))
    x = np.zeros(n)
    for k in range(n // step - 8):
        draw = rng.random(3)
        if (k // 16) % 5 == 4:
            continue
        for sound, p, d in ((kick, 0.3, draw[0]), (mid, 0.2, draw[1]), (hat, 0.35, draw[2])):
            if d < p:
                x[k * step : k * step + len(sound)] += sound
    if hush is not None:
        x += bed(n)
    x *= 0.9 / np.abs(x).max()
    if hush is not None:
        x *= hush_gain(n, hush)
    return x


def make(path, hush=None):
    import wave

    x = render(hush)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes((x * 32767).astype("<i2").tobytes())


def input_levels(x, rate):
    """The level of each band every 10 ms, shape (frames, 7), as the analyzer measures it at once."""
    n, hop = round(rate * WINDOW_S), round(rate * HOP_S)
    w = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(n) / n)
    bins = [min(max(int(np.ceil(hz * n / rate)), 1), n // 2 + 1) for hz in EDGES]
    frames = np.lib.stride_tricks.sliding_window_view(x, n)[::hop]
    power = np.abs(np.fft.rfft(frames * w, axis=1)) ** 2 * 32 / (3 * n * n)
    band = np.stack([power[:, bins[b] : bins[b + 1]].sum(axis=1) for b in range(7)], axis=1)
    db = 10 * np.log10(np.maximum(band, 1e-12))
    return np.clip((db - FLOOR_DB) / (FULL_DB - FLOOR_DB), 0, 1)


def bar_heights(log):
    """The sampled bar heights on a 10 ms grid, shape (frames, 7), from the E2E BEATS lines."""
    t, h = [], []
    with open(log, encoding="utf-8", errors="replace") as f:
        lines = f.readlines()
    for line in lines:
        if not line.startswith("E2E BEATS "):
            continue
        for s in line.split(" ", 2)[2].strip().split(";"):
            m = re.fullmatch(r"(\d+):([\d.,]+)", s)
            if m and len(v := [float(a) for a in m.group(2).split(",")]) == 7:
                t.append(int(m.group(1)) / 1000)
                h.append(v)
    if len(t) < 2:
        return np.zeros((0, 7)), 0
    t, h = np.array(t), np.array(h)
    grid = np.arange(t[0], t[-1], HOP_S)
    return np.stack([np.interp(grid, t, h[:, b]) for b in range(7)], axis=1), len(t)


def pearson(a, b):
    a, b = a - a.mean(), b - b.mean()
    d = np.sqrt((a * a).sum() * (b * b).sum())
    return float((a * b).sum() / d) if d > 0 else 0.0


def line_up(bars, levels):
    """The offset into `levels`, in frames, where the shown bands correlate best with `bars`."""
    cols = [b for b, _, _ in SHOWN]
    m, best, at = len(bars), -2.0, 0
    flat = bars[:, cols].ravel()
    for o in range(len(levels) - m + 1):
        r = pearson(flat, levels[o : o + m, cols].ravel())
        if r > best:
            best, at = r, o
    return at


def chart(path, bars, levels, rs, r_all):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    ink, ink2, grid, surface, blue, gray = "#191919", "#666666", "#e6e6e6", "#ffffff", "#257de0", "#9c9c9c"
    t = np.arange(len(bars)) * HOP_S
    fig, axes = plt.subplots(len(SHOWN), 1, figsize=(9, 5.4), dpi=100, sharex=True, facecolor=surface)
    fig.suptitle(f"The stage bars follow the beat: r = {r_all:.2f}", x=0.06, y=0.985, ha="left", color=ink, fontsize=13)
    for ax, (b, name, hz), r in zip(axes, SHOWN, rs):
        ax.set_facecolor(surface)
        ax.plot(t, levels[:, b], color=gray, lw=1.5, label="Input level in the band, from the WAV the app recorded")
        ax.plot(t, bars[:, b], color=blue, lw=2, label="Bar height on screen")
        ax.set_ylim(0, 1.05)
        ax.set_yticks([0, 0.5, 1])
        ax.set_xlim(t[0], t[-1])
        ax.grid(axis="y", color=grid, lw=0.8)
        ax.tick_params(colors=ink2, labelsize=9, length=0)
        for s in ax.spines.values():
            s.set_visible(False)
        ax.text(0.0, 1.04, f"{name}, {hz}   r = {r:.2f}", transform=ax.transAxes, color=ink, fontsize=10, va="bottom")
    axes[-1].set_xlabel("Seconds", color=ink2, fontsize=9)
    fig.tight_layout(rect=(0, 0, 1, 0.935))
    handles, labels = axes[0].get_legend_handles_labels()
    fig.legend(handles, labels, loc="upper left", bbox_to_anchor=(0.055, 0.945), ncol=2, frameon=False, fontsize=9, labelcolor=ink2)
    fig.savefig(path, facecolor=surface)


def check(wav, log, out=None):
    x, rate = read_wav(wav)
    levels = np.maximum(input_levels(x, rate), REST)
    bars, samples = bar_heights(log)
    seconds = len(bars) * HOP_S
    if samples < 300 or len(levels) < len(bars) or seconds < 5:
        print(f"too little to compare: samples={samples} seconds={seconds:.1f} wav_seconds={len(x) / rate:.1f}")
        return 1
    at = line_up(bars, levels)
    levels = levels[at : at + len(bars)]
    rs = [pearson(bars[:, b], levels[:, b]) for b, _, _ in SHOWN]
    r_all = pearson(bars[:, [b for b, _, _ in SHOWN]].ravel(), levels[:, [b for b, _, _ in SHOWN]].ravel())
    note = ""
    if out:
        # Whatever goes wrong drawing the chart (no matplotlib, a bad font, a full disk), the verdict
        # below is about the bars, not the picture.
        try:
            chart(out, bars, levels, rs, r_all)
        except ImportError:
            note = " chart=skipped(no matplotlib)"
        except Exception as e:  # noqa: BLE001
            print(f"beat.py: the chart was skipped, the verdict is unchanged: {type(e).__name__}: {e}", file=sys.stderr)
            note = " chart=skipped(failed)"
    print(
        f"r={r_all:.2f} bass={rs[0]:.2f} mid={rs[1]:.2f} treble={rs[2]:.2f} "
        f"samples={samples} seconds={seconds:.1f} offset_s={at * HOP_S:.2f}{note}"
    )
    return 0 if rs[0] >= PASS_R and rs[2] >= PASS_R else 1


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "make":
        make(sys.argv[2])
        return 0
    if len(sys.argv) == 5 and sys.argv[1] == "make" and sys.argv[3] == "--hush":
        m = re.fullmatch(r"(\d+(?:\.\d+)?):(\d+(?:\.\d+)?)", sys.argv[4])
        if not m or not HUSH_FADE_S <= float(m[1]) < float(m[2]) <= SECONDS - HUSH_FADE_S:
            print(f"beat.py: --hush wants <from>:<to> seconds with room for a fade each side, inside the {SECONDS} s", file=sys.stderr)
            return 2
        make(sys.argv[2], (float(m[1]), float(m[2])))
        return 0
    if len(sys.argv) in (4, 5) and sys.argv[1] == "check":
        return check(*sys.argv[2:])
    print(__doc__.strip().splitlines()[0], file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())

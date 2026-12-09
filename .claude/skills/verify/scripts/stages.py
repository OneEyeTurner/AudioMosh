#!/usr/bin/env python3
"""stages.py [elected] <timeline.json> <join.wav> <chart.png>: journey H's stage timeline, or with
`elected` journey M's, and its chart.
stages.py fixture <dir>: H's two queued tracks, h-one.wav (440 Hz) and h-two.wav (660 Hz), TRACK_S
seconds each at amplitude 0.5, 48 kHz stereo float. L queues the same two.

In H the app (ada) shares a 523 Hz tone and holds the stage. A `mosh join` peer (guest) queues the
two tracks, and ada puts the guest's queue on stage in Open mode. `timeline.json` is the app's view
of who held the stage: `[[ms, "member:source" | "none" | "end"], ...]`, one entry per change, counted from
ada's share, and "end" when sampling stopped. `join.wav` is what the guest heard on the stage.

Prints `timeline=0:0,1:255,none,0:0 held=6.62 free=5.80 heard=523,440,660,523 track1=3.00
track2=3.00 gap=0.05 silent=5.75`, in seconds, then `ok=1` when the stage went from ada to the
guest's queue, was left empty for at least FREE_MIN_S although ada's share stayed live, and went
back to ada; the guest heard both tracks in order and in full, at most GAP_MAX_S apart, then
silence, then ada. The guest takes the stage within its first 200 ms of jitter buffer, so ada
before its turn is drawn when heard and not required. Writes a two-lane chart of both. Exit 0 when ok, 1 when not or a file cannot be
read. Reads WAV the way tone.py does.

In L the room is in Elected mode. The guest's queue wins the vote over ada's share, so ada's share
gives the stage to it. When the queue runs out, the stage falls straight back to ada's share, the
next most voted: the timeline goes 0:0,1:255,0:0, and the guest hears ada at most FALL_MAX_S after
its second track.
"""
import json
import os
import shutil
import struct
import subprocess
import sys

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tone import read_wav  # noqa: E402

ADA, ONE, TWO = 523, 440, 660
TONES = [ADA, ONE, TWO]
TRACK_S = 3.0  # each queued track's length
WIN = 0.05  # seconds per analysis window
GAP = 4  # windows of another label a run may bridge, 0.2 s, such as a codec transient
TRACK_TOL_S = 0.3  # a track heard in full: within this of TRACK_S
GAP_MAX_S = 0.5  # the most silence between the guest's two tracks
FREE_MIN_S = 1.0  # the least time the stage stayed free with ada's share live
FALL_MAX_S = 1.5  # in L, the most silence between the guest's last track and ada's share

# What each journey's stage must do. H leaves the stage free after the queue; L falls to the next vote.
JOURNEYS = {
    "open": {
        "want": ["0:0", "1:255", "none", "0:0"],
        "title": "H: a personal queue on stage in Open mode, then a free stage",
        "story": "until ada took it from the spotlight toast.",
    },
    "elected": {
        "want": ["0:0", "1:255", "0:0"],
        "title": "M: a queue wins the vote in Elected mode, then falls to the next vote",
        "story": "and ada's share, the next most voted, took the stage back when the queue ran out.",
    },
}


def timeline(path):
    """The stage's holders as (start s, end s, holder), from the first holder on. A leading "none" is
    the moment before ada's share took the stage, and the last entry must be "end"."""
    raw = json.load(open(path))
    assert raw and raw[-1][1] == "end", "the timeline has no end"
    pts = [(ms / 1000, who) for ms, who in raw]
    while pts and pts[0][1] == "none":
        pts.pop(0)
    return [(t, pts[i + 1][0], who) for i, (t, who) in enumerate(pts[:-1])]


def labels(path):
    """Each window's strongest of H's tones, or -1 for silence, and the window length in seconds."""
    x, rate = read_wav(path)
    n = int(rate * WIN)
    w = x[: len(x) // n * n].reshape(-1, n).astype(np.float64)
    t = np.arange(n) / rate
    amps = np.stack([2 * np.abs(w @ np.exp(-2j * np.pi * hz * t)) / n for hz in TONES], axis=1)
    return np.where(amps.max(axis=1) > 1e-3, amps.argmax(axis=1), -1)


def runs(label, k):
    """Stretches labelled k as (first, last) windows, bridging gaps of up to GAP windows."""
    idx = np.flatnonzero(label == k)
    if not len(idx):
        return []
    breaks = np.flatnonzero(np.diff(idx) > GAP + 1)
    return list(zip(np.r_[idx[0], idx[breaks + 1]].tolist(), np.r_[idx[breaks], idx[-1]].tolist()))


def longest(rs):
    return max(rs, key=lambda r: r[1] - r[0]) if rs else None


def heard(label):
    """The runs H should hear, in order, as {name: (first, last)}: ada before the guest's turn, the
    two tracks, and ada after it. A missing one is left out."""
    out = {}
    one, two = longest(runs(label, 1)), longest(runs(label, 2))
    if one:
        out["one"] = one
    if two:
        out["two"] = two
    ada = runs(label, 0)
    if one and (before := [r for r in ada if r[1] < one[0]]):
        out["before"] = before[-1]
    last = two or one
    if last and (after := [r for r in ada if r[0] > last[1]]):
        out["after"] = after[0]
    return out


def secs(windows):
    return round(max(windows, 0) * WIN, 2)


def measure(segs, h, journey="open"):
    """The printed numbers, None where a part is missing."""
    want = JOURNEYS[journey]["want"]
    holders = [who for _, _, who in segs]
    dur = {}
    for k, who in enumerate(want[1:-1], 1):
        if holders[: len(want)] == want:
            dur[who] = round(segs[k][1] - segs[k][0], 2)
    order = [n for n in ("before", "one", "two", "after") if n in h]
    order.sort(key=lambda n: h[n][0])
    m = {
        "timeline": ",".join(holders),
        "held": dur.get("1:255"),
        "free": dur.get("none"),
        "heard": ",".join(str({"before": ADA, "one": ONE, "two": TWO, "after": ADA}[n]) for n in order),
        "track1": secs(h["one"][1] - h["one"][0] + 1) if "one" in h else None,
        "track2": secs(h["two"][1] - h["two"][0] + 1) if "two" in h else None,
        "gap": secs(h["two"][0] - h["one"][1] - 1) if "one" in h and "two" in h else None,
        "silent": secs(h["after"][0] - h["two"][1] - 1) if "two" in h and "after" in h else None,
    }
    if journey == "elected":
        del m["free"]
    ok = (
        holders == want
        and order[-3:] == ["one", "two", "after"]
        and order[:-3] in ([], ["before"])
        and all(abs(m[k] - TRACK_S) <= TRACK_TOL_S for k in ("track1", "track2"))
        and m["gap"] <= GAP_MAX_S
        and (
            m["silent"] <= FALL_MAX_S
            if journey == "elected"
            else m["free"] >= FREE_MIN_S and m["silent"] >= FREE_MIN_S
        )
    )
    return m, ok


def chart(path, segs, h, m, journey="open"):
    """Two lanes on the app's clock: who held the stage, and what the guest heard, aligned on the
    start of the guest's queue turn and of its first track. Both end where the timeline ends, and a
    segment too narrow for its label leaves it to the key below."""
    w, ht, left, right = 900, 330, 120, 20
    blue, orange, ink, ink2, rule = "#257de0", "#f47230", "#191919", "#666666", "#d0d0d8"
    turn = next((a for a, _, who in segs if who == "1:255"), None)
    shift = turn - h["one"][0] * WIN if turn is not None and "one" in h else None
    span = max([b for _, b, _ in segs] + [1.0])
    x = lambda s: left + s / span * (w - left - right)  # noqa: E731
    draw, text = [], []
    lanes = [(110, "Stage", "who holds it"), (200, "Guest heard", "on the stage")]
    for tick in range(0, int(span) + 1, 2):
        draw += ["-stroke", rule, "-draw", f"line {x(tick):.0f},92 {x(tick):.0f},244"]
        text += [(ink2, 12, x(tick) - 8, 262, f"{tick} s")]
    for y, name, sub in lanes:
        text += [(ink, 14, 16, y + 20, name), (ink2, 12, 16, y + 36, sub)]

    def bar(y, a, b, fill, label):
        # A 2 px surface gap between neighbours, 4 px rounded ends.
        a, b = max(a, 0.0), min(b, span)
        if b <= a:
            return
        x0, x1 = x(a) + 1, x(b) - 1
        if fill:
            draw.extend(["-stroke", "none", "-fill", fill, "-draw", f"roundrectangle {x0:.0f},{y + 4} {x1:.0f},{y + 40} 4,4"])
        else:
            draw.extend(["-fill", "none", "-stroke", ink2, "-strokewidth", "1", "-draw",
                         f"stroke-dasharray 5 4 roundrectangle {x0:.0f},{y + 4} {x1:.0f},{y + 40} 4,4"])
        if x1 - x0 >= 7 * len(label):
            text.append((ink, 12, x0 + 4, y - 2, label))

    names = {"0:0": (blue, "ada's tone"), "1:255": (orange, "guest's queue"), "none": (None, "free")}
    for a, b, who in segs:
        fill, label = names.get(who, ("#9aa0ad", who))
        bar(lanes[0][0], a, b, fill, label + (f" {b - a:.1f} s" if who == "none" else ""))
    if shift is not None:
        y = lanes[1][0]
        for n, fill, label in (("before", blue, "523 Hz"), ("one", orange, "440 Hz, track 1"),
                               ("two", orange, "660 Hz, track 2"), ("after", blue, "523 Hz")):
            if n in h:
                bar(y, h[n][0] * WIN + shift, (h[n][1] + 1) * WIN + shift, fill, label)
        if "two" in h and "after" in h:
            bar(y, (h["two"][1] + 1) * WIN + shift, h["after"][0] * WIN + shift, None, f"silence {m['silent']:.1f} s")
    gap = "missing" if m["gap"] is None else f"{m['gap']:.2f} s"
    if journey == "elected":
        fall = "missing" if m["silent"] is None else f"{m['silent']:.2f} s"
        line = f"Gap between the guest's two tracks: {gap}. Silence before ada's share: {fall},"
    else:
        free = "missing" if m["free"] is None else f"{m['free']:.1f} s"
        line = f"Gap between the guest's two tracks: {gap}. Stage free for {free} while ada's share stayed live,"
    text += [(ink, 17, 16, 28, JOURNEYS[journey]["title"]),
             (ink2, 13, 16, 50, line),
             (ink2, 13, 16, 68, JOURNEYS[journey]["story"]),
             (ink2, 12, 16, 300, "Seconds from ada's share. The lower lane is aligned on the start of the guest's first track."),
             (ink2, 12, 16, 318, "Blue: ada's 523 Hz tone. Orange: the guest's queue. Dashed: nothing on stage.")]
    cmd = [shutil.which("convert") or "convert", "-size", f"{w}x{ht}", "xc:white"]
    fc = shutil.which("fc-match")
    font = fc and subprocess.run([fc, "-f", "%{file}", "sans"], capture_output=True, text=True).stdout
    if font and os.path.isfile(font):
        cmd += ["-font", font]
    cmd += draw
    for color, size, tx, ty, s in text:
        cmd += ["-stroke", "none", "-fill", color, "-pointsize", str(size), "-annotate", f"+{tx:.0f}+{ty:.0f}", s]
    cmd += ["-strip", path]
    subprocess.run(cmd, check=True)


def write_tone(path, hz, secs):
    rate = 48_000
    mono = (0.5 * np.sin(2 * np.pi * hz * np.arange(int(rate * secs)) / rate)).astype("<f4")
    pcm = np.repeat(mono, 2).tobytes()
    fmt = struct.pack("<HHIIHH", 3, 2, rate, rate * 8, 8, 32)
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt + b"data" + struct.pack("<I", len(pcm)) + pcm
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", len(body)) + body)


def main():
    if sys.argv[1:2] == ["fixture"]:
        write_tone(os.path.join(sys.argv[2], "h-one.wav"), ONE, TRACK_S)
        write_tone(os.path.join(sys.argv[2], "h-two.wav"), TWO, TRACK_S)
        return 0
    args = sys.argv[1:]
    journey = args.pop(0) if args[:1] == ["elected"] else "open"
    tl, wav, png = args[:3]
    try:
        segs, h = timeline(tl), heard(labels(wav))
    except (OSError, AssertionError, ValueError, TypeError, IndexError) as e:
        print(f"stages: {e}")
        return 1
    m, ok = measure(segs, h, journey)
    print(" ".join(f"{k}={'missing' if v is None else f'{v:.2f}' if isinstance(v, float) else v}" for k, v in m.items()))
    print(f"ok={int(ok)}")
    chart(png, segs, h, m, journey)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

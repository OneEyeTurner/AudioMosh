#!/usr/bin/env python3
"""multi.py <app.log> <app.wav> <bo.wav> <cy.wav> <chart.png>: journey M's levels, and its chart.

In M the app (ada) hosts a Multi room and records what it hears. Two `mosh join` peers, bo sharing
`tone:440` and cy sharing `tone:660`, each hold a seat and record the stage. Then the app, as host,
sets bo's seat level to 25%, which everyone hears, and sets Your level to 50%, which only the app
hears. Each recording holds the two tones at some level in each of three stretches of time:

    before     both seats play at 100%
    seat       bo's seat level is 25%
    yours      Your level is 50% as well

The data is `Recording` (one per WAV: each tone's level in dBFS per 100 ms window, and the epoch
second its clock began, which is the file's birth time) and `Steps` (the epoch seconds the app's
`STEPS` line reports). `verdict` is the one pure function from them to the checks: it reads no file
and no clock. A tone's level in a stretch is the median of its windows there, leaving out the
stretch's first MARGIN_AFTER_S, where the drag that makes the step is still on its way and the
room's message reaches every mixer, and its last MARGIN_BEFORE_S, where the next drag may begin.

Prints each recording's levels, `level bo 660 before=-12.04 seat=-12.05 yours=-12.01`, then one line
per check, `check ok <name>: <detail>` or `check FAIL <name>: <detail>`. Exit 0 when every check
passes. The chart, drawn after the verdict with ImageMagick, never changes it. Reads WAV the way
tone.py does.
"""
import os
import shutil
import statistics
import subprocess
import sys
from dataclasses import dataclass

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tone import read_wav  # noqa: E402

BO, CY = 440, 660  # what each peer shares
TONES = (BO, CY)
WIN_S = 0.1  # seconds per level window
FLOOR_DB = -120.0  # a window with no tone at all
MARGIN_AFTER_S = 2.0  # after a step begins: the drag lasts 0.5 s, then the message reaches every mixer and the level settles
MARGIN_BEFORE_S = 0.3  # before the next step: it may already be on its way
HEARD_DB = -40.0  # a tone at least this loud is heard
ABSENT_DB = -70.0  # a tone at most this loud is not there
TOL_DB = 1.5
SEAT_DROP_DB = 20 * np.log10(0.25)  # bo's seat at 25%: -12.04
YOURS_DROP_DB = 20 * np.log10(0.5)  # Your level at 50%: -6.02
PHASES = ("before", "seat", "yours")
POSS = {"app": "the app's", "bo": "bo's", "cy": "cy's"}


@dataclass(frozen=True)
class Recording:
    start_s: float  # epoch seconds at which window 0 began
    db: dict  # tone Hz -> dBFS of each WIN_S window, in order


@dataclass(frozen=True)
class Steps:
    """Epoch seconds the app reported."""

    seated_s: float  # both seats are on stage and have been playing for a while
    level_s: float  # the drag of bo's seat level slider to 25% began
    yours_s: float  # the drag of the Your level slider to 50% began
    end_s: float  # the last stretch is over


@dataclass(frozen=True)
class Check:
    name: str
    ok: bool
    detail: str


def stretches(steps):
    """Each phase's (from, to) in epoch seconds, margins applied."""
    cuts = [steps.seated_s, steps.level_s, steps.yours_s, steps.end_s]
    return {
        p: (a + (0.5 if p == "before" else MARGIN_AFTER_S), b - MARGIN_BEFORE_S)
        for p, a, b in zip(PHASES, cuts, cuts[1:])
    }


def level(rec, hz, span):
    """The median dBFS of tone `hz` in `rec` over the epoch seconds `span`, or None with no window there."""
    lo, hi = span
    vals = [v for i, v in enumerate(rec.db[hz]) if lo <= rec.start_s + i * WIN_S and rec.start_s + (i + 1) * WIN_S <= hi]
    return statistics.median(vals) if vals else None


def levels(recs, steps):
    """{recording: {hz: {phase: dB or None}}}."""
    spans = stretches(steps)
    return {n: {hz: {p: level(r, hz, spans[p]) for p in PHASES} for hz in TONES} for n, r in recs.items()}


def show(v):
    return "missing" if v is None else f"{v:.2f}"


def verdict(recs, steps):
    """The checks of journey M. `recs` maps "app", "bo" and "cy" to their Recording."""
    lv = levels(recs, steps)
    out = []

    def have(*cells):
        return all(c is not None for c in cells)

    def heard(who, hz):
        return lv[who][hz]["before"]

    def silent(who, hz):
        return all(v is not None and v <= ABSENT_DB for v in lv[who][hz].values())

    def step(who, hz, a, b):
        """The change in dB from phase `a` to phase `b`, or None when a stretch has no level."""
        x, y = lv[who][hz][a], lv[who][hz][b]
        return None if x is None or y is None else y - x

    def near(want, who, hz, a, b):
        d = step(who, hz, a, b)
        return d is not None and abs(d - want) <= TOL_DB

    def add(name, ok, detail):
        out.append(Check(name, bool(ok), detail))

    for who, own, other in (("bo", BO, CY), ("cy", CY, BO)):
        add(
            f"{who} hears the other seat's {other} Hz and not its own {own} Hz",
            have(heard(who, other)) and heard(who, other) >= HEARD_DB and silent(who, own),
            f"{other} Hz {show(heard(who, other))} dB (at least {HEARD_DB:.0f}), "
            f"{own} Hz {','.join(show(v) for v in lv[who][own].values())} dB (at most {ABSENT_DB:.0f})",
        )
    add(
        "the app hears both seats at 100%",
        have(heard("app", BO), heard("app", CY)) and min(heard("app", BO), heard("app", CY)) >= HEARD_DB,
        f"{BO} Hz {show(heard('app', BO))} dB, {CY} Hz {show(heard('app', CY))} dB (at least {HEARD_DB:.0f})",
    )
    for who, hz in (("app", BO), ("cy", BO)):
        d = step(who, hz, "before", "seat")
        add(
            f"bo's seat level at 25% takes {BO} Hz down {-SEAT_DROP_DB:.1f} dB in {POSS[who]} recording",
            near(SEAT_DROP_DB, who, hz, "before", "seat"),
            f"{'missing' if d is None else f'{d:+.2f}'} dB, want {SEAT_DROP_DB:+.1f} within {TOL_DB}",
        )
    for who, hz in (("app", CY), ("bo", CY)):
        d = step(who, hz, "before", "seat")
        add(
            f"{CY} Hz does not change in {POSS[who]} recording when bo's seat level moves",
            near(0.0, who, hz, "before", "seat"),
            f"{'missing' if d is None else f'{d:+.2f}'} dB, want 0 within {TOL_DB}",
        )
    for hz in TONES:
        d = step("app", hz, "seat", "yours")
        add(
            f"Your level at 50% takes {hz} Hz down {-YOURS_DROP_DB:.1f} dB in {POSS['app']} recording",
            near(YOURS_DROP_DB, "app", hz, "seat", "yours"),
            f"{'missing' if d is None else f'{d:+.2f}'} dB, want {YOURS_DROP_DB:+.1f} within {TOL_DB}",
        )
    for who, hz in (("bo", CY), ("cy", BO)):
        d = step(who, hz, "seat", "yours")
        add(
            f"Your level does not change what {who} hears",
            near(0.0, who, hz, "seat", "yours"),
            f"{hz} Hz {'missing' if d is None else f'{d:+.2f}'} dB, want 0 within {TOL_DB}",
        )
    return out


def window_levels(x, rate):
    """Each tone's dBFS per WIN_S window of mono samples `x`: a Hann-windowed single-bin DFT, so a
    full-scale sine reads 0 dB and a tone 220 Hz away leaks under -90 dB."""
    n = int(rate * WIN_S)
    w = x[: len(x) // n * n].reshape(-1, n).astype(np.float64)
    hann = np.hanning(n)
    t = np.arange(n) / rate
    out = {}
    for hz in TONES:
        amp = 2 * np.abs((w * hann) @ np.exp(-2j * np.pi * hz * t)) / hann.sum()
        out[hz] = np.maximum(20 * np.log10(np.maximum(amp, 1e-12)), FLOOR_DB).tolist()
    return out


def birth_s(path):
    """The epoch second the file was created, which is when its WAV clock began (to a few ms)."""
    r = subprocess.run(["stat", "-c", "%.9W", path], capture_output=True, text=True, check=True)
    t = float(r.stdout)
    assert t > 0, f"the file system keeps no birth time for {os.path.basename(path)}"
    return t


def recording(path):
    x, rate = read_wav(path)
    return Recording(birth_s(path), window_levels(x, rate))


def parse_steps(text):
    """The app's `E2E STEPS seated=<ms> level=<ms> yours=<ms> end=<ms>` line, in epoch milliseconds."""
    for line in text.splitlines():
        if line.startswith("E2E STEPS "):
            kv = dict(p.split("=") for p in line.split()[2:])
            return Steps(*(int(kv[k]) / 1000 for k in ("seated", "level", "yours", "end")))
    raise AssertionError("the app reported no STEPS line")


def chart(path, recs, steps):
    """Three panels, one per recording: each tone's level over time, in dBFS, with the steps marked."""
    w, ph, left, right, top = 900, 165, 70, 20, 78
    lo, hi = -60.0, 0.0
    colors = {BO: "#f47230", CY: "#257de0"}
    ink, ink2, rule = "#191919", "#666666", "#d0d0d8"
    t0, t1 = steps.seated_s - 2, steps.end_s + 1
    x = lambda s: left + (s - t0) / (t1 - t0) * (w - left - right)  # noqa: E731
    h = top + 3 * ph + 40
    draw, text = [], []
    names = {"app": "ada, the app", "bo": "bo, shares 440 Hz", "cy": "cy, shares 660 Hz"}
    for k, who in enumerate(("app", "bo", "cy")):
        y0 = top + k * ph  # the panel's top
        y = lambda v, y0=y0: y0 + 30 + (hi - min(max(v, lo), hi)) / (hi - lo) * (ph - 66)  # noqa: E731
        text += [(ink, 14, 8, y0 + 12, names[who])]
        for d in (0, -20, -40, -60):
            draw += ["-stroke", rule, "-strokewidth", "1", "-fill", "none", "-draw", f"line {left},{y(d):.0f} {w - right},{y(d):.0f}"]
            text += [(ink2, 11, 40, y(d) + 4, f"{d}")]
        for hz in TONES:
            pts = [
                f"{x(recs[who].start_s + (i + 0.5) * WIN_S):.1f},{y(v):.1f}"
                for i, v in enumerate(recs[who].db[hz])
                if t0 <= recs[who].start_s + i * WIN_S <= t1
            ]
            if len(pts) > 1:
                draw += ["-stroke", colors[hz], "-strokewidth", "1.6", "-fill", "none", "-draw", "polyline " + " ".join(pts)]
        for s in (steps.level_s, steps.yours_s):
            draw += ["-stroke", ink2, "-strokewidth", "1", "-fill", "none", "-draw", f"stroke-dasharray 4 3 line {x(s):.0f},{y0 + 22} {x(s):.0f},{y(lo):.0f}"]
    text += [
        (ink, 17, 16, 26, "M: what each member hears of the two seats, in dBFS"),
        (ink2, 13, 16, 46, "Orange: 440 Hz, bo's seat. Blue: 660 Hz, cy's seat. A tone under -60 dB is off the chart."),
        (ink2, 13, 16, 64, f"Dashed lines: the host sets bo's seat to 25% (all but bo hear {SEAT_DROP_DB:.0f} dB), then Your level to 50% (only the app hears {YOURS_DROP_DB:.0f} dB)."),
    ]
    for s, label in ((steps.level_s, "bo's seat 25%"), (steps.yours_s, "Your level 50%")):
        text += [(ink2, 11, x(s) + 4, top + 3 * ph + 6, label)]
    for tick in range(0, int(t1 - t0), 5):
        text += [(ink2, 11, x(t0 + tick) - 6, h - 14, f"{tick} s")]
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


def main():
    log, app, bo, cy, png = sys.argv[1:6]
    try:
        steps = parse_steps(open(log).read())
        recs = {"app": recording(app), "bo": recording(bo), "cy": recording(cy)}
    except (OSError, AssertionError, ValueError, KeyError, subprocess.CalledProcessError) as e:
        print(f"multi: {e}")
        return 1
    for who, per_hz in levels(recs, steps).items():
        for hz, per_phase in per_hz.items():
            print(f"level {who} {hz} " + " ".join(f"{p}={show(v)}" for p, v in per_phase.items()))
    checks = verdict(recs, steps)
    for c in checks:
        print(f"check {'ok' if c.ok else 'FAIL'} {c.name}: {c.detail}")
    try:
        chart(png, recs, steps)
    except (OSError, subprocess.CalledProcessError) as e:
        print(f"multi: no chart: {e}", file=sys.stderr)
    return 0 if all(c.ok for c in checks) else 1


if __name__ == "__main__":
    sys.exit(main())

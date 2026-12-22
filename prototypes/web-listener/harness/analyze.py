#!/usr/bin/env python3
"""analyze.py <trial dir>: measures one trial from its recording.

`rec.wav` holds three channels recorded on one PipeWire clock: 0 is what the tone app played
(mosh-null's monitor), 1 what the web listener played (mosh-web), 2 what `mosh join` played
(mosh-native). `meta.json` holds the epoch seconds at which the recorder was linked and each
listener was launched. Writes `metrics.json` and prints it.

- delay: for each click, the time from the click in channel 0 to the same click in a listener's
  channel. Both are on the recorder's clock, so this is the end-to-end delay from the tone app's
  output to the listener's output, capture, encode, relay, decode, buffer and output included.
- dropouts: stretches where the 440 Hz pilot falls under half its median level, joined when less
  than 30 ms apart, from 2 s after first sound to 1 s before the end.
- first sound: the first time the pilot reaches half its median level, as epoch seconds, and
  minus the launch time.
"""
import json
import struct
import sys
from pathlib import Path

import numpy as np

RATE = 48000


def read_wav(path):
    d = Path(path).read_bytes()
    pos, fmt, body = 12, None, None
    while pos + 8 <= len(d):
        cid, size = d[pos : pos + 4], struct.unpack("<I", d[pos + 4 : pos + 8])[0]
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", d[pos + 8 : pos + 24])
        elif cid == b"data":
            body = d[pos + 8 : pos + 8 + size]
            break
        pos += 8 + size + (size & 1)
    ch = fmt[1]
    x = np.frombuffer(body[: len(body) // (4 * ch) * 4 * ch], "<f4").reshape(-1, ch)
    return x.astype(np.float64)


def envelope(x, hz, win_ms):
    """Amplitude of the `hz` component, by demodulation and a boxcar of `win_ms`."""
    n = np.arange(len(x))
    z = x * np.exp(-2j * np.pi * hz * n / RATE)
    w = int(RATE * win_ms / 1000)
    c = np.cumsum(np.concatenate([[0], z]))
    m = (c[w:] - c[:-w]) / w
    return np.abs(np.concatenate([np.zeros(w // 2), m, np.zeros(len(x) - len(m) - w // 2)])) * 2


def clicks(x):
    """Peak times (s) of the 3 kHz clicks."""
    e = envelope(x, 3000, 4)
    top = np.percentile(e, 99.9)
    if top < 0.02:
        return np.array([])
    above = e > 0.4 * top
    edges = np.flatnonzero(np.diff(above.astype(int)))
    starts, ends = edges[::2] + 1, edges[1::2] + 1
    if above[0]:
        starts, ends = np.r_[0, starts], ends
    peaks = [s + np.argmax(e[s:t]) for s, t in zip(starts, ends) if t - s > RATE * 0.002]
    return np.array(peaks) / RATE


def match(src, heard, lag):
    """For each heard click, the source click about `lag` earlier: the delay in ms."""
    out = []
    for h in heard:
        i = np.argmin(np.abs(src - (h - lag)))
        d = h - src[i]
        if abs(d - lag) < 0.4:
            out.append(d * 1000)
    return np.array(out)


def coarse_lag(src, heard):
    """The delay most clicks agree on, to 10 ms, searched over 0 to 3 s."""
    if len(src) == 0 or len(heard) == 0:
        return None
    best, best_n = None, 0
    for lag in np.arange(0.0, 3.0, 0.01):
        n = sum(np.min(np.abs(src - (h - lag))) < 0.01 for h in heard[:60])
        if n > best_n:
            best, best_n = lag, n
    return best


def dropouts(x, first, end):
    a = envelope(x, 440, 10)
    lo, hi = first + 2 * RATE, min(end, len(x)) - RATE
    if hi <= lo:
        return {"events": 0, "gap_ms": 0.0, "minutes": 0.0, "per_min": None, "level": 0.0}
    seg = a[lo:hi]
    level = float(np.median(seg))
    gap = seg < 0.5 * level
    idx = np.flatnonzero(gap)
    events, gap_ms, longest, at = 0, len(idx) / RATE * 1000, 0.0, []
    if len(idx):
        breaks = np.flatnonzero(np.diff(idx) > RATE * 0.030)
        starts = np.r_[idx[0], idx[breaks + 1]]
        ends = np.r_[idx[breaks], idx[-1]]
        events = len(starts)
        longest = float(np.max(ends - starts) / RATE * 1000)
        at = [[round((lo + a0) / RATE, 2), round((b0 - a0) / RATE * 1000, 1)] for a0, b0 in zip(starts, ends)]
    minutes = (hi - lo) / RATE / 60
    return {
        "events": int(events),
        "gap_ms": round(gap_ms, 1),
        "longest_ms": round(longest, 1),
        "minutes": round(minutes, 2),
        "per_min": round(events / minutes, 2),
        "level": round(level, 3),
        "at": at[:50],
    }


def first_sound(x):
    a = envelope(x, 440, 10)
    on = a > 0.5 * np.median(a[a > 0.02]) if np.any(a > 0.02) else np.zeros(len(a), bool)
    i = np.flatnonzero(on)
    return int(i[0]) if len(i) else None


def main(trial):
    trial = Path(trial)
    meta = json.loads((trial / "meta.json").read_text())
    x = read_wav(trial / "rec.wav")
    src = clicks(x[:, 0])
    out = {"seconds_recorded": round(len(x) / RATE, 1), "source_clicks": len(src)}
    for name, ch in (("web", 1), ("native", 2)):
        y = x[:, ch]
        first = first_sound(y)
        r = {"heard": first is not None}
        if first is not None:
            heard = clicks(y[first:]) + first / RATE
            lag = coarse_lag(src, heard)
            d = match(src, heard, lag) if lag is not None else np.array([])
            r["first_sound_epoch"] = meta["rec_linked"] + first / RATE
            r["ttfs_ms"] = round((r["first_sound_epoch"] - meta[f"{name}_launched"]) * 1000)
            r["clicks"] = int(len(d))
            if len(d):
                r["delay_ms"] = {
                    "median": round(float(np.median(d)), 1),
                    "p5": round(float(np.percentile(d, 5)), 1),
                    "p95": round(float(np.percentile(d, 95)), 1),
                    "min": round(float(np.min(d)), 1),
                    "max": round(float(np.max(d)), 1),
                }
                r["delay_series"] = [round(float(v), 1) for v in d]
            end = int((meta[f"{name}_launched"] + meta["seconds"] - meta["rec_linked"]) * RATE)
            r["dropouts"] = dropouts(y, first, end)
        out[name] = r
    web = json.loads((trial / "web.json").read_text()) if (trial / "web.json").exists() else None
    if web and out["web"].get("first_sound_epoch") and web["spike"]["t"].get("firstSound") is not None:
        page = (web["spike"]["timeOrigin"] + web["spike"]["t"]["firstSound"]) / 1000
        # The page's estimate of when its first sound left the speaker, against the recording's.
        out["recorder_vs_page_ms"] = round((out["web"]["first_sound_epoch"] - page) * 1000)
        t = web["spike"]["t"]
        out["web"]["page_ms"] = {k: round(v - t["load"]) for k, v in t.items()}
        out["web"]["page_stats"] = web["spike"]["stats"]
        out["web"]["player"] = web["spike"]["player"]
        out["web"]["cpu_s"] = web.get("cpuS")
        out["web"]["rtt_ms"] = web["spike"].get("rttMs")
    out["native"]["cpu_s"] = meta.get("native_cpu_s")
    (trial / "metrics.json").write_text(json.dumps(out))
    show = {k: ({kk: vv for kk, vv in v.items() if kk != "delay_series"} if isinstance(v, dict) else v)
            for k, v in out.items()}
    print(json.dumps(show))


if __name__ == "__main__":
    main(sys.argv[1])

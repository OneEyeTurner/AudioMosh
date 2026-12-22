#!/usr/bin/env python3
"""make-tone.py <out.wav> <seconds>: the source the host shares.

A steady 440 Hz pilot at -10 dBFS, so a gap in what a listener plays shows as a drop in the pilot,
and a 10 ms 3 kHz click at -6 dBFS every second from 0.5 s, so the delay between what the tone app
played and what a listener played is the distance between matching clicks. Stereo, 48 kHz, s16.
"""
import sys
import wave

import numpy as np

RATE = 48000
out, seconds = sys.argv[1], float(sys.argv[2])
n = int(RATE * seconds)
t = np.arange(n) / RATE
x = 0.316 * np.sin(2 * np.pi * 440 * t)
click_n = int(0.010 * RATE)
click = 0.5 * np.hanning(click_n) * np.sin(2 * np.pi * 3000 * np.arange(click_n) / RATE)
for start in np.arange(0.5, seconds - 0.02, 1.0):
    i = int(start * RATE)
    x[i : i + click_n] += click
pcm = (np.clip(x, -1, 1) * 32767).astype("<i2")
with wave.open(out, "wb") as w:
    w.setnchannels(2)
    w.setsampwidth(2)
    w.setframerate(RATE)
    w.writeframes(np.repeat(pcm, 2).tobytes())

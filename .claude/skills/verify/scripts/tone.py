#!/usr/bin/env python3
"""tone.py <wav> <hz>: check that a WAV holds a clean tone at <hz> within 1 Hz.

Prints one line, `freq=... hz min_rms_1s=... purity=... seconds=...`, and exits 0 on a pass, 1 on a fail.
Reads PCM16 and float32 WAV, which is what `Output::Wav` writes.
"""
import struct
import sys

import numpy as np

TOL_HZ = 1.0


def read_wav(path):
    data = open(path, "rb").read()
    assert data[:4] == b"RIFF" and data[8:12] == b"WAVE", "not a WAV file"
    pos, fmt, pcm = 12, None, None
    while pos + 8 <= len(data):
        cid, size = data[pos : pos + 4], struct.unpack("<I", data[pos + 4 : pos + 8])[0]
        body = data[pos + 8 : pos + 8 + size]
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", body[:16])
        elif cid == b"data":
            pcm = body
        pos += 8 + size + (size & 1)
    assert fmt and pcm is not None, "missing fmt or data chunk"
    tag, ch, rate, _, _, bits = fmt
    if tag == 3 and bits == 32:
        x = np.frombuffer(pcm[: len(pcm) // 4 * 4], "<f4")
    elif tag == 1 and bits == 16:
        x = np.frombuffer(pcm[: len(pcm) // 2 * 2], "<i2") / 32768.0
    else:
        raise AssertionError(f"unsupported WAV format tag={tag} bits={bits}")
    return x[: len(x) // ch * ch].reshape(-1, ch)[:, 0], rate


def main():
    path, want = sys.argv[1], float(sys.argv[2])
    x, rate = read_wav(path)
    seconds = len(x) / rate
    # Skip the first second (join, jitter fill) and look at up to 8 s.
    seg = x[rate : rate * 9] if len(x) > rate * 2 else x
    # Every whole second must clear the floor, so a tone that stops or only bursts fails.
    wins = seg[: len(seg) // rate * rate].reshape(-1, rate)
    rms = float(np.sqrt(np.mean(wins**2, axis=1)).min()) if len(wins) else 0.0
    ok = seconds >= 3 and rms > 0.01
    freq = purity = 0.0
    if ok:
        n = 1 << 20
        spec = np.abs(np.fft.rfft(seg * np.hanning(len(seg)), n)) ** 2
        k = int(np.argmax(spec))
        a, b, c = np.log(spec[k - 1 : k + 2] + 1e-30)
        freq = (k + 0.5 * (a - c) / (a - 2 * b + c)) * rate / n
        near = abs(np.arange(len(spec)) * rate / n - freq) <= 20
        purity = float(spec[near].sum() / spec.sum())
        ok = abs(freq - want) <= TOL_HZ and purity > 0.8
    print(f"freq={freq:.2f} hz min_rms_1s={rms:.3f} purity={purity:.2f} seconds={seconds:.1f}")
    sys.exit(0 if ok else 1)


main()

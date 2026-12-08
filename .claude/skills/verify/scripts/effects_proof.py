#!/usr/bin/env python3
"""Measures the effects proof WAVs and draws their charts.

effects_proof.py <dir> <out>: reads the WAVs the `effects_proof` example wrote to <dir>, measures
each effect with its own numpy code (not the Rust code under test), and writes to <out>:
c-fx-nightcore.png, c-fx-slowed.png, c-fx-pitch.png and c-fx-tempo.png (spectrograms before and
after, on one time scale, by sox) and c-fx-bass.png (the bass boost's response from white noise,
with the measured tone gains, by
ImageMagick), plus <dir>/charts.tsv, one "file<TAB>caption" line per chart.

Prints one line per effect, "PASS <name> <what it measured>" or "FAIL ...", and exits 1 on a FAIL.
"""
import os
import subprocess
import sys
import wave

import numpy as np

RATE = 48_000


def read(path):
    with wave.open(path, "rb") as w:
        assert w.getframerate() == RATE and w.getsampwidth() == 2 and w.getnchannels() == 2
        x = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").astype(np.float64) / 32767
    return x[0::2]


def sounding(x):
    """Where the tone starts and stops, in samples. It starts at the first 10 ms louder than
    -26 dBFS and stops at the first 30 ms after that 2 dB under its level from 0.5 to 1.5 s in, so
    a reverb tail, which rings on below the tone, does not count."""
    n = len(x) // 480
    env = 20 * np.log10(np.sqrt((x[: n * 480].reshape(n, 480) ** 2).mean(axis=1)) + 1e-12)
    s = int(np.flatnonzero(env > -26)[0])
    level = np.median(env[s + 50 : s + 150])
    low = env < level - 2
    e = next((k for k in range(s + 150, n - 2) if low[k : k + 3].all()), n)
    return s * 480, e * 480


def peak_hz(x):
    """The strongest frequency, from a Hann-windowed FFT and a parabola through the peak's bins."""
    w = x * np.hanning(len(x))
    mag = np.log(np.abs(np.fft.rfft(w)) + 1e-12)
    k = int(np.argmax(mag[1:])) + 1
    a, b, c = mag[k - 1], mag[k], mag[k + 1]
    return (k + 0.5 * (a - c) / (a - 2 * b + c)) * RATE / len(x)


def level_db(x, hz):
    """The amplitude of the hz component, in dB, by correlation with a complex sine."""
    n = np.arange(len(x))
    return 20 * np.log10(2 * abs(np.sum(x * np.exp(-2j * np.pi * hz * n / RATE))) / len(x))


def rms_db(x):
    return 20 * np.log10(np.sqrt(np.mean(x**2)) + 1e-12)


def speed_effect(d, out, name, title, want_hz, want_ratio):
    before, after = read(f"{d}/{name}-before.wav"), read(f"{d}/{name}-after.wav")
    lines, m = [], {}
    for tag, x in (("before", before), ("after", after)):
        s, e = sounding(x)
        steady = x[s + RATE // 5 : e - RATE // 5]
        m[tag] = (peak_hz(steady), (e - s) / RATE, x, e)
    (hz0, t0, _, _), (hz1, t1, x1, e1) = m["before"], m["after"]
    tail = None
    if name == "slowed":
        # 100 to 500 ms after the tone ends, against the tone: the reverb's tail.
        s1, _ = sounding(x1)
        tail = rms_db(x1[e1 + RATE // 10 : e1 + RATE // 2]) - rms_db(x1[s1 + RATE // 2 : s1 + 3 * RATE // 2])
    # Within 1 Hz, or 3 cents for a high tone: a stretcher's pitch lands a little off a resampler's.
    near = max(1.0, want_hz * (2 ** (3 / 1200) - 1))
    ok = abs(hz1 - want_hz) < near and abs(t1 - t0 * want_ratio) < 0.03 and (tail is None or -20 < tail < -6)
    said = f"{hz0:.1f} Hz for {t0:.2f} s became {hz1:.1f} Hz for {t1:.2f} s"
    if tail is not None:
        said += f", reverb tail {tail:.0f} dB at 0.1 to 0.5 s"
    for tag, (hz, t, _, _) in m.items():
        img = f"{out}/c-fx-{name}-{tag}.png"
        label = f"{title}, {tag}: {hz:.1f} Hz for {t:.2f} s"
        subprocess.run(
            ["sox", "-V1", f"{d}/{name}-{tag}.wav", "-n", "remix", "1", "gain", "-6", "rate", "2k", "spectrogram",
             "-X", "200", "-y", "257", "-z", "90", "-t", label, "-c", "AudioMosh effects chain", "-o", img],
            check=True,
        )
        lines.append(img)
    chart = f"{out}/c-fx-{name}.png"
    subprocess.run(["convert", *lines, "-background", "black", "-gravity", "west", "-append", "-strip", chart], check=True)
    for f in lines:
        os.remove(f)
    return ok, said, os.path.basename(chart)


def bass_effect(d, out):
    before, after = read(f"{d}/bass-tones-before.wav"), read(f"{d}/bass-tones-after.wav")
    cut = slice(RATE // 2, len(before) - RATE // 2)
    g60 = level_db(after[cut], 60) - level_db(before[cut], 60)
    g1k = level_db(after[cut], 1000) - level_db(before[cut], 1000)
    # The response: the ratio of the noise's spectra, averaged over 8192-sample Hann windows.
    nb, na = read(f"{d}/bass-noise-before.wav"), read(f"{d}/bass-noise-after.wav")
    win, hop = 8192, 4096
    spec = lambda x: np.mean(
        [np.abs(np.fft.rfft(x[i : i + win] * np.hanning(win))) ** 2 for i in range(0, len(x) - win, hop)], axis=0
    )
    freqs = np.fft.rfftfreq(win, 1 / RATE)
    resp = 10 * np.log10(spec(na) / spec(nb))
    ok = abs(g60 - 9) < 1 and abs(g1k) < 0.5
    said = f"60 Hz {g60:+.1f} dB, 1 kHz {g1k:+.2f} dB"
    # Chart: 20 Hz to 20 kHz on a log axis, -3 to +12 dB.
    W, H, L, R, T, B = 900, 360, 70, 30, 50, 50
    fx = lambda f: L + (np.log10(f) - np.log10(20)) / 3 * (W - L - R)
    fy = lambda db: T + (12 - db) / 15 * (H - T - B)
    mvg = ["stroke-width 1", "stroke '#d4d4d8'", "fill none"]
    for db in range(-3, 13, 3):
        mvg.append(f"line {L},{fy(db):.1f} {W - R},{fy(db):.1f}")
    for f in (20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000):
        mvg.append(f"line {fx(f):.1f},{T} {fx(f):.1f},{H - B}")
    keep = (freqs >= 20) & (freqs <= 20000)
    # Smooth to 1/12 octave so the noise's scatter does not hide the curve.
    pts = []
    for f in np.geomspace(20, 20000, 240):
        band = (freqs >= f * 2 ** (-1 / 24)) & (freqs <= f * 2 ** (1 / 24)) & keep
        if band.any():
            pts.append(f"{fx(f):.1f},{fy(float(np.mean(resp[band]))):.1f}")
    mvg += ["stroke '#a1a1aa'", "stroke-width 2", f"line {L},{fy(0):.1f} {W - R},{fy(0):.1f}"]
    mvg += ["stroke '#7c3aed'", "stroke-width 3", "polyline " + " ".join(pts)]
    for f, g in ((60, g60), (1000, g1k)):
        mvg += ["stroke '#7c3aed'", "fill '#7c3aed'", f"circle {fx(f):.1f},{fy(g):.1f} {fx(f) + 5:.1f},{fy(g):.1f}"]
    mvg += ["stroke none", "fill '#18181b'", "font-size 15"]
    mvg.append(f"text {L},28 'Bass boost +9 dB: gain by frequency, measured from white noise'")
    mvg.append(f"text {fx(60) + 10:.1f},{fy(g60) - 8:.1f} '60 Hz tone: {g60:+.1f} dB'")
    mvg.append(f"text {fx(1000) + 10:.1f},{fy(g1k) - 8:.1f} '1 kHz tone: {g1k:+.2f} dB'")
    mvg += ["fill '#52525b'", "font-size 12"]
    for db in range(-3, 13, 3):
        mvg.append(f"text 18,{fy(db) + 4:.1f} '{db:+d} dB'")
    for f, t in ((20, "20"), (100, "100"), (1000, "1k"), (10000, "10k"), (20000, "20k Hz")):
        mvg.append(f"text {fx(f) - 8:.1f},{H - B + 18} '{t}'")
    mvg.append(f"text {W - R - 220},{H - 12} 'grey: 0 dB   purple: bass boost'")
    chart = f"{out}/c-fx-bass.png"
    subprocess.run(
        ["convert", "-size", f"{W}x{H}", "xc:white", "-draw", "\n".join(mvg), "-strip", chart], check=True
    )
    return ok, said, os.path.basename(chart)


def main():
    d, out = sys.argv[1], sys.argv[2]
    os.makedirs(out, exist_ok=True)
    results = [
        ("nightcore", "Nightcore (125%)", *speed_effect(d, out, "nightcore", "Nightcore 125%", 550.0, 0.8)),
        ("slowed", "Slowed + reverb (85%, reverb 40%)", *speed_effect(d, out, "slowed", "Slowed + reverb", 374.0, 1 / 0.85)),
        ("pitch", "Pitch +12 semitones at 100% speed", *speed_effect(d, out, "pitch", "Pitch +12 st, speed 100%", 880.0, 1.0)),
        ("tempo", "Speed 125% at the same pitch", *speed_effect(d, out, "tempo", "Speed 125%, same pitch", 440.0, 0.8)),
        ("bass", "Bass boost (+9 dB)", *bass_effect(d, out)),
    ]
    failed = False
    with open(f"{d}/charts.tsv", "w") as tsv:
        for name, what, ok, said, chart in results:
            print(f"{'PASS' if ok else 'FAIL'} {name} {said}")
            tsv.write(f"{chart}\t{what}, measured: {said}\n")
            failed |= not ok
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()

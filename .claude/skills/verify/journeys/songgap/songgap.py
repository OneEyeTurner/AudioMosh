#!/usr/bin/env python3
"""songgap.py: the songgap journey's songs and its verdict.

    songgap.py tracks <dir>
        Writes the player's two songs, <dir>/songgap-media/first.flac ("First Light") and
        second.flac ("Second Wind"), and the other member's queue, songgap-other-long.wav and
        songgap-other.wav. Needs ffmpeg for the FLAC tags.
    songgap.py check <heard.wav> <chart.png>
        Judges what a listener heard of the stage, and draws it. Prints one `turn` line per turn of
        the player, then one line per verdict, `check ok <name>: <detail>` or
        `check FAIL <name>: <detail>`. Exit 0 when every check passes.

Each song is two sines: a pilot that names the song (440 Hz or 660 Hz) and a sweep that rises
300 Hz a second, so the sweep's pitch says how far into the song a moment is. The stage resamples
a stream by up to 0.5% while it fills its buffer, which moves every pitch alike, so a position is
read from the sweep's pitch over the pilot's. The other member's queue is a 220 Hz tone.

A turn of the player is what the listener hears between two stretches of the 220 Hz tone. In it:
the song that plays, how much of its end is missing (`tail`), how long the next song sounds before
the stage moves (`leak`), and where the song stands when the turn starts (`start`).
"""
import os
import subprocess
import sys
import wave
from dataclasses import dataclass

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "scripts"))
from tone import read_wav  # noqa: E402

RATE = 48000
SONG_S = 10.0
SLOPE = 300.0  # Hz a second
OTHER_HZ = 220.0
OTHER_LONG_S = 25.0
OTHER_S = 4.0
WINDOW = 2048
HOP = 240
FRAME_S = HOP / RATE
HALF_S = WINDOW / 2 / RATE
# How many frames give a stretch's position at its start and at its end: 0.1 s of them.
STEADY = int(0.1 / FRAME_S)

# The most of the next song a listener may hear before the stage moves, and the furthest into a song
# a turn may start.
MAX_LEAK_S = 0.3
MAX_START_S = 0.3
# The most of a song's end a listener may miss.
MAX_TAIL_S = 0.3
# Boundaries the journey must show: a turn that ends on a song's end and the turn that follows.
MIN_BOUNDARIES = 2


@dataclass(frozen=True)
class Song:
    name: str
    title: str
    pilot: float
    sweep: float  # the sweep's pitch at the song's start


SONGS = (Song("first", "First Light", 440.0, 1000.0), Song("second", "Second Wind", 660.0, 5000.0))


def song_samples(song, seconds=SONG_S):
    t = np.arange(int(RATE * seconds)) / RATE
    sweep = 2 * np.pi * (song.sweep * t + SLOPE * t * t / 2)
    return 0.25 * np.sin(2 * np.pi * song.pilot * t) + 0.25 * np.sin(sweep)


def tone_samples(hz, seconds):
    t = np.arange(int(RATE * seconds)) / RATE
    return 0.4 * np.sin(2 * np.pi * hz * t)


def write_wav(path, x):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())


def tracks(out):
    media = os.path.join(out, "songgap-media")
    os.makedirs(media, exist_ok=True)
    for song in SONGS:
        wav = os.path.join(media, f"{song.name}.wav")
        write_wav(wav, song_samples(song))
        flac = os.path.join(media, f"{song.name}.flac")
        subprocess.run(
            ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-i", wav, "-metadata", f"title={song.title}",
             "-metadata", "artist=Mosh Test", "-c:a", "flac", flac],
            check=True,
        )
        print(f"{os.path.basename(flac)} {SONG_S:.0f} s pilot {song.pilot:.0f} Hz sweep from {song.sweep:.0f} Hz")
    write_wav(os.path.join(out, "songgap-other-long.wav"), tone_samples(OTHER_HZ, OTHER_LONG_S))
    write_wav(os.path.join(out, "songgap-other.wav"), tone_samples(OTHER_HZ, OTHER_S))
    print(f"songgap-other-long.wav {OTHER_LONG_S:.0f} s and songgap-other.wav {OTHER_S:.0f} s at {OTHER_HZ:.0f} Hz")


def spectra(x):
    """The magnitude spectrum of each frame, and each frame's centre in seconds."""
    if len(x) < WINDOW:
        return np.zeros((0, WINDOW // 2 + 1)), np.zeros(0)
    count = 1 + (len(x) - WINDOW) // HOP
    index = np.arange(WINDOW)[None, :] + HOP * np.arange(count)[:, None]
    mag = np.abs(np.fft.rfft(x[index] * np.hanning(WINDOW), axis=1)) / (WINDOW / 4)
    return mag, (np.arange(count) * HOP + WINDOW / 2) / RATE


def peak(mag, lo, hi):
    """Per frame, the pitch and the size of the tallest peak between `lo` and `hi` Hz."""
    a, b = int(lo * WINDOW / RATE), int(np.ceil(hi * WINDOW / RATE)) + 1
    band = mag[:, a:b]
    k = np.clip(np.argmax(band, axis=1), 1, band.shape[1] - 2)
    rows = np.arange(len(band))
    left, mid, right = (np.log(band[rows, k + d] + 1e-12) for d in (-1, 0, 1))
    bend = left - 2 * mid + right
    shift = np.where(np.abs(bend) > 1e-9, 0.5 * (left - right) / np.where(bend == 0, 1, bend), 0.0)
    return (a + k + np.clip(shift, -0.5, 0.5)) * RATE / WINDOW, band[rows, k]


def runs(mask, bridge):
    """Each stretch of true frames as (first, last), joining stretches at most `bridge` frames apart."""
    out = []
    for i in np.flatnonzero(mask):
        if out and i - out[-1][1] <= bridge + 1:
            out[-1][1] = i
        else:
            out.append([i, i])
    return [(a, b) for a, b in out]


@dataclass
class Play:
    song: Song
    on_s: float  # when it starts in the recording
    off_s: float
    start_s: float  # how far into the song it starts
    end_s: float


def plays_of(song, mag, at):
    """Each stretch of `song` in the recording, at least 0.1 s long."""
    pilot_hz, pilot = peak(mag, song.pilot * 0.97, song.pilot * 1.03)
    sweep_hz, sweep = peak(mag, song.sweep * 0.97, (song.sweep + SLOPE * SONG_S) * 1.03)
    if not len(pilot) or pilot.max() < 0.02:
        return [], pilot
    full = np.median(pilot[pilot > 0.5 * pilot.max()])
    where = (sweep_hz / np.maximum(pilot_hz, 1.0) * song.pilot - song.sweep) / SLOPE
    out = []
    for a, b in runs((pilot >= 0.5 * full) & (sweep >= 0.2 * full), int(0.05 / FRAME_S)):
        if at[b] - at[a] < 0.1:
            continue
        # A frame half over the song's first sample stands at its start. The frames that lie whole
        # inside it give the position, counted back to that start, and the same at the end. The
        # median of 0.1 s of them: a click where the sound starts bends one frame's pitch.
        inside = int(np.ceil(HALF_S / FRAME_S)) + 1
        i, j = min(a + inside, b), max(b - inside, a)
        first, last = np.arange(i, min(i + STEADY, j) + 1), np.arange(max(j - STEADY, i), j + 1)
        start = float(np.median(where[first] - (at[first] - at[a])))
        end = float(np.median(where[last] + (at[b] - at[last])))
        out.append(Play(song, at[a], at[b], start, end))
    return out, pilot / full


@dataclass
class Turn:
    main: Play
    leak_s: float  # how long the other song sounds after `main` before the stage moves
    leak_to_s: float  # how far into the other song that reaches
    first: Play  # the turn's first stretch of a song


def measure(x):
    """The player's turns in the recording, in order, and what `chart` draws."""
    mag, at = spectra(x)
    _, other = peak(mag, OTHER_HZ * 0.95, OTHER_HZ * 1.05)
    other_on = other >= 0.5 * (np.median(other[other > 0.5 * other.max()]) if len(other) and other.max() > 0.02 else np.inf)
    breaks = [(at[a], at[b]) for a, b in runs(other_on, int(0.05 / FRAME_S)) if at[b] - at[a] >= 0.5]
    found = [plays_of(song, mag, at) for song in SONGS]
    plays = sorted((p for ps, _ in found for p in ps), key=lambda p: p.on_s)
    level = {song.name: lv for song, (_, lv) in zip(SONGS, found)}
    turns = []
    edges = [0.0] + [t for pair in breaks for t in pair] + [at[-1] if len(at) else 0.0]
    for lo, hi in zip(edges[0::2], edges[1::2]):
        mine = [p for p in plays if lo <= p.on_s and p.off_s <= hi + 0.05]
        if not mine:
            continue
        main = max(mine, key=lambda p: p.off_s - p.on_s)
        other_song = next(s for s in SONGS if s is not main.song)
        after = (at > main.off_s) & (at <= hi) & (level[other_song.name] >= 0.25)
        tail = [p for p in mine if p.song is other_song and p.on_s >= main.off_s - 0.05]
        turns.append(Turn(main, float(after.sum() * FRAME_S), max((p.end_s for p in tail), default=0.0), mine[0]))
    return turns, (mag, at, breaks)


def verdicts(turns):
    """(ok, name, detail) per check, for the turns `measure` found."""
    out = []
    pairs = [(a, b) for a, b in zip(turns, turns[1:]) if b.first.song is not a.main.song]
    out.append((len(pairs) >= MIN_BOUNDARIES, "songgap hears the player's turns",
                f"{len(turns)} turns, {len(pairs)} that follow a song's end, {MIN_BOUNDARIES} needed"))
    for n, (a, b) in enumerate(pairs, 1):
        tail = SONG_S - a.main.end_s
        out.append((tail <= MAX_TAIL_S, f"songgap boundary {n}: {a.main.song.title} is heard to its end",
                    f"its last {max(tail, 0):.2f} s are missing, {MAX_TAIL_S} s allowed"))
        out.append((a.leak_s <= MAX_LEAK_S, f"songgap boundary {n}: {b.first.song.title} is not heard before the turn passes",
                    f"{a.leak_s:.2f} s of it heard, up to {a.leak_to_s:.2f} s into it, {MAX_LEAK_S} s allowed"))
        out.append((b.first.start_s <= MAX_START_S, f"songgap boundary {n}: the next turn starts {b.first.song.title} from its start",
                    f"it starts {max(b.first.start_s, 0):.2f} s in, {MAX_START_S} s allowed"))
    return out


def chart(path, turns, drawn):
    """The recording's spectrogram from the player's first turn on, with the measured numbers at
    each boundary between two songs. Never changes the verdict."""
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.colors import LinearSegmentedColormap

    mag, at, breaks = drawn
    if not len(at):
        return
    ink, surface = "#f2f4f8", "#0b0c13"
    level = LinearSegmentedColormap.from_list("level", [surface, "#2a6fdb", "#d9ecff"])
    top = int(9000 * WINDOW / RATE)
    left = max(at[0], turns[0].first.on_s - 3.0) if turns else at[0]
    keep = at >= left
    step = max(1, int(keep.sum()) // 2400)
    fig, ax = plt.subplots(figsize=(13, 5), dpi=110)
    db = 20 * np.log10(mag[keep][::step, :top].T + 1e-5)
    ax.imshow(db, origin="lower", aspect="auto", cmap=level, vmin=-70, vmax=-10,
              extent=(left, at[-1], 0, top * RATE / WINDOW))
    for lo, hi in breaks:
        if hi > left:
            ax.text((max(lo, left) + hi) / 2, 700, "the other\nmember", color=ink, fontsize=8, ha="center", alpha=0.7)
    room = at[-1] - left
    for turn, nxt in zip(turns, turns[1:]):
        ax.axvline(turn.main.off_s, color=ink, lw=0.8, ls=":")
        ended = (f"{turn.main.song.title}: last {max(SONG_S - turn.main.end_s, 0):.2f} s missing\n"
                 f"{nxt.first.song.title} heard {turn.leak_s:.2f} s early")
        ax.text(turn.main.off_s - 0.01 * room, 8800, ended, color=ink, fontsize=8, ha="right", va="top")
        tight = at[-1] - nxt.first.on_s < 0.2 * room
        ax.text(at[-1] - 0.005 * room if tight else nxt.first.on_s + 0.005 * room, 8800 if tight else 4500,
                f"{nxt.first.song.title}\nstarts {max(nxt.first.start_s, 0):.2f} s in", color=ink, fontsize=8,
                ha="right" if tight else "left", va="top" if tight else "center")
    ax.set_xlim(left, at[-1])
    ax.set_xlabel("what the listener hears, seconds")
    ax.set_ylabel("Hz")
    ax.set_title("songgap: each song's rising tone says how far into the song a moment is (300 Hz a second)")
    fig.tight_layout()
    fig.savefig(path)
    plt.close(fig)


def check(wav, png):
    x, rate = read_wav(wav)
    if rate != RATE:
        print(f"check FAIL songgap reads the recording: {rate} Hz, not {RATE}")
        return 1
    turns, drawn = measure(np.asarray(x, dtype=np.float64))
    for n, t in enumerate(turns, 1):
        print(f"turn {n}: {t.main.song.title} {t.main.on_s:.2f}-{t.main.off_s:.2f} s of the recording, "
              f"from {t.first.start_s:.2f} s to {t.main.end_s:.2f} s of the song, next song heard {t.leak_s:.2f} s")
    try:
        chart(png, turns, drawn)
    except Exception as e:  # noqa: BLE001 - the chart is an extra
        print(f"chart skipped: {type(e).__name__}: {e}")
    results = verdicts(turns)
    for ok, name, detail in results:
        print(f"check {'ok' if ok else 'FAIL'} {name}: {detail}")
    return 0 if all(ok for ok, _, _ in results) else 1


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "tracks":
        tracks(sys.argv[2])
        return 0
    if len(sys.argv) == 4 and sys.argv[1] == "check":
        return check(sys.argv[2], sys.argv[3])
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())

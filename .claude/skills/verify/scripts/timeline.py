#!/usr/bin/env python3
"""timeline.py <app.log> <chart.png> <guest.err>...: journey I's bubbles, checked and drawn.

Reads the `E2E` lines e2e/chatter.js wrote: MEMBERS, each song change (CUE), and each bubble and
reaction the member list showed (BUBBLE, POP), with its time in ms, and HUSHED, how many tries the
host's floor dropped. Each guest's stderr holds the bubbles `mosh join` saw, as
`bubble <id> from "<name>": <what>`, which name a quip's cue and the bubble a reply answers.

Prints one line per check, then a summary:
  quip=1      the first quip about a new song (its cue, from the guests' lines, starts a song) came
              within 3 s of a song change. The app polls the stage every 250 ms while the aliens hear
              the change at once, so its log can show the quip first: up to 1 s early counts. A
              welcome to a guest can come before it.
  answer=1    another alien answered the first quip, of any cue, once, 7 to 10 s after it showed.
  apart=1     no automatic bubble showed within 7 s of another, so two never shared the screen, and
              no alien showed two within 2 minutes.
  same=1      every guest saw the same words, quips and answers as the app, with the same ids, from
              the first one it saw: a guest that joined later missed what came before.
Draws a timeline of the song changes and of what each alien showed. Exit 0 when every check holds.
Never reads what a bubble says: the logs hold only kinds and ids.
"""
import os
import re
import shutil
import subprocess
import sys

BUBBLE_MS = 7000
OWN_MS = 120_000
ROOM_MS = 30_000
SLACK_MS = 300  # the app polls the member list every 100 ms
LINE = re.compile(r"^E2E (\w+) ?(.*)$")
GUEST = re.compile(r'^bubble (\d+) from ".*": (words|quip (\w+)|reply to (\d+)|react)')
# The cues that start a song, as `mosh_core::chatter::Cue::starts_song` lists them.
SONG_CUES = {"songChange", "firstSong", "repeat", "skip", "lastSong", "takeover", "newTurn", "voted",
             "lateNight"}


def fields(rest):
    return dict(kv.split("=", 1) for kv in rest.split() if "=" in kv)


def read_app(path):
    names, cues, shown, pops, hushed = {}, [], [], [], None
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            m = LINE.match(line.rstrip("\n"))
            if not m:
                continue
            kind, rest = m.groups()
            if kind == "MEMBERS":
                names = {int(i): n for i, n in (p.split(":", 1) for p in rest.split(","))}
            elif kind == "CUE":
                v = fields(rest)
                cues.append((int(v["t"]), v["kind"]))
            elif kind == "BUBBLE":
                v = fields(rest)
                shown.append({"t": int(v["t"]), "id": int(v["id"]), "from": int(v["from"]), "kind": v["kind"]})
            elif kind == "POP":
                v = fields(rest)
                pops.append({"t": int(v["t"]), "id": int(v["id"]), "from": int(v["from"]), "reaction": v["reaction"]})
            elif kind == "HUSHED":
                hushed = int(rest.split()[0])
    return names, cues, shown, pops, hushed


def read_guest(path):
    """The words, quips and answers a guest saw: id -> (kind, the id a reply answers, a quip's cue)."""
    seen = {}
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            m = GUEST.match(line)
            if m and m.group(2) != "react":
                kind = "reply" if m.group(4) else m.group(2).split()[0]
                seen[int(m.group(1))] = (kind, int(m.group(4)) if m.group(4) else None, m.group(3))
    return seen


def checks(cues, shown, guests):
    out = {}
    songs = [t for t, k in cues if k == "songChange"]
    quips = [b for b in shown if b["kind"] == "quip"]
    first = quips[0] if quips else None
    cue = {i: v[2] for g in guests for i, v in g.items() if v[0] == "quip"}
    song = next((b for b in quips if cue.get(b["id"]) in SONG_CUES), None)
    lag = min((song["t"] - t for t in songs), key=abs) if song and songs else None
    out["quip"] = (lag is not None and -1000 <= lag <= 3000,
                   f"cue_to_quip_ms={lag} cue={cue.get(song['id']) if song else None}")
    # Which bubble each reply answers, from the guests' lines.
    to = {i: v[1] for g in guests for i, v in g.items() if v[0] == "reply"}
    answers = [b for b in shown if b["kind"] == "reply" and first and to.get(b["id"]) == first["id"]]
    a = answers[0] if answers else None
    delay = a["t"] - first["t"] if a else None
    ok = (len(answers) == 1 and a["from"] != first["from"] and BUBBLE_MS - SLACK_MS <= delay <= 10_000 + SLACK_MS)
    out["answer"] = (ok, f"quip_to_answer_ms={delay} answers={len(answers)}")
    auto = sorted((b for b in shown if b["kind"] in ("quip", "reply")), key=lambda b: b["t"])
    gaps = [y["t"] - x["t"] for x, y in zip(auto, auto[1:])]
    own = []
    for m in {b["from"] for b in auto}:
        ts = [b["t"] for b in auto if b["from"] == m]
        own += [y - x for x, y in zip(ts, ts[1:])]
    ok = all(g >= BUBBLE_MS - SLACK_MS for g in gaps) and all(g >= OWN_MS - SLACK_MS for g in own)
    out["apart"] = (ok, f"min_gap_ms={min(gaps) if gaps else None} min_own_ms={min(own) if own else None}")
    app = {b["id"]: b["kind"] for b in shown}

    def saw_same(g):
        mine = {i: v[0] for i, v in g.items()}
        return bool(mine) and mine == {i: k for i, k in app.items() if i >= min(mine)}

    same = bool(guests) and all(saw_same(g) for g in guests)
    out["same"] = (same, " ".join(f"guest{n}={len(g)}" for n, g in enumerate(guests)) + f" app={len(app)}")
    return out


def count(n, one, many=None):
    """`1 try`, `2 tries`: a number and its noun, plural unless it is one."""
    return f"{n} {one if n == 1 else many or one + 's'}"


def chart(path, names, cues, shown, pops, hushed):
    w, h, left, right = 1000, 430, 120, 975
    songs = [t for t, k in cues if k == "songChange"]
    zero = songs[0] if songs else 0
    ts = [t for t, _ in cues] + [b["t"] for b in shown] + [p["t"] for p in pops]
    lo = (min(ts) - zero) / 1000 - 3 if ts else -5
    hi = (max(ts + [b["t"] + BUBBLE_MS for b in shown]) - zero) / 1000 + 3 if ts else 60
    x = lambda ms: left + ((ms - zero) / 1000 - lo) / (hi - lo) * (right - left)  # noqa: E731
    clip = lambda v: min(max(v, left), right)  # noqa: E731
    rows = {"stage": 120}
    for k, i in enumerate(sorted(names)):
        rows[i] = 185 + 62 * k
    bottom = max(rows.values()) + 56
    legend = bottom + 22
    mvg = []
    text = []
    # Grid: a line every 10 s, labelled in seconds from the first song change.
    first10 = int(lo // 10 + 1) * 10
    for s in range(first10, int(hi) + 1, 10):
        gx = x(zero + s * 1000)
        mvg.append(f"stroke '#e3e3ea' stroke-width 1 line {gx:.1f},{rows['stage'] - 26} {gx:.1f},{bottom - 18}")
        text.append(("#666666", 12, gx - 10, bottom - 2, f"{s} s"))
    for key, y in rows.items():
        label = "stage" if key == "stage" else names[key] + (" (app)" if key == 0 else "")
        text.append(("#222222", 14, 16, y + 5, label))
        mvg.append(f"stroke '#d0d0d8' stroke-width 1 line {left},{y + 13} {right},{y + 13}")
    # Song changes on the stage row, and the room's 30 s after each quip.
    sy = rows["stage"]
    for b in shown:
        if b["kind"] == "quip":
            mvg.append(f"stroke none fill '#ede9fe' rectangle {x(b['t']):.1f},{sy + 15} {clip(x(b['t'] + ROOM_MS)):.1f},{sy + 21}")
            text.append(("#6d28d9", 11, x(b["t"]) + 2, sy + 33, "room waits 30 s for a new quip"))
    for t, k in cues:
        if k == "songChange":
            mvg.append(f"stroke '#7c3aed' stroke-width 3 line {x(t):.1f},{sy - 14} {x(t):.1f},{sy + 10}")
        else:
            mvg.append(f"stroke '#9aa0ad' stroke-width 3 line {x(t):.1f},{sy - 14} {x(t):.1f},{sy + 10}")
            text.append(("#555555", 11, x(t) - 36, sy - 19, "stage empty"))
    # Each alien's bubbles, 7 s each, the 2 minutes after its automatic ones, and its reactions.
    style = {"quip": ("#ede9fe", "#7c3aed", "quip"), "reply": ("#ccfbf1", "#0f766e", "answer"),
             "words": ("#fef3c7", "#b45309", "typed")}
    for b in shown:
        y = rows.get(b["from"])
        if y is None:
            continue
        fill, stroke, label = style.get(b["kind"], ("#eeeeee", "#555555", b["kind"]))
        x0, x1 = x(b["t"]), clip(x(b["t"] + BUBBLE_MS))
        if b["kind"] != "words":
            mvg.append(f"stroke none fill '#eeeef2' rectangle {x0:.1f},{y + 15} {clip(x(b['t'] + OWN_MS)):.1f},{y + 20}")
            text.append(("#777777", 11, x1 + 4, y + 30, "2 min before it may quip or answer again"))
        dash = "stroke-dasharray 5 3 " if b["kind"] != "words" else ""
        mvg.append(f"{dash}stroke '{stroke}' stroke-width 2 fill '{fill}' roundrectangle {x0:.1f},{y - 10} {x1:.1f},{y + 10} 6,6")
        mvg.append("stroke-dasharray none")
        text.append((stroke, 12, x0 + 5, y + 5, label))
    short = {"tractorBeam": "beam"}
    # Reactions one member sent at once share a circle, named in the order they came.
    groups = []
    for p in sorted(pops, key=lambda p: p["t"]):
        name = short.get(p["reaction"], p["reaction"])
        if groups and groups[-1]["from"] == p["from"] and p["t"] - groups[-1]["t"] < 500:
            groups[-1]["name"] += ", " + name
        else:
            groups.append({"t": p["t"], "from": p["from"], "name": name})
    ends = {}  # where the last reaction label on each row ends, so a close one goes a line higher
    for p in groups:
        y = rows.get(p["from"])
        if y is None:
            continue
        px = x(p["t"])
        name = p["name"]
        up = 13 if px - 6 < ends.get(y, -1e9) else 0
        ends[y] = -1e9 if up else px + 10 + 7 * len(name)
        mvg.append(f"stroke '#be185d' stroke-width 2 fill '#fce7f3' circle {px:.1f},{y - 18 - up} {px + 5:.1f},{y - 18 - up}")
        text.append(("#be185d", 11, px + 8, y - 14 - up, name))
    n_songs = len(songs)
    auto = [b for b in shown if b["kind"] in ("quip", "reply")]
    span = (songs[-1] - songs[0]) / 1000 if len(songs) > 1 else 0
    text.append(("#111111", 17, 16, 30,
                 f"I: {n_songs} song changes in {span:.0f} s, three aliens that always want to talk, "
                 f"{len(auto)} automatic bubbles shown"))
    text.append(("#444444", 13, 16, 54,
                 "Every alien draws 0, so it tries to quip at each new song and to answer each quip. "
                 "The host's floor and each alien's gaps decide what shows."))
    quips, answers = sum(b["kind"] == "quip" for b in auto), sum(b["kind"] == "reply" for b in auto)
    typed = sum(b["kind"] == "words" for b in shown)
    tries = f"; the host hushed {count(hushed, 'try', 'tries')}" if hushed is not None else ""
    text.append(("#444444", 13, 16, 76,
                 f"Measured: {count(quips, 'quip')} and {count(answers, 'answer')}{tries}. "
                 f"Also shown: {count(typed, 'typed line')}, {count(len(pops), 'reaction')}."))
    # The legend, under the time axis.
    lx = left
    mvg.append(f"stroke '#7c3aed' stroke-width 3 line {lx},{legend - 11} {lx},{legend + 3}")
    text.append(("#444444", 12, lx + 8, legend, "song change"))
    lx += 100
    mvg.append(f"stroke '#9aa0ad' stroke-width 3 line {lx},{legend - 11} {lx},{legend + 3}")
    text.append(("#444444", 12, lx + 8, legend, "stage empty"))
    lx += 100
    mvg.append(f"stroke-dasharray 5 3 stroke '#7c3aed' stroke-width 2 fill '#ede9fe' roundrectangle {lx},{legend - 11} {lx + 26},{legend + 3} 4,4")
    mvg.append("stroke-dasharray none")
    text.append(("#444444", 12, lx + 32, legend, "automatic bubble, shown 7 s"))
    lx += 210
    mvg.append(f"stroke '#b45309' stroke-width 2 fill '#fef3c7' roundrectangle {lx},{legend - 11} {lx + 26},{legend + 3} 4,4")
    text.append(("#444444", 12, lx + 32, legend, "typed words"))
    lx += 120
    mvg.append(f"stroke '#be185d' stroke-width 2 fill '#fce7f3' circle {lx + 6},{legend - 4} {lx + 11},{legend - 4}")
    text.append(("#444444", 12, lx + 16, legend, "reaction"))
    text.append(("#666666", 12, right - 210, legend, "seconds after the first song change"))
    cmd = [shutil.which("convert") or "convert", "-size", f"{w}x{legend + 14}", "xc:white"]
    fc = shutil.which("fc-match")
    font = fc and subprocess.run([fc, "-f", "%{file}", "sans"], capture_output=True, text=True).stdout
    if font and os.path.isfile(font):
        cmd += ["-font", font]
    cmd += ["-draw", " ".join(mvg)]
    for color, size, tx, ty, s in text:
        cmd += ["-stroke", "none", "-fill", color, "-pointsize", str(size), "-annotate", f"+{tx:.0f}+{ty:.0f}", s]
    cmd += ["-strip", path]
    subprocess.run(cmd, check=True)


def main():
    if len(sys.argv) < 3:
        print(__doc__.strip().splitlines()[0], file=sys.stderr)
        return 2
    try:
        names, cues, shown, pops, hushed = read_app(sys.argv[1])
        guests = [read_guest(p) for p in sys.argv[3:]]
    except (OSError, ValueError, KeyError) as e:
        print(f"cannot read the logs: {e}")
        return 1
    res = checks(cues, shown, guests)
    for k, (ok, detail) in res.items():
        print(f"{k}={int(ok)} {detail}")
    try:
        chart(sys.argv[2], names, cues, shown, pops, hushed)
    except (OSError, subprocess.CalledProcessError) as e:
        print(f"chart failed: {e}")
    auto = sum(b["kind"] in ("quip", "reply") for b in shown)
    songs = sum(k == "songChange" for _, k in cues)
    print(f"songs={songs} automatic={auto} words={sum(b['kind'] == 'words' for b in shown)} "
          f"reactions={len(pops)} hushed={hushed}")
    return 0 if all(ok for ok, _ in res.values()) else 1


if __name__ == "__main__":
    sys.exit(main())

"""presses.py <mpv ipc socket> <keys fifo> <join stderr> <chart png>

Journey E's listener: presses Next, Previous and Play/Pause twice through `mosh join
--keys-from-stdin`, and times each from the moment the key is written until mpv's own state
changes, as mpv reports it over its IPC socket. Prints one line per press:

    <key> <result> <ms> ms <property>=<value>

where result is the room's answer `mosh join` printed (or `none`) and ms is the delay, or `-`
when mpv did not change within 5 s. Then draws the timeline of mpv's track and pause state with
each press and its delay, as a PNG for the proof gallery. Exits 1 when a press did not reach mpv.

The chart holds no path, name or ticket: only the track titles of the journey's own fixture.
"""

import json
import os
import re
import socket
import sys
import threading
import time

from PIL import Image, ImageDraw, ImageFont

# The share takes one press a second and a member 5, then one every 2 s.
GAP_S = 2.2
WAIT_S = 5.0
STEPS = [
    ("next", "Next", "playlist-pos", 1),
    ("previous", "Previous", "playlist-pos", 0),
    ("play-pause", "PlayPause", "pause", True),
    ("play-pause", "PlayPause", "pause", False),
]


class Player:
    """mpv's playlist position, pause state and title, as its IPC events report them."""

    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(10)
        self.sock.connect(path)
        self.lock = threading.Condition()
        self.now = {}
        self.events = []  # (t, name, value)
        for i, name in enumerate(["playlist-pos", "pause", "media-title"], 1):
            cmd = {"command": ["observe_property", i, name]}
            self.sock.sendall(json.dumps(cmd).encode() + b"\n")
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        buf = b""
        self.sock.settimeout(None)
        while True:
            try:
                got = self.sock.recv(4096)
            except OSError:
                return
            if not got:
                return
            buf += got
            *lines, buf = buf.split(b"\n")
            for line in lines:
                try:
                    msg = json.loads(line)
                except ValueError:
                    continue
                if msg.get("event") == "property-change" and "data" in msg:
                    with self.lock:
                        self.now[msg["name"]] = msg["data"]
                        self.events.append((time.monotonic(), msg["name"], msg["data"]))
                        self.lock.notify_all()

    def wait(self, name, value, timeout):
        """The time mpv reported `name` as `value`, or None."""
        end = time.monotonic() + timeout
        with self.lock:
            while self.now.get(name) != value:
                left = end - time.monotonic()
                if left <= 0:
                    return None
                self.lock.wait(left)
            return next(t for t, n, v in reversed(self.events) if n == name and v == value)


def answers(path, action):
    """The room's answers to `action`, in order, as `mosh join` printed them."""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            text = f.read()
    except OSError:
        return []
    return re.findall(rf"^pressed {action} on \d+:\d+: (\w+)$", text, re.M)


def press(keys, player, join_err, key, action, name, value):
    """Writes `key` until the room answers it with Done, then waits for mpv. Returns the time it
    was written, the answer and the time mpv changed."""
    for _ in range(8):
        seen = len(answers(join_err, action))
        at = time.monotonic()
        os.write(keys, (key + "\n").encode())
        end = at + WAIT_S
        result = "none"
        while time.monotonic() < end:
            got = answers(join_err, action)
            if len(got) > seen:
                result = got[seen]
                break
            time.sleep(0.02)
        # The sharer tells the room which keys mpv offers a moment after it shares, so a first
        # press can come before it and be refused. Only a refusal is pressed again.
        if result in ("Done", "none"):
            return at, result, player.wait(name, value, max(0.0, end - time.monotonic()) + 0.5)
        time.sleep(GAP_S)
    return at, result, None


def chart(path, player, presses, t0, t1):
    w, h = 1000, 330
    left, right = 120, 30
    img = Image.new("RGB", (w, h), "white")
    d = ImageDraw.Draw(img)
    try:
        font = ImageFont.load_default(size=15)
        small = ImageFont.load_default(size=13)
    except TypeError:  # Pillow before 10.1 has only the small bitmap font
        font = small = ImageFont.load_default()
    span = max(t1 - t0, 1e-3)

    def x(t):
        return left + (w - left - right) * (t - t0) / span

    d.text((left, 12), "mpv as a listener presses keys from mosh join: track and play state, and each press's delay", fill="#111", font=font)
    d.text((left, 32), "delay: from the key written to mosh join until mpv reports the change (one machine, no relay)", fill="#666", font=small)
    lanes = {"playlist-pos": (70, 130), "pause": (170, 230)}
    d.text((12, 92), "track", fill="#444", font=font)
    d.text((12, 192), "state", fill="#444", font=font)
    colors = {0: "#8b5cf6", 1: "#14b8a6"}
    for name, (top, bottom) in lanes.items():
        changes = [(t, v) for t, n, v in player.events if n == name]
        titles = {}
        for t, n, v in player.events:
            if n == "media-title":
                pos = [pv for pt, pn, pv in player.events if pn == "playlist-pos" and pt <= t]
                if pos:
                    titles[pos[-1]] = v
        for i, (t, v) in enumerate(changes):
            start = max(t, t0)
            end = changes[i + 1][0] if i + 1 < len(changes) else t1
            if end <= t0:
                continue
            if name == "playlist-pos":
                fill = colors.get(v, "#999")
                label = f"{v + 1}. {titles.get(v, '')}".strip() if isinstance(v, int) else str(v)
            else:
                fill = "#d4d4d8" if v else "#22c55e"
                label = "paused" if v else "playing"
            d.rectangle([x(start), top, x(end), bottom], fill=fill)
            # A label that does not fit its stretch shrinks to the track number, or goes.
            room = x(end) - x(start) - 12
            for text in (label, label.split(".")[0] + "."):
                if d.textlength(text, font=font) <= room:
                    d.text((x(start) + 6, top + 20), text, fill="white" if fill != "#d4d4d8" else "#111", font=font)
                    break
    for at, key, result, changed in presses:
        d.line([x(at), 50, x(at), 250], fill="#111", width=2)
        ms = f"{(changed - at) * 1000:.0f} ms" if changed else "no change"
        d.text((x(at) + 4, 252), f"{key}", fill="#111", font=font)
        d.text((x(at) + 4, 272), f"{ms}", fill="#111", font=small)
        if changed:
            d.line([x(changed), 60, x(changed), 240], fill="#ef4444", width=1)
    for s in range(0, int(span) + 1, 2):
        d.text((x(t0 + s) - 4, 300), f"{s}s", fill="#666", font=small)
    img.save(path)


def main():
    ipc, keys_path, join_err, png = sys.argv[1:5]
    player = Player(ipc)
    if player.wait("playlist-pos", 0, 10) is None:
        print("mpv never reported its first track")
        return 1
    keys = os.open(keys_path, os.O_WRONLY)
    t0 = time.monotonic()
    # Long enough that the chart names the first track before the first press.
    time.sleep(2.0)
    presses = []
    ok = True
    for key, action, name, value in STEPS:
        at, result, changed = press(keys, player, join_err, key, action, name, value)
        presses.append((at, key, result, changed))
        ms = f"{(changed - at) * 1000:.0f}" if changed else "-"
        print(f"{key} {result} {ms} ms {name}={json.dumps(value)}", flush=True)
        ok = ok and result == "Done" and changed is not None
        time.sleep(GAP_S)
    os.close(keys)
    chart(png, player, presses, t0, time.monotonic())
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""cpu.py: how much CPU a process and everything it started use over a few seconds.

  cpu.py <pid> <seconds>
      Prints the CPU time the process and its descendants used in that time, as a percent of one
      core, such as 37.5. Two readings of /proc, <seconds> apart. A process that started or ended in
      between counts only for the time it was there. Exits 1 and prints nothing when the process is
      not there at the first reading.

Journey G uses it on the app, which `timeout` starts, so a web view's helper processes count too.
"""
import os
import sys
import time

sys.dont_write_bytecode = True


def parse_stat(data):
    """(parent pid, utime + stime in clock ticks) from a /proc/<pid>/stat line, or None."""
    # The name is in parentheses and may hold spaces and parentheses, so split after the last one.
    rest = data[data.rindex(")") + 2 :].split() if ")" in data else []
    try:
        return int(rest[1]), int(rest[11]) + int(rest[12])
    except (IndexError, ValueError):
        return None


def read_stat(pid):
    """The same for a process, or None when it is gone."""
    try:
        with open(f"/proc/{pid}/stat", encoding="utf-8", errors="replace") as f:
            return parse_stat(f.read())
    except OSError:
        return None


def tree_ticks(root):
    """Clock ticks the process `root` and its descendants have used so far, or None without `root`."""
    if read_stat(root) is None:
        return None
    children = {}
    ticks = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        st = read_stat(int(name))
        if st is not None:
            children.setdefault(st[0], []).append(int(name))
            ticks[int(name)] = st[1]
    total, todo = 0, [root]
    while todo:
        pid = todo.pop()
        total += ticks.get(pid, 0)
        todo.extend(children.get(pid, []))
    return total


def measure(root, seconds):
    """Percent of one core the tree of `root` used over `seconds`, or None without `root`."""
    t0, a = time.monotonic(), tree_ticks(root)
    if a is None:
        return None
    time.sleep(seconds)
    b = tree_ticks(root)
    if b is None:
        return None
    return 100 * (b - a) / os.sysconf("SC_CLK_TCK") / (time.monotonic() - t0)


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    pct = measure(int(sys.argv[1]), float(sys.argv[2]))
    if pct is None:
        sys.exit(1)
    print(f"{max(pct, 0):.1f}")


if __name__ == "__main__":
    main()

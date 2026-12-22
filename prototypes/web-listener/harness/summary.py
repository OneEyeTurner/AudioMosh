#!/usr/bin/env python3
"""summary.py <series dir> <chart.svg>"""
import glob
import math
import json
import os
import statistics
import sys

SER, SVG = sys.argv[1], sys.argv[2]
CONDS = ["clean", "rough"]
WHO = ["web", "native"]
LABEL = {"web": "Web page (Chromium)", "native": "App (mosh join, relay only)"}
COLOR = {"web": "#257de0", "native": "#f47230"}


def trial(path):
    m = json.load(open(os.path.join(path, "metrics.json")))
    meta = json.load(open(os.path.join(path, "meta.json")))
    out = {}
    for who in WHO:
        r = m[who]
        d = r["dropouts"]
        row = {
            "delay": r["delay_ms"]["median"],
            "delay_p5": r["delay_ms"]["p5"],
            "delay_p95": r["delay_ms"]["p95"],
            "clicks": r["clicks"],
            "drops": d["per_min"],
            "longest": d["longest_ms"],
            "gap_ms": d["gap_ms"],
        }
        if who == "web":
            row["ttfs"] = r["page_ms"]["firstSound"] + m["recorder_vs_page_ms"]
            row["cpu"] = 100 * r["cpu_s"] / meta["seconds"]
            row["lost"] = r["page_stats"]["gaps"]
            row["frames"] = r["page_stats"]["packets"]
            row["decode_errors"] = r["page_stats"]["decodeErrors"]
        else:
            row["ttfs"] = r["ttfs_ms"]
            row["cpu"] = 100 * r["cpu_s"] / (meta["seconds"] - 2)
        out[who] = row
    out["source_clicks"] = m["source_clicks"]
    out["seconds"] = meta["seconds"]
    link = os.path.join(path, "link.log")
    if os.path.exists(link):
        out["link"] = json.loads(open(link).read().strip().splitlines()[-1])
    return out


runs = {c: [trial(p) for p in sorted(glob.glob(os.path.join(SER, f"{c}-*", "")), key=lambda p: int(p.rstrip("/").rsplit("-", 1)[1]))
            if os.path.exists(os.path.join(p, "metrics.json"))] for c in CONDS}


def stat(c, who, key):
    xs = [t[who][key] for t in runs[c]]
    return statistics.median(xs), min(xs), max(xs)


def fmt(m, lo, hi, nd=0):
    f = (lambda x: f"{x:.{nd}f}")
    return f"{f(m)} ({f(lo)} to {f(hi)})"


rows = [
    ("End-to-end delay, ms", "delay", 1),
    ("Delay p5 to p95 inside a trial, ms", None, 1),
    ("Time to first sound, ms", "ttfs", 0),
    ("Dropouts per minute", "drops", 1),
    ("Longest dropout, ms", "longest", 0),
    ("CPU, % of one core", "cpu", 1),
]
head = "| | " + " | ".join(f"{LABEL[w].split(' (')[0]}, {c}" for c in CONDS for w in WHO) + " |"
print(head)
print("|---" * (1 + len(CONDS) * len(WHO)) + "|")
for name, key, nd in rows:
    cells = []
    for c in CONDS:
        for w in WHO:
            if key is None:
                lo = statistics.median(t[w]["delay_p5"] for t in runs[c])
                hi = statistics.median(t[w]["delay_p95"] for t in runs[c])
                cells.append(f"{lo:.1f} to {hi:.1f}")
            else:
                cells.append(fmt(*stat(c, w, key), nd))
    print(f"| {name} | " + " | ".join(cells) + " |")
print()
for c in CONDS:
    n = len(runs[c])
    lost = [t["web"]["lost"] for t in runs[c]]
    frames = [t["web"]["frames"] for t in runs[c]]
    errs = [t["web"]["decode_errors"] for t in runs[c]]
    clicks = {w: [t[w]["clicks"] for t in runs[c]] for w in WHO}
    src = [t["source_clicks"] for t in runs[c]]
    print(f"{c}: {n} trials; web frames {sum(frames)}, lost {sum(lost)} (per trial {lost}), decode errors {sum(errs)};"
          f" clicks matched web {clicks['web']} native {clicks['native']} of source {src}")
    if c == "rough":
        print("  link counts per trial:", [t.get("link") for t in runs[c]])


def chart(seconds):
    def axis(key):
        top = max(stat(c, w, key)[2] for c in CONDS for w in WHO) or 1
        step = next(s * 10 ** e for e in range(-1, 5) for s in (1, 2, 2.5, 5) if s * 10 ** e * 4 >= top)
        n = math.ceil(top / step)
        return n * step, [round(i * step, 1) if step < 1 else int(i * step) for i in range(n + 1)]

    PANELS = [(t, k, *axis(k)) for t, k in [("End-to-end delay (ms)", "delay"),
                                             ("Time to first sound (ms)", "ttfs"),
                                             ("Dropouts per minute", "drops")]]
    W, H = 960, 320
    PW, LEFT, TOP, ROWH = 250, 70, 92, 80
    INK, INK2, GRID, AXIS = "#191919", "#666666", "#e7e7e7", "#c2c2c2"
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" '
           'font-family="system-ui, -apple-system, Segoe UI, sans-serif">',
           f'<rect width="{W}" height="{H}" fill="#ffffff"/>',
           f'<text x="20" y="28" font-size="15" font-weight="600" fill="{INK}">Web listener against the app, both through one relay</text>',
           f'<text x="20" y="48" font-size="12" fill="{INK2}">Median of {len(runs["clean"])} clean and {len(runs["rough"])} rough '
           f'{seconds} s trials; the line spans the lowest to the highest trial.</text>']
    lx = 20
    for w in WHO:
        svg.append(f'<circle cx="{lx + 5}" cy="66" r="5" fill="{COLOR[w]}"/>')
        svg.append(f'<text x="{lx + 15}" y="70" font-size="12" fill="{INK}">{LABEL[w]}</text>')
        lx += 220
    for p, (title, key, xmax, ticks) in enumerate(PANELS):
        x0 = LEFT + p * (PW + 50)
        sx = lambda v: x0 + (min(v, xmax) / xmax) * (PW - 40)
        svg.append(f'<text x="{x0}" y="{TOP}" font-size="12" font-weight="600" fill="{INK}">{title}</text>')
        y_axis = TOP + 12 + ROWH * len(CONDS)
        for t in ticks:
            svg.append(f'<line x1="{sx(t):.1f}" y1="{TOP + 12}" x2="{sx(t):.1f}" y2="{y_axis}" stroke="{GRID}" stroke-width="1"/>')
            svg.append(f'<text x="{sx(t):.1f}" y="{y_axis + 16}" font-size="11" fill="{INK2}" text-anchor="middle">{t}</text>')
        svg.append(f'<line x1="{x0}" y1="{y_axis}" x2="{x0 + PW - 40}" y2="{y_axis}" stroke="{AXIS}" stroke-width="1"/>')
        for r, c in enumerate(CONDS):
            yc = TOP + 12 + ROWH * r
            if p == 0:
                svg.append(f'<text x="{LEFT - 12}" y="{yc + ROWH / 2 + 4}" font-size="12" fill="{INK}" text-anchor="end">{c.capitalize()}</text>')
            for k, w in enumerate(WHO):
                m, lo, hi = stat(c, w, key)
                y = yc + 26 + k * 28
                svg.append(f'<line x1="{sx(lo):.1f}" y1="{y}" x2="{sx(hi):.1f}" y2="{y}" stroke="{COLOR[w]}" stroke-width="2" stroke-linecap="round"/>')
                svg.append(f'<circle cx="{sx(m):.1f}" cy="{y}" r="5" fill="{COLOR[w]}" stroke="#ffffff" stroke-width="2"/>')
                label = f"{m:.1f}" if key == "drops" else f"{m:.0f}"
                svg.append(f'<text x="{max(sx(hi), sx(m)) + 9:.1f}" y="{y + 4}" font-size="11" fill="{INK}">{label}</text>')
    svg.append(f'<text x="20" y="{H - 12}" font-size="11" fill="{INK2}">First sound: the page from page load, '
               'the app from process start. CPU and the table are in docs/design/web-listener.md.</text>')
    svg.append("</svg>")
    open(SVG, "w").write("\n".join(svg) + "\n")


chart(round(statistics.median(t["seconds"] for c in CONDS for t in runs[c])))

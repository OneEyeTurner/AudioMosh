"""seat.py: how far journey T's pinned alien is drawn from its seat, in a screenshot.

  seat.py <png> <view> <near>

e2e/saucers.js pins an alien before verify.sh takes the screenshot: a magenta dot at the centre of
the alien's own SVG, and a green square around its seat, drawn in the saucer's dome. With the
rider put out, the rider carries the square, so neither shows, and a blue square over the seat, drawn outside the rider, shows the dome is in the shot.
<view> is the page's `<w>x<h>@<device pixel ratio>` and <near> the `x,y,w,h` box, in CSS pixels,
to look in. Prints the centre of each color in device pixels and the distance from the dot to the
green square: `alien=<x>,<y> seat=<x>,<y> ref=<x>,<y> off=<px>`, with `none` for a color that has
fewer than 8 pixels in the box. Exits 1 when the screenshot is not the page's size, so the box
would point elsewhere.
"""

import subprocess
import sys

import numpy as np

MIN_PIXELS = 8


def main() -> int:
    png, view, near = sys.argv[1:4]
    size, dpr = view.split("@")
    w, h = (round(int(v) * float(dpr)) for v in size.split("x"))
    raw = subprocess.run(["convert", png, "-depth", "8", "rgb:-"], capture_output=True, check=True).stdout
    if len(raw) != w * h * 3:
        print(f"size={len(raw) // 3} pixels, not the page's {w}x{h}")
        return 1
    img = np.frombuffer(raw, np.uint8).reshape(h, w, 3).astype(int)
    x, y, bw, bh = (round(float(v) * float(dpr)) for v in near.split(","))
    x0, y0, x1, y1 = max(x, 0), max(y, 0), min(x + bw, w), min(y + bh, h)
    r, g, b = (img[y0:y1, x0:x1, i] for i in range(3))

    def centre(mask: np.ndarray) -> tuple[float, float] | None:
        ys, xs = np.nonzero(mask)
        return None if len(xs) < MIN_PIXELS else (x0 + float(xs.mean()), y0 + float(ys.mean()))

    alien = centre((r >= 200) & (b >= 200) & (g <= 70))
    seat = centre((g >= 200) & (r <= 70) & (b <= 70))
    ref = centre((b >= 200) & (r <= 70) & (g <= 70))
    say = lambda p: "none" if p is None else f"{p[0]:.1f},{p[1]:.1f}"
    off = "none" if alien is None or seat is None else f"{np.hypot(alien[0] - seat[0], alien[1] - seat[1]):.1f}"
    print(f"alien={say(alien)} seat={say(seat)} ref={say(ref)} off={off}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

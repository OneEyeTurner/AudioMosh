"""Makes the twelve test covers that sizes.tsv measured, into the folder given.

python3 covers.py <out dir>

Four covers crop pictures that ship with Go and LibreOffice on a Linux machine (two photos of
people on a stage, an illustration, a logo on white) and are skipped where those files are
missing. They are not committed: they are other people's pictures. The other eight are drawn
here: a texture, a gradient, the gradient with film grain, flat shapes with type, a dark glow,
an op-art pattern, a collage and clouds.
"""
import math
import os
import random
import sys

from PIL import Image, ImageDraw, ImageFilter, ImageFont

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
random.seed(7)
S = 512
GO_PHOTO = "/usr/local/go1.25.1/src/image/testdata/video-001.jpeg"
LO_SPLASH = "/usr/lib/libreoffice/program/intro-highres.png"
LO_SAND = "/usr/lib/libreoffice/share/gallery/personas/sand/preview.png"


def save(im, name):
    im.convert("RGB").save(os.path.join(out, f"{name}.png"))


def have(path):
    return os.path.exists(path)


if have(GO_PHOTO):
    photo = Image.open(GO_PHOTO).convert("RGB")
    save(photo.crop((0, 0, 103, 103)), "01-photo-stage")
    save(photo.crop((47, 0, 150, 103)), "11-photo-two")
if have(LO_SPLASH):
    splash = Image.open(LO_SPLASH).convert("RGB")
    save(splash.crop((744, 0, 1000, 256)), "02-illustration")
    save(splash.crop((60, 0, 316, 256)), "03-logo-on-white")
if have(LO_SAND):
    save(Image.open(LO_SAND).convert("RGB").crop((200, 0, 300, 100)), "04-texture")

g = Image.new("RGB", (S, S))
px = g.load()
for y in range(S):
    for x in range(S):
        t = (x + y) / (2 * S)
        px[x, y] = (int(240 * (1 - t) + 40 * t), int(90 * (1 - t) + 60 * t), int(80 * (1 - t) + 200 * t))
save(g, "05-gradient")

grain = g.copy()
px = grain.load()
for y in range(S):
    for x in range(S):
        n = random.gauss(0, 18)
        px[x, y] = tuple(max(0, min(255, int(c + n))) for c in px[x, y])
save(grain, "06-film-grain")

flat = Image.new("RGB", (S, S), (242, 226, 196))
d = ImageDraw.Draw(flat)
d.ellipse((90, 90, 420, 420), fill=(214, 72, 52))
d.polygon([(256, 60), (470, 450), (42, 450)], outline=(30, 30, 40), width=14)
try:
    font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 56)
except OSError:
    font = ImageFont.load_default()
d.text((40, 440), "LOW TIDE", fill=(30, 30, 40), font=font)
save(flat, "07-flat-type")

glow = Image.new("RGB", (S, S), (6, 6, 10))
ImageDraw.Draw(glow).ellipse((150, 150, 360, 360), fill=(120, 40, 200))
save(glow.filter(ImageFilter.GaussianBlur(60)), "08-dark-glow")

op = Image.new("RGB", (S, S))
px = op.load()
for y in range(S):
    for x in range(S):
        v = 255 if int(math.hypot(x - S / 2, y - S / 2) / 6) % 2 else 0
        px[x, y] = (v, v, v)
save(op, "09-op-art")

if have(GO_PHOTO) and have(LO_SPLASH):
    collage = Image.new("RGB", (S, S))
    sources = [photo, splash.crop((744, 0, 1000, 256))]
    for _ in range(40):
        src = random.choice(sources)
        w = random.randint(60, 200)
        x0, y0 = random.randint(0, src.width - 30), random.randint(0, src.height - 30)
        piece = src.crop((x0, y0, min(src.width, x0 + 60), min(src.height, y0 + 60))).resize((w, w))
        collage.paste(piece, (random.randint(-40, S - 40), random.randint(-40, S - 40)))
    save(collage, "10-collage")

clouds = Image.effect_noise((S, S), 60).filter(ImageFilter.GaussianBlur(8))
save(Image.merge("RGB", (clouds.point(lambda v: v // 2 + 40), clouds.point(lambda v: v // 2 + 90), clouds.point(lambda v: 200))), "12-clouds")

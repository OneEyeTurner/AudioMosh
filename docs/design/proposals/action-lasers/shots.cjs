// Retakes the proposal's pictures from index.html on Playwright's fake clock, so every frame is
// the same on every run. Usage: node shots.cjs [out-dir]. Needs Playwright and Python 3 with Pillow.
const { chromium } = require("playwright");
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const OUT = path.resolve(process.argv[2] ?? path.join(__dirname, "media"));
const TMP = fs.mkdtempSync(path.join(require("os").tmpdir(), "lasers-"));
const URL = `file://${path.join(__dirname, "index.html")}`;
fs.mkdirSync(OUT, { recursive: true });
const numbers = {};

async function open(browser, { w = 1280, h = 860, dsf = 2 } = {}) {
  const p = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: dsf });
  p.on("pageerror", (e) => { console.error("page error:", e); process.exitCode = 1; });
  await p.clock.install({ time: 0 });
  await p.goto(URL);
  await p.clock.runFor(900);
  return p;
}
async function until(p, fn, arg) {
  for (let i = 0; i < 500; i++) {
    if (await p.evaluate(fn, arg)) return;
    await p.clock.runFor(16);
  }
  throw new Error(`timed out: ${fn}`);
}
const pick = (p, name, value) => p.check(`input[name="${name}"][value="${value}"]`, { force: true });
const appBox = (p) => p.evaluate(() => { const r = document.querySelector("#app").getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: r.height }; });
/** A box around the latest shot's firing point and target, in page pixels. */
async function shotBox(p, w = 560, h = 300) {
  return p.evaluate(([w, h]) => {
    const s = window.__proto.shots.at(-1), a = document.querySelector("#app").getBoundingClientRect();
    const fx = s.firing.x, fy = s.firing.y, tx = s.to.x, ty = s.to.y;
    const cx = (fx + tx) / 2 + a.left, cy = (fy + ty) / 2 + a.top;
    return { x: Math.max(a.left, Math.min(a.right - w, cx - w / 2)), y: Math.max(a.top, Math.min(a.bottom - h, cy - h / 2)), width: w, height: h };
  }, [w, h]);
}
const png = (name) => path.join(TMP, `${name}.png`);
/** Fires `action` from the guest whose saucer is farthest from `aim`, so the swoop shows. */
function fireFar(p, action, aim) {
  return p.evaluate(([action, aim]) => {
    const P = window.__proto, t = document.querySelector(`[data-aim="${aim}"]`).getBoundingClientRect(), a = document.querySelector("#app").getBoundingClientRect();
    let best = null, bestD = -1;
    for (const c of P.crafts.values()) {
      if (c.idx === 0 || typeof P.plan(c.idx, action) === "string") continue;
      const d = Math.hypot(c.x + a.left - (t.left + t.right) / 2, c.y + a.top - (t.top + t.bottom) / 2);
      if (d > bestD && d < 700) { best = c.idx; bestD = d; }
    }
    P.act(best, P.plan(best, action));
    return best;
  }, [action, aim]);
}
function py(script, ...args) { execFileSync("python3", ["-c", script, ...args], { stdio: "inherit" }); }
const STACK = `
import sys
from PIL import Image
out, gap, *files = sys.argv[1:]
ims = [Image.open(f).convert("RGB") for f in files]
w = max(i.width for i in ims); h = sum(i.height for i in ims) + int(gap) * (len(ims) - 1)
c = Image.new("RGB", (w, h), (11, 13, 18)); y = 0
for i in ims: c.paste(i, (0, y)); y += i.height + int(gap)
c.save(out, quality=82, method=6)`;
const WEBP = `
import sys
from PIL import Image
Image.open(sys.argv[1]).convert("RGB").save(sys.argv[2], quality=82, method=6)`;
const ANIM = `
import sys
from PIL import Image
out, ms, *files = sys.argv[1:]
fr = [Image.open(f).convert("RGB") for f in files]
fr[0].save(out, save_all=True, append_images=fr[1:], duration=int(ms), loop=0, quality=75, method=6)`;
const webp = (name) => py(WEBP, png(name), path.join(OUT, `${name}.webp`));

(async () => {
  const browser = await chromium.launch();

  // The three beam and scorch styles, each on a guest's Skip, mid-flight and 0.45 s after the hit.
  for (const [style, letter] of [["bolt", "a"], ["beam", "b"], ["zap", "c"]]) {
    const p = await open(browser);
    await pick(p, "style", style);
    await fireFar(p, "skip", "skip");
    await p.clock.runFor(80);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.fireAt + { bolt: (s.hitAt - s.fireAt) * 0.5, beam: 190, zap: 40 }[s.style]; });
    const box = await shotBox(p, 520, 280);
    await p.screenshot({ path: png(`${letter}-beam`), clip: box });
    await until(p, () => { const s = window.__proto.shots.at(-1); return !s || s.done || performance.now() >= s.hitAt + 450; });
    await p.screenshot({ path: png(`${letter}-scorch`), clip: box });
    py(STACK, path.join(OUT, `style-${letter}.webp`), "6", png(`${letter}-beam`), png(`${letter}-scorch`));
    await p.close();
  }

  // Style A from the swoop to the cooled scorch, 30 frames a second.
  {
    const p = await open(browser, { dsf: 1 });
    await fireFar(p, "skip", "skip");
    await p.clock.runFor(70);
    const box = await shotBox(p, 520, 280);
    const frames = [];
    for (let i = 0; i < 54; i++) { const f = path.join(TMP, `anim-${i}.png`); await p.screenshot({ path: f, clip: box }); frames.push(f); await p.clock.runFor(33); }
    py(ANIM, path.join(OUT, "shot.webp"), "33", ...frames);
    await p.close();
  }

  // Sixteen members: one shot in flight, three at work in menus.
  {
    const p = await open(browser);
    await pick(p, "n", "16");
    await p.clock.runFor(300);
    await p.evaluate(() => { const P = window.__proto; P.setBusy(3, "library"); P.setBusy(6, "settings"); P.setBusy(9, "sequencer"); });
    await p.clock.runFor(1600);
    await fireFar(p, "enqueue", "queue");
    await p.clock.runFor(80);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.fireAt + (s.hitAt - s.fireAt) * 0.8; });
    await p.screenshot({ path: png("room-16"), clip: await appBox(p) });
    webp("room-16");
    await p.close();
  }

  // The tech effect, animated: a member in the Library hovers over the queue.
  {
    const p = await open(browser, { dsf: 1 });
    await p.evaluate(() => window.__proto.setBusy(2, "library"));
    await p.clock.runFor(1200);
    const box = await p.evaluate(() => { const q = document.querySelector('[data-aim="queue"]').getBoundingClientRect(); return { x: q.right - 360, y: q.top - 110, width: 360, height: 190 }; });
    const frames = [];
    for (let i = 0; i < 45; i++) { const f = path.join(TMP, `tech-${i}.png`); await p.screenshot({ path: f, clip: box }); frames.push(f); await p.clock.runFor(40); }
    py(ANIM, path.join(OUT, "tech.webp"), "40", ...frames);
    await p.close();
  }

  // Your own menu: your saucer at the Library's edge, the others under the dialog.
  {
    const p = await open(browser);
    await p.evaluate(() => { const P = window.__proto; P.setBusy(3, "settings"); P.openSheet("library"); });
    await p.clock.runFor(1500);
    await p.screenshot({ path: png("my-menu"), clip: await appBox(p) });
    webp("my-menu");
    await p.close();
  }

  // Reduced motion: an outline with the shooter's alien, no beam, saucers parked.
  {
    const p = await open(browser);
    await p.click("#motion");
    await p.evaluate(() => window.__proto.setBusy(2, "library"));
    await p.clock.runFor(400);
    await p.evaluate(() => { const P = window.__proto; P.act(1, P.plan(1, "skip")); });
    await p.clock.runFor(500);
    await p.screenshot({ path: png("reduced"), clip: await appBox(p) });
    webp("reduced");
    await p.close();
  }

  // Light theme: dee removes her row (the scorch stays where it was) as bo's bolt flies to Skip.
  {
    const p = await open(browser);
    await p.click("#light");
    await p.evaluate(() => { const P = window.__proto, row = P.R.queue.find((q) => q.owner === 3 && q !== P.R.queue[0]); P.act(3, { k: "remove", id: row.id }); });
    await p.clock.runFor(150);
    await fireFar(p, "skip", "skip");
    await p.clock.runFor(80);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.fireAt + (s.hitAt - s.fireAt) * 0.8; });
    await p.screenshot({ path: png("light"), clip: await appBox(p) });
    webp("light");
    await p.close();
  }

  // Hidden targets: a row scrolled away lands on its list's edge; a row Open mode does not show
  // here lands on its owner's card; a card below a narrow window sends the beam to the edge.
  {
    const p = await open(browser);
    await p.click("#b-hidden");
    await p.clock.runFor(400);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.hitAt + 120; });
    const q = await p.evaluate(() => { const r = document.querySelector('[data-aim="queue"]').getBoundingClientRect(); return { x: r.left - 10, y: r.top - 120, width: r.width + 20, height: r.height + 140 }; });
    await p.screenshot({ path: png("hidden-row"), clip: q });
    py(WEBP, png("hidden-row"), path.join(OUT, "hidden-row.webp"));
    await p.close();
  }
  {
    const p = await open(browser);
    await p.click("#b-open");
    await p.clock.runFor(300);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.hitAt + 100; });
    await p.screenshot({ path: png("hidden-open"), clip: await shotBox(p, 620, 360) });
    py(WEBP, png("hidden-open"), path.join(OUT, "hidden-open.webp"));
    await p.close();
  }
  {
    const p = await open(browser, { w: 700, h: 860 });
    await p.click("#b-off");
    await p.clock.runFor(400);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.hitAt + 60; });
    await p.screenshot({ path: png("narrow-edge"), clip: await appBox(p) });
    webp("narrow-edge");
    await p.close();
  }

  // Ten quick seeks by the track's owner: one shot, at the last point.
  {
    const p = await open(browser);
    const before = await p.evaluate(() => ({ ...window.__proto.stats }));
    await p.click("#b-seek");
    await p.clock.runFor(1200);
    await until(p, () => { const s = window.__proto.shots.at(-1); return s && performance.now() >= s.hitAt + 150; });
    const after = await p.evaluate(() => ({ ...window.__proto.stats }));
    numbers.seeks = { applied: after.applied - before.applied, shots: after.sent - before.sent };
    await p.screenshot({ path: png("seeks"), clip: await shotBox(p, 620, 260) });
    py(WEBP, png("seeks"), path.join(OUT, "seeks.webp"));
    await p.close();
  }

  // Sixteen members mashing for 4 s: the room's limits and the cap of 6 beams on screen.
  {
    const p = await open(browser);
    await pick(p, "n", "16");
    await p.clock.runFor(300);
    await p.evaluate(() => { Math.random = (() => { let s = 7; return () => ((s = (s * 16807) % 2147483647) / 2147483647); })(); });
    await p.click("#b-mash");
    await until(p, () => window.__proto.shots.filter((s) => !s.done && performance.now() >= s.fireAt && performance.now() < s.hitAt).length >= 4);
    await p.screenshot({ path: png("mash"), clip: await appBox(p) });
    webp("mash");
    await p.clock.runFor(4500);
    numbers.mash = await p.evaluate(() => ({ ...window.__proto.stats }));
    await p.close();
  }

  // Everyone presses Skip on the same song: one applies, the rest are no-ops.
  {
    const p = await open(browser);
    await pick(p, "n", "16");
    await p.clock.runFor(300);
    const before = await p.evaluate(() => ({ ...window.__proto.stats }));
    await p.click("#b-skip");
    await p.clock.runFor(1500);
    const after = await p.evaluate(() => ({ ...window.__proto.stats }));
    numbers.skips = { pressed: after.actions - before.actions, applied: after.applied - before.applied, shots: after.sent - before.sent };
    await p.close();
  }

  await browser.close();
  fs.writeFileSync(path.join(OUT, "numbers.json"), `${JSON.stringify(numbers, null, 2)}\n`);
  console.log(JSON.stringify(numbers));
})();

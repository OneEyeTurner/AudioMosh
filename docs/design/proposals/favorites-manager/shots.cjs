// Takes every shot of the favorites manager proposal into shots/, as WebP.
//
//   node docs/design/proposals/favorites-manager/shots.cjs            every shot
//   ONLY=manager,flow node docs/design/proposals/favorites-manager/shots.cjs
//
// Needs Playwright's Chromium and ffmpeg with libwebp. Stills are at 2x; the flow animation is
// at 1x to stay small.
const { chromium } = require("playwright");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const HERE = __dirname;
const OUT = path.join(HERE, "shots");
const URL = "file://" + path.join(HERE, "index.html");
const ONLY = process.env.ONLY ? new Set(process.env.ONLY.split(",")) : null;
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "fav-shots-"));
fs.mkdirSync(OUT, { recursive: true });

function webp(png, out, quality = 82) {
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-i", png, "-c:v", "libwebp", "-quality", String(quality), out]);
}

async function open(page, hash) {
  await page.goto(URL + "#" + hash);
  await page.reload();
  await page.evaluate(() => window.proto.ready);
  await page.waitForTimeout(250);
}

/** One still: `hash` sets the switches, `steps` drives the page, `target` is what to shoot. */
async function still(page, name, hash, steps, target = "#frame") {
  if (ONLY && !ONLY.has(name)) return;
  await open(page, hash);
  if (steps) await steps(page);
  await page.waitForTimeout(450);
  const png = path.join(tmp, name + ".png");
  await page.locator(target).screenshot({ path: png });
  webp(png, path.join(OUT, name + ".webp"));
  console.log("shot", name);
}

const heart = (p) => p.click("#stage-heart");
const openTop = async (p) => { await p.click("#open-top"); await p.waitForTimeout(250); };
const type = (s) => async (p) => { await p.keyboard.type(s, { delay: 40 }); };
const keys = (...ks) => async (p) => { for (const k of ks) { await p.keyboard.press(k); await p.waitForTimeout(60); } };
const seq = (...fs) => async (p) => { for (const f of fs) await f(p); };

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1440, height: 860 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("request", (r) => { if (!/^(file|data):/.test(r.url())) errors.push("request " + r.url()); });

  // The room and the three places for the button.
  await still(page, "room", "place=top", seq(heart, (p) => p.waitForTimeout(300)));
  await still(page, "button-top", "place=top", null, ".hdr");
  await still(page, "button-queue", "place=queue", null, ".queue .head");
  await still(page, "button-stage", "place=stage", heart, ".stage");
  await still(page, "button-queue-narrow", "place=queue&width=narrow", null, ".mainarea");

  // The manager.
  await still(page, "manager", "", seq(heart, (p) => p.waitForTimeout(4200), openTop));
  await still(page, "search", "open=1", seq(type("satel"), keys("ArrowDown", "ArrowDown")), ".fm");
  await still(page, "search-accents", "open=1", type("senor"), ".fm");
  await still(page, "select", "open=1", keys("ArrowDown", "ArrowDown", "Space", "ArrowDown", "ArrowDown", "Space", "ArrowDown", "Space"), ".fm");
  await still(page, "undo", "open=1", keys("ArrowDown", "Space", "ArrowDown", "Space", "ArrowDown", "Space", "Delete"), ".fm");
  await still(page, "sort-artist", "open=1&sort=artist", null, ".fm");
  await still(page, "no-match", "open=1", type("zzz top"), ".fm");
  await still(page, "empty", "open=1&data=empty", null, ".fm");
  await still(page, "lobby", "open=1&room=lobby", keys("ArrowDown"), ".fm");

  // Layouts, covers and the icons for a song with none.
  for (const l of ["compact", "list", "grid"]) await still(page, `layout-${l}`, `open=1&layout=${l}`, null, ".fm");
  for (const ph of ["note", "vinyl", "bars"]) await still(page, `no-cover-${ph}`, `open=1&ph=${ph}`, type("mp3"), ".fm .list");
  for (const t of ["64", "128"]) await still(page, `grid-${t}`, `open=1&layout=grid&thumb=${t}`, null, ".fm .list");

  // Themes, motion and a narrow window.
  await still(page, "light", "open=1&theme=light", type("satel"));
  await still(page, "light-grid", "open=1&theme=light&layout=grid&ph=note");
  await still(page, "reduced", "open=1&motion=reduce", keys("ArrowDown", "Delete"), ".fm");
  await still(page, "narrow", "open=1&width=narrow", keys("ArrowDown", "Space", "ArrowDown", "Space"));
  await still(page, "narrow-room", "width=narrow&place=top");

  // The whole keyboard journey as one animation: search, move, select, remove, undo.
  if (!ONLY || ONLY.has("flow")) {
    const small = await browser.newPage({ viewport: { width: 1440, height: 860 }, deviceScaleFactor: 1 });
    await open(small, "open=1");
    const frames = [];
    const snap = async (hold = 1) => {
      await small.waitForTimeout(220);
      const f = path.join(tmp, `flow-${String(frames.length).padStart(3, "0")}.png`);
      await small.locator(".fm").screenshot({ path: f });
      frames.push(f);
      for (let k = 1; k < hold; k++) { const d = path.join(tmp, `flow-${String(frames.length).padStart(3, "0")}.png`); fs.copyFileSync(f, d); frames.push(d); }
    };
    await snap(3);
    for (const c of "satel") { await small.keyboard.type(c); await snap(); }
    await snap(2);
    for (const k of ["ArrowDown", "ArrowDown", "Space", "ArrowDown", "Space", "Shift+ArrowDown"]) { await small.keyboard.press(k); await snap(); }
    await snap(2);
    await small.keyboard.press("Delete"); await snap(4);
    await small.keyboard.press("Control+z"); await snap(4);
    await small.keyboard.press("Escape"); await snap(); // clears the selection
    await small.keyboard.press("Escape"); await snap(3); // clears the search
    execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-framerate", "2.5", "-i", path.join(tmp, "flow-%03d.png"), "-c:v", "libwebp_anim", "-quality", "70", "-loop", "0", path.join(OUT, "flow.webp")]);
    console.log("shot flow");
    await small.close();
  }

  await browser.close();
  fs.rmSync(tmp, { recursive: true, force: true });
  if (errors.length) { console.error(errors.join("\n")); process.exit(1); }
})();

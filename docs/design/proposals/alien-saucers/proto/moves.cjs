// The pictures of the dance rounds for PR #153, taken from ../review.html on Playwright's fake
// clock, so every pose lands on its beat. Needs Playwright with Chromium, git and ffmpeg.
//   node moves.cjs <out dir>            every picture
//   ONLY=patterns,spacing node moves.cjs <out dir>   just those jobs
// moves: moves.webp, the uncommon and rare moves mid-move, and moves-legendary.webp, the nine legendary ones.
// still: moves-still.webp, all their reduced-motion stills. anim: moves-anim.webp, three legendary moves in a room of four.
// swarm: swarm.webp, a room of eight with a showpiece's cue. patterns: patterns.webp and patterns-narrow.webp, the seven
// swarm patterns with sixteen members. spacing: spacing.webp, sixteen in a narrow window before and after breathing room.
// mosh: mosh.webp, the mosh pit with sixteen. reacts: reacts.webp, reacts-still.webp and reacts-anim.webp, the reactions
// on a saucer. reactions: reactions.webp, reactions-narrow.webp, reactions-still.webp, the picker and reactions in a room.
const { chromium } = require("playwright");
const { execFileSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const PAGE = `file://${path.resolve(__dirname, "../review.html")}`;
const out = path.resolve(process.argv[2] ?? ".");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "moves-"));
// The page before breathing room, for spacing.webp's "before".
const BEFORE_SHA = "8fd1e7e";
// How far into each move its picture is taken.
const AT = { warp: 0.22, dome: 0.37, crop: 0.458, peek: 0.68, pogo: 0.42, gravity: 0.5, moon: 0.27, limbo: 0.62, nova: 0.86, loop: 0.52,
  cow: 0.51, mother: 0.5, hole: 0.3, rings: 0.5, meteor: 0.175, disco: 0.52, clone: 0.75, mega: 0.45, hyper: 0.23 };
// How far below the usual spot a saucer waits, for moves that rise out of the picture.
const DOWN = { loop: 50, mega: 70 };

function webp(png, name, quality = 82) {
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-i", png, "-c:v", "libwebp", "-quality", String(quality), path.join(out, `${name}.webp`)]);
  console.log(`wrote ${name}.webp`);
}

async function open(browser, { reduce = false, width = 1100, height = 720, url = PAGE } = {}) {
  const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, reducedMotion: reduce ? "reduce" : "no-preference" });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => { throw e; });
  await page.clock.install({ time: 0 });
  await page.goto(url);
  // Time moves only when runFor says, so a picture is taken on the frame it asks for.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 50));
  await page.clock.runFor(600);
  return page;
}

/** A room of n with music off, your saucer held still in the open sky nearest the bottom middle, and `down` px lower. */
async function solo(page, n, down = 0) {
  await page.evaluate(([n, down]) => {
    if (state.music) $("#music").click();
    state.n = n;
    buildRoom();
    run();
    const b = world.bounds, aim = { x: b.w / 2, y: b.h * 0.7 };
    const far = (q) => Math.hypot(q.x - aim.x, q.y - aim.y);
    const spot = world.sky.length ? world.sky.reduce((p, q) => (far(q) < far(p) ? q : p)) : aim;
    const x = spot.x, y = spot.y + down;
    const c = crafts[0];
    Object.assign(c, { x, y, vx: 0, vy: 0 });
    Object.assign(world.swarm, { x, y, tx: x, ty: y, until: 1e15 });
    for (const o of crafts.slice(1)) Object.assign(o, { x: x + 160, y: y + 20, vx: 0, vy: 0 });
  }, [n, down]);
}

/** Starts a move on your saucer and runs the clock to `at` of the way through it. */
async function play(page, id, at) {
  await page.click(`[data-move="${id}"]`);
  const ms = await page.evaluate((at) => {
    const m = manual.find((x) => x.who === ME);
    return (m.start + (m.end - m.start) * at) * BEAT_MS - songMs();
  }, at);
  await page.clock.runFor(Math.max(0, Math.round(ms)));
}

async function around(page, w, h, dx = 0, dy = 0) {
  const { x, y } = await page.evaluate(() => {
    const a = app.getBoundingClientRect();
    return { x: a.left + crafts[0].x, y: a.top + crafts[0].y };
  });
  return { x: x - w / 2 + dx, y: y - h / 2 + dy, width: w, height: h };
}

/** Pictures on one sheet, each with its caption: by default a move's emote, name and rarity. */
async function sheet(browser, cells, name, title, cols, [w, h] = [290, 250]) {
  const page = await (await browser.newContext({ viewport: { width: 960, height: 400 }, deviceScaleFactor: 2 })).newPage();
  const figs = cells.map((c) => `<figure><img src="data:image/png;base64,${c.png.toString("base64")}"><figcaption>${c.caption ?? `<b>${c.emote} ${c.name}</b> · <span class="${c.rarity}">${c.rarity}</span>`}</figcaption></figure>`).join("");
  await page.setContent(`<style>
    body { margin: 0; padding: 14px; background: #0b0d12; color: #e8eaf0; font: 14px/1.3 system-ui, sans-serif; width: max-content; }
    h1 { margin: 0 0 10px; font-size: 15px; font-weight: 650; }
    .grid { display: grid; grid-template-columns: repeat(${cols}, ${w}px); gap: 10px; }
    figure { margin: 0; border: 1px solid #242a36; border-radius: 12px; overflow: hidden; background: #12151c; }
    img { display: block; width: ${w}px; height: ${h}px; } .muted { color: #9aa3b5; }
    figcaption { padding: 6px 10px; } .uncommon { color: #86efac; } .rare { color: #93c5fd; } .legendary { color: #fbbf24; }
  </style><h1>${title}</h1><div class="grid">${figs}</div>`);
  const png = path.join(tmp, `${name}.png`);
  await page.locator("body").screenshot({ path: png });
  webp(png, name);
}

async function grid(browser, reduce) {
  // Tall enough for open sky under the cards, so each pose shows on plain sky.
  const page = await open(browser, { reduce, height: 900 });
  const moves = await page.evaluate(() => MOVES.map((m) => ({ id: m.id, name: m.name, emote: m.emote, rarity: m.rarity })));
  const cells = [];
  for (const m of moves) {
    await solo(page, m.id === "mother" ? 2 : 1, DOWN[m.id] ?? 0);
    await play(page, m.id, AT[m.id]);
    cells.push({ ...m, png: await page.screenshot({ clip: await around(page, 232, 200, 12, 40 - (DOWN[m.id] ?? 0)) }) });
    await page.clock.runFor(3000);
  }
  await page.context().close();
  if (reduce) return sheet(browser, cells, "moves-still", "Reduced motion: each move is a still pose, its emote and its name, for as long as the move lasts", 5);
  await sheet(browser, cells.filter((c) => c.rarity !== "legendary"), "moves", "The uncommon and rare moves, mid-move", 5);
  await sheet(browser, cells.filter((c) => c.rarity === "legendary"), "moves-legendary", "The nine legendary moves, mid-move", 3);
}

async function anim(browser) {
  const page = await open(browser);
  await page.evaluate(() => { state.n = 4; buildRoom(); run(); });
  await solo(page, 4);
  await page.evaluate(() => { if (!state.music) $("#music").click(); });
  const clip = await around(page, 460, 340, 0, 30);
  let f = 0;
  const shoot = async (ms) => {
    for (let t = 0; t < ms; t += 83) {
      await page.clock.runFor(83);
      await page.screenshot({ clip, path: path.join(tmp, `f${String(f++).padStart(4, "0")}.png`) });
    }
  };
  await shoot(600);
  for (const id of ["hole", "clone", "mega"]) {
    await page.click(`[data-move="${id}"]`);
    const ms = await page.evaluate(() => { const m = manual.find((x) => x.who === ME); return m.end * BEAT_MS - songMs(); });
    await shoot(ms + 500);
  }
  await page.context().close();
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-framerate", "12", "-i", path.join(tmp, "f%04d.png"), "-vf", "scale=690:-1:flags=lanczos",
    "-loop", "0", "-quality", "68", path.join(out, "moves-anim.webp")]);
  console.log(`wrote moves-anim.webp (${f} frames)`);
}

async function swarm(browser) {
  const page = await open(browser);
  // Run to the second scheduled showpiece's cue, half a beat after "watch!".
  const ms = await page.evaluate(() => {
    const now = songMs() / BEAT_MS, at = [];
    for (let s = 0; at.length < 2; s++) { const p = scheduled(s); if (p && p.call > now + 8) at.push(p.call); }
    return (at[1] + 0.5) * BEAT_MS - songMs();
  });
  await page.clock.runFor(Math.round(ms));
  const png = path.join(tmp, "swarm.png");
  await page.locator("#app").screenshot({ path: png });
  webp(png, "swarm");
  await page.context().close();
}

/** A room of 16 that everyone's song makes dance, in the swarm pattern given ("" for the page's own pick). */
async function room16(page, pattern) {
  await page.check('input[name=n][value="16"]');
  await page.check("input[name=loves][value=few]");
  if (pattern !== undefined) await page.selectOption("#pattern", pattern);
}

async function patterns(browser) {
  for (const narrow of [false, true]) {
    const page = await open(browser);
    if (narrow) await page.click("#narrow");
    await room16(page, "");
    const list = await page.evaluate(() => PATTERNS.map((p) => ({ id: p.id, name: p.name, emote: p.emote })));
    const cells = [];
    for (const p of list) {
      await page.selectOption("#pattern", p.id);
      await page.clock.runFor(12000);
      cells.push({ png: await page.locator("#app").screenshot(), caption: `<b>${p.emote} ${p.name}</b>` });
    }
    await page.context().close();
    if (narrow) await sheet(browser, cells, "patterns-narrow", "The seven swarm patterns, sixteen members in a narrow window", 7, [210, 360]);
    else await sheet(browser, cells, "patterns", "The seven swarm patterns, sixteen members, each 12 s after the switch", 3, [440, 288]);
  }
}

/** Sixteen members in a narrow window, 20 s in, on the page before breathing room and on this one, and the share of each saucer that others hide. */
async function spacing(browser) {
  const before = path.join(tmp, "before.html");
  fs.writeFileSync(before, execFileSync("git", ["show", `${BEFORE_SHA}:docs/design/proposals/alien-saucers/review.html`], { cwd: __dirname }));
  const cells = [];
  for (const [url, label] of [[`file://${before}`, `Before, ${BEFORE_SHA}`], [PAGE, "After: footprints kept apart"]]) {
    const page = await open(browser, { url });
    await page.click("#narrow");
    await page.check('input[name=n][value="16"]');
    if (url === PAGE) await page.selectOption("#pattern", "drift");
    await page.clock.runFor(20000);
    const hidden = await page.evaluate(() => {
      const box = (c) => {
        const s = c.ship.getBoundingClientRect(), g = c.tag.getBoundingClientRect();
        return [{ x: s.left + s.width * 0.05, y: s.top + s.height * 0.04, w: s.width * 0.9, h: s.height * 0.84 }, { x: g.left, y: g.top, w: g.width, h: g.height }];
      };
      const all = crafts.map((c) => ({ c, rects: box(c) })), inside = (r, x, y) => x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
      let hid = 0, tot = 0;
      for (const a of all) for (const r of a.rects) for (let i = 0; i < 8; i++) for (let j = 0; j < 4; j++) {
        const x = r.x + ((i + 0.5) / 8) * r.w, y = r.y + ((j + 0.5) / 4) * r.h;
        tot++;
        if (all.some((o) => o !== a && o.rects.some((q) => inside(q, x, y)))) hid++;
      }
      return hid / tot;
    });
    cells.push({ png: await page.locator("#app").screenshot(), caption: `<b>${label}</b> <span class="muted">· ${Math.round(hidden * 100)}% of the saucers' art and tags hidden in this frame</span>` });
    await page.context().close();
  }
  await sheet(browser, cells, "spacing", "Sixteen members in a narrow window, 20 s in", 2, [420, 720]);
}

/** Frames of the page's sky into an animated webp. */
async function film(page, name, clip, ms, scale) {
  let f = 0;
  const dir = fs.mkdtempSync(path.join(tmp, `${name}-`));
  for (let t = 0; t < ms; t += 83) {
    await page.clock.runFor(83);
    await page.screenshot({ clip, path: path.join(dir, `f${String(f++).padStart(4, "0")}.png`) });
  }
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-framerate", "12", "-i", path.join(dir, "f%04d.png"), "-vf", `scale=${scale}:-1:flags=lanczos`,
    "-loop", "0", "-quality", "68", path.join(out, `${name}.webp`)]);
  console.log(`wrote ${name}.webp (${f} frames)`);
}

async function mosh(browser) {
  const page = await open(browser, { height: 860 });
  await room16(page, "mosh");
  await page.check("input[name=loves][value=all]");
  // Into the loud half of the song, where rushes come most often.
  await page.clock.runFor(Math.round(await page.evaluate(() => 33 * BEAT_MS - songMs())));
  await film(page, "mosh", await page.locator("#app").boundingBox(), 8000, 720);
  await page.context().close();
}

async function reacts(browser) {
  for (const reduce of [false, true]) {
    const page = await open(browser, { reduce, height: 900 });
    const list = await page.evaluate(() => REACTIONS.map((r) => ({ name: r.name, label: r.label, emoji: r.emoji, fresh: !!r.fresh, scene: !!r.scene })));
    const cells = [];
    for (const r of list) {
      await solo(page, 1, 60);
      await page.clock.runFor(1500);
      await page.evaluate((n) => react(ME, n), r.name);
      await page.clock.runFor(reduce ? 300 : r.name === "comet" ? 500 : r.name === "dizzy" ? 1500 : 1000);
      cells.push({ png: await page.screenshot({ clip: await around(page, 200, 170, 0, -4) }), caption: `<b>${r.emoji} ${r.label}</b>${r.fresh ? ' · <span class="legendary">new</span>' : r.scene ? ' · <span class="muted">scene</span>' : ""}` });
      await page.clock.runFor(3000);
    }
    await page.context().close();
    if (reduce) await sheet(browser, cells, "reacts-still", "Reduced motion: each reaction is a still pose and its badge, for 2.6 s", 7, [200, 170]);
    else await sheet(browser, cells, "reacts", "Every reaction moves the alien and its saucer; the emoji is a badge by the dome", 7, [200, 170]);
  }
  const page = await open(browser, { height: 900 });
  await solo(page, 1, 60);
  await page.evaluate(() => $("#music").click());
  const clip = await around(page, 260, 220, 0, -4);
  await page.clock.runFor(400);
  const dir = path.join(tmp, "reacts-anim");
  fs.mkdirSync(dir);
  let f = 0;
  for (const name of ["hype", "headbang", "dizzy", "alien", "potion"]) {
    await page.evaluate((n) => react(ME, n), name);
    for (let t = 0; t < 2700; t += 83) {
      await page.clock.runFor(83);
      await page.screenshot({ clip, path: path.join(dir, `f${String(f++).padStart(4, "0")}.png`) });
    }
  }
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-framerate", "12", "-i", path.join(dir, "f%04d.png"), "-vf", "scale=390:-1:flags=lanczos", "-loop", "0", "-quality", "70", path.join(out, "reacts-anim.webp")]);
  console.log(`wrote reacts-anim.webp (${f} frames)`);
  await page.context().close();
}

async function reactions(browser, name, { reduce = false, narrow = false } = {}) {
  const page = await open(browser, { reduce });
  if (narrow) await page.click("#narrow");
  await page.clock.runFor(4000);
  await page.evaluate(() => {
    const [a, b, c] = [crafts[0], crafts[1], crafts[3]];
    react(a.idx, "tractorBeam");
    react(b.idx, "planet");
    react(c.idx, "flyby");
    react(crafts[2].idx, "alien");
  });
  await page.clock.runFor(700);
  await page.focus("#react-open");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowRight");
  await page.clock.runFor(reduce ? 300 : 900);
  const png = path.join(tmp, `${name}.png`);
  await page.locator("#app").screenshot({ path: png });
  webp(png, name);
  await page.context().close();
}

(async () => {
  fs.mkdirSync(out, { recursive: true });
  const browser = await chromium.launch();
  const jobs = {
    moves: () => grid(browser, false), still: () => grid(browser, true), anim: () => anim(browser), swarm: () => swarm(browser),
    patterns: () => patterns(browser), spacing: () => spacing(browser), mosh: () => mosh(browser), reacts: () => reacts(browser),
    reactions: async () => {
      await reactions(browser, "reactions");
      await reactions(browser, "reactions-narrow", { narrow: true });
      await reactions(browser, "reactions-still", { reduce: true });
    },
  };
  for (const job of process.env.ONLY ? process.env.ONLY.split(",") : Object.keys(jobs)) await jobs[job]();
  await browser.close();
  fs.rmSync(tmp, { recursive: true, force: true });
})();

// Screenshots and a recording of the prototype, for the PR: node shots.cjs <out dir> [shot names]
// With names, only those shots and no recording.
// Needs Playwright with Chromium, and ffmpeg for the recording.
const { chromium } = require("playwright");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const page = "file://" + path.resolve(__dirname, "../index.html");
const out = path.resolve(process.argv[2] || path.resolve(__dirname, "../media"));
const only = process.argv.slice(3);
fs.mkdirSync(out, { recursive: true });

const SHOTS = [
  // name, hash, viewport, actions
  ["behind-1100", "air=behind&n=8", [1100, 720], ["talk", "react"]],
  ["overlay-1100", "air=overlay&n=8", [1100, 720], ["talk", "react"]],
  ["band-1100", "air=band&n=8", [1100, 720], ["talk", "react"]],
  ["behind-1920", "air=behind&n=8", [1920, 1080], ["talk"]],
  ["band-16", "air=band&n=16", [1100, 720], ["talk"]],
  ["band-640", "air=band&n=8", [640, 520], ["talk"]],
  ["band-16-640", "air=band&n=16", [640, 520], []],
  ["band-1", "air=band&n=1", [1100, 720], []],
  ["band-reduced", "air=band&n=8&motion=reduce", [1100, 720], ["talk"]],
  ["band-light", "air=band&n=8&theme=light", [1100, 720], ["talk"]],
  ["chat", "air=band&n=8", [1100, 720], ["talk", "react", "talk", "say", "history"]],
  ["maker", "air=band&n=8&maker=1", [1100, 720], ["saucer"]],
];

async function act(p, a) {
  if (a === "saucer") return p.evaluate(() => document.querySelector(".sheet h3.sub")?.scrollIntoView({ block: "start" }));
  if (a === "history") return p.click("[data-testid=chat-bar] .log-btn");
  if (a === "say") {
    await p.fill("[data-testid=chat-bar] [data-testid=say-input]", "who wants a saucer race");
    return p.press("[data-testid=chat-bar] [data-testid=say-input]", "Enter");
  }
  await p.evaluate((x) => document.querySelector(`[data-act=${x}]`)?.click(), a);
}

(async () => {
  const b = await chromium.launch();
  for (const [name, hash, [w, h], acts] of SHOTS.filter(([name]) => !only.length || only.includes(name))) {
    const p = await b.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 2 });
    await p.goto(`${page}#${hash}&ui=1`);
    await p.waitForTimeout(2500);
    for (const a of acts) {
      await act(p, a);
      await p.waitForTimeout(400);
    }
    await p.evaluate(() => document.querySelector("details.drawer")?.remove());
    await p.waitForTimeout(900);
    const png = path.join(out, `${name}.png`);
    await p.screenshot({ path: png });
    execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-i", png, "-c:v", "libwebp", "-quality", "82", path.join(out, `${name}.webp`)]);
    fs.rmSync(png);
    console.log("shot", name);
    await p.close();
  }
  if (only.length) return b.close();
  // A recording: the band airspace through a drop, with tricks, a bubble and a reaction.
  const ctx = await b.newContext({ viewport: { width: 1100, height: 720 }, recordVideo: { dir: out, size: { width: 1100, height: 720 } } });
  const p = await ctx.newPage();
  await p.goto(`${page}#air=band&n=8&ui=1`);
  await p.waitForTimeout(800);
  // Out of the picture, still clickable from the script.
  await p.evaluate(() => document.querySelector("details.drawer")?.style.setProperty("visibility", "hidden"));
  await p.waitForTimeout(3000);
  await act(p, "talk");
  await p.waitForTimeout(2500);
  await act(p, "react");
  await p.waitForTimeout(9000);
  const video = await p.video().path();
  await ctx.close();
  const webm = path.join(out, "dance.webm");
  fs.renameSync(video, webm);
  // The band and the top of the room, at 12 frames a second, as an animated WebP.
  const crop = "crop=1100:260:0:40";
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-ss", "3", "-t", "11", "-i", webm, "-vf", `${crop},fps=12,scale=880:-1:flags=lanczos`, "-loop", "0", "-quality", "70", path.join(out, "dance.webp")]);
  fs.rmSync(webm);
  console.log("recorded dance.webp");
  await b.close();
})();

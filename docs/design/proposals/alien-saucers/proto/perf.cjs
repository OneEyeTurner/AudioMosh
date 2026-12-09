// What the sky costs, per scenario: main-thread busy time from Chrome's own metrics, CPU time of
// the renderer and the GPU process from /proc, and the frames drawn. node perf.cjs [seconds]
// The GPU process rasterizes and composites on the CPU here (SwiftShader, no GPU), so its CPU
// time stands in for GPU work and overstates it.
const { chromium } = require("playwright");
const fs = require("node:fs");
const path = require("node:path");
const page = "file://" + path.resolve(__dirname, "../index.html");
const secs = Number(process.argv[2] || 10);
const HZ = 100; // USER_HZ

function ticks() {
  const out = { renderer: 0, gpu: 0, browser: 0, other: 0 };
  for (const pid of fs.readdirSync("/proc").filter((d) => /^\d+$/.test(d))) {
    let cmd;
    try { cmd = fs.readFileSync(`/proc/${pid}/cmdline`, "utf8"); } catch { continue; }
    if (!/chrom|headless_shell/i.test(cmd)) continue;
    let stat;
    try { stat = fs.readFileSync(`/proc/${pid}/stat`, "utf8").split(") ")[1].split(" "); } catch { continue; }
    const t = Number(stat[11]) + Number(stat[12]);
    const type = /--type=renderer/.test(cmd) ? "renderer" : /--type=gpu-process/.test(cmd) ? "gpu" : /--type=/.test(cmd) ? "other" : "browser";
    out[type] += t;
  }
  return out;
}

const CASES = [
  ["room, no sky", "sky=0&n=8"],
  ["band, 8 saucers", "air=band&n=8"],
  ["band, 16 saucers", "air=band&n=16"],
  ["behind, 8 saucers", "air=behind&n=8"],
  ["over, 8 saucers", "air=overlay&n=8"],
  ["room, no sky, no music", "sky=0&n=8&music=0"],
  ["band, 8, no music", "air=band&n=8&music=0"],
  ["room, no sky, reduced motion", "sky=0&n=8&motion=reduce"],
  ["band, 8, reduced motion", "air=band&n=8&motion=reduce"],
  ["band, 8, sky paused as when hidden", "air=band&n=8&hidden=1"],
];

(async () => {
  const b = await chromium.launch();
  const rows = [];
  for (const [name, hash] of CASES) {
    const p = await b.newPage({ viewport: { width: 1100, height: 720 } });
    await p.goto(`${page}#${hash}&ui=0`);
    await p.waitForTimeout(3000);
    const cdp = await p.context().newCDPSession(p);
    await cdp.send("Performance.enable");
    const m0 = Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
    const t0 = ticks();
    const frames0 = await p.evaluate(() => { let n = 0; const f = () => { n++; requestAnimationFrame(f); }; requestAnimationFrame(f); globalThis.__frames = () => n; return 0; });
    await p.waitForTimeout(secs * 1000);
    const frames = await p.evaluate(() => globalThis.__frames());
    const t1 = ticks();
    const m1 = Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
    const pct = (k) => (((t1[k] - t0[k]) / HZ / secs) * 100).toFixed(1);
    const main = (((m1.TaskDuration - m0.TaskDuration) / secs) * 100).toFixed(1);
    const script = (((m1.ScriptDuration - m0.ScriptDuration) / secs) * 100).toFixed(1);
    const style = ((((m1.RecalcStyleDuration + m1.LayoutDuration) - (m0.RecalcStyleDuration + m0.LayoutDuration)) / secs) * 100).toFixed(1);
    rows.push({ name, main, script, style, renderer: pct("renderer"), gpu: pct("gpu"), fps: Math.round((frames - frames0) / secs) });
    console.log(JSON.stringify(rows.at(-1)));
    await p.close();
  }
  console.log("\n| Scenario (1100 x 720, 10 s) | Main thread | of it script | style + layout | Renderer CPU | GPU process CPU | Frames/s |\n|---|---|---|---|---|---|---|");
  for (const r of rows) console.log(`| ${r.name} | ${r.main}% | ${r.script}% | ${r.style}% | ${r.renderer}% | ${r.gpu}% | ${r.fps} |`);
  await b.close();
})();

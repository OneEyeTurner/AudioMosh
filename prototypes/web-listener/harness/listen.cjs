// Opens the listener page in headless Chromium, lets it play, and writes what `window.spike`
// measured. The ticket comes from a file and goes only into the page's fragment: nothing here
// prints it, and console lines from the page are written with any `mosh2…` text cut out.
//
//   node listen.cjs --page http://localhost:8080/ --ticket-file host/ticket.secret \
//     --relay https://localhost:3443/ --seconds 60 --out run.json [--shot page.png]
const { chromium } = require('playwright');
const fs = require('fs');

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const page = arg('page', 'http://localhost:8080/');
const relay = arg('relay', '');
const seconds = Number(arg('seconds', '30'));
const out = arg('out', 'run.json');
const shot = arg('shot', '');
const target = arg('target', '10');
const raw = fs.readFileSync(arg('ticket-file'), 'utf8');
const ticket = (raw.match(/mosh2[a-z0-9]+/i) || [])[0];
if (!ticket) throw new Error('no ticket in the ticket file');
// CPU seconds of every headless Chromium process, from /proc: the page's whole cost on this machine.
function chromeCpuSeconds() {
  let ticks = 0;
  for (const pid of fs.readdirSync('/proc').filter((d) => /^\d+$/.test(d))) {
    try {
      const cmd = fs.readFileSync(`/proc/${pid}/cmdline`, 'utf8');
      if (!/chrom/i.test(cmd) || !cmd.includes('--headless')) continue;
      const f = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
      ticks += Number(f[11]) + Number(f[12]);
    } catch {}
  }
  return ticks / 100;
}
const clean = (s) => String(s).replace(/mosh2[a-z0-9]+/gi, 'mosh2…');

(async () => {
  const launchedAt = Date.now();
  const browser = await chromium.launch({
    // Playwright mutes headless audio; the run plays into PipeWire's null sink instead.
    ignoreDefaultArgs: ['--mute-audio'],
    args: ['--autoplay-policy=no-user-gesture-required', '--ignore-certificate-errors'],
  });
  const ctx = await browser.newContext({ viewport: { width: 560, height: 560 }, deviceScaleFactor: 2 });
  const p = await ctx.newPage();
  const consoleLines = [];
  p.on('console', (m) => consoleLines.push(clean(`${m.type()}: ${m.text()}`)));
  p.on('pageerror', (e) => consoleLines.push(clean(`pageerror: ${e.message}`)));
  const q = new URLSearchParams({ autostart: '1', fresh: '1', target });
  if (relay) q.set('relay', relay);
  const gotoAt = Date.now();
  await p.goto(`${page}?${q}#${ticket}`);
  await p.waitForTimeout(seconds * 1000);
  const spike = await p.evaluate(() => ({
    ...window.spike,
    timeOrigin: performance.timeOrigin,
    status: document.getElementById('status').textContent,
  }));
  if (shot) await p.screenshot({ path: shot });
  const cpuS = chromeCpuSeconds();
  await p.evaluate(() => document.getElementById('leave').click()).catch(() => {});
  await p.waitForTimeout(300);
  await browser.close();
  const result = { launchedAt, gotoAt, seconds, relay: relay || 'n0', cpuS, spike, console: consoleLines };
  fs.writeFileSync(out, JSON.stringify(result));
  const s = spike;
  const t = s.t;
  console.log(clean(JSON.stringify({
    status: s.status,
    error: s.error,
    ms: Object.fromEntries(Object.entries(t).map(([k, v]) => [k, Math.round(v - t.load)])),
    stats: s.stats,
    player: s.player,
    rttMs: s.rttMs,
    outputLatencyMs: s.outputLatencyMs,
    cpuS,
  })));
})();

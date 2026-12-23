//   node listen.cjs --page http://localhost:8080/join/ --ticket-file host/ticket.secret \
//     --relay https://localhost:3443/ --seconds 60 --out run.json [--shot page.png]
//
// Listens with the invite page: presses "Listen in the browser" and then Join, as a friend does.
// What it writes keeps the spike's shape, which analyze.py reads.
const { chromium } = require('playwright');
const fs = require('fs');

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const page = arg('page', 'http://localhost:8080/join/');
const relay = arg('relay', '');
const seconds = Number(arg('seconds', '30'));
const out = arg('out', 'run.json');
const shot = arg('shot', '');
const raw = fs.readFileSync(arg('ticket-file'), 'utf8');
const ticket = (raw.match(/mosh2[a-z0-9]+/i) || [])[0];
if (!ticket) throw new Error('no ticket in the ticket file');
function treeCpuSeconds(root) {
  const procs = new Map();
  for (const pid of fs.readdirSync('/proc').filter((d) => /^\d+$/.test(d))) {
    try {
      const f = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
      procs.set(Number(pid), { ppid: Number(f[1]), ticks: Number(f[11]) + Number(f[12]) + Number(f[13]) + Number(f[14]) });
    } catch {}
  }
  const inTree = (pid) => {
    for (let p = pid; p > 1; p = procs.get(p)?.ppid ?? 0) if (p === root) return true;
    return false;
  };
  let ticks = 0;
  for (const [pid, { ticks: t }] of procs) if (pid !== root && inTree(pid)) ticks += t;
  return ticks / 100;
}
const redactTicket = (s) => String(s).replace(/mosh2[a-z0-9]+/gi, 'mosh2…');
const localRelay = /^https:\/\/(localhost|127\.0\.0\.1)[:/]/.test(relay);

(async () => {
  const launchedAt = Date.now();
  const browser = await chromium.launch({
    // Playwright mutes headless audio; the run plays into PipeWire's null sink instead.
    ignoreDefaultArgs: ['--mute-audio'],
    // A local relay's certificate is signed by a CA of its own. The page's rewritten document counts
    // as public to Chromium, which then refuses it a loopback relay without the second flag.
    args: [
      '--autoplay-policy=no-user-gesture-required',
      ...(localRelay ? ['--ignore-certificate-errors', '--disable-features=LocalNetworkAccessChecks'] : []),
    ],
  });
  const ctx = await browser.newContext({ viewport: { width: 560, height: 560 }, deviceScaleFactor: 2 });
  const p = await ctx.newPage();
  const consoleLines = [];
  p.on('console', (m) => consoleLines.push(redactTicket(`${m.type()}: ${m.text()}`)));
  p.on('pageerror', (e) => consoleLines.push(redactTicket(`pageerror: ${e.message}`)));
  // The page's CSP lists n0's relays only, so the copy of a page that meets a local relay is let
  // connect to it too.
  if (localRelay) {
    const origin = relay.replace(/\/$/, '');
    await p.route((url) => url.pathname.endsWith('/'), async (route) => {
      const response = await route.fetch();
      const body = (await response.text()).replace(
        "connect-src 'self' ", `connect-src 'self' ${origin} ${origin.replace('https:', 'wss:')} `);
      await route.fulfill({ response, body });
    });
  }
  const gotoAt = Date.now();
  await p.goto(`${page}${relay ? `?${new URLSearchParams({ relay })}` : ''}#${ticket}`);
  await p.waitForSelector('#listen', { state: 'visible' });
  const load = await p.evaluate(() => performance.now());
  await p.click('#listen');
  await p.fill('#name', 'web listener');
  await p.click('#join-button');
  await p.waitForTimeout(seconds * 1000 - (Date.now() - gotoAt));
  const spike = await p.evaluate((load) => {
    const { timeOrigin, marks = {}, frames, gaps, decoded, decodeErrors, player } = window.moshListen ?? {};
    const status = document.getElementById('status').textContent;
    return {
      t: { load, ...marks },
      stats: { packets: frames, gaps, decoded, decodeErrors },
      player,
      timeOrigin,
      status,
      error: document.getElementById('room').hidden ? status : null,
    };
  }, load);
  if (shot) await p.screenshot({ path: shot });
  const cpuS = treeCpuSeconds(process.pid);
  await p.click('#leave', { timeout: 2000 }).catch(() => {});
  await p.waitForTimeout(300);
  await browser.close();
  const result = { launchedAt, gotoAt, seconds, relay: relay || 'n0', cpuS, spike, console: consoleLines };
  fs.writeFileSync(out, JSON.stringify(result));
  const s = spike;
  const t = s.t;
  console.log(redactTicket(JSON.stringify({
    status: s.status,
    error: s.error,
    ms: Object.fromEntries(Object.entries(t).map(([k, v]) => [k, Math.round(v - t.load)])),
    stats: s.stats,
    player: s.player,
    cpuS,
  })));
})();

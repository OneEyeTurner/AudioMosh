// Playwright mutes headless Chromium, so the page plays to no speaker.
//
//   SITE=<folder with join/index.html and join/listen/ from ../build.sh> \
//   MOSH=<mosh built with the spike's mosh-spike-relay.patch> CA=<ca.der> \
//   RELAY_BIN=<iroh-relay> RELAY_CONFIG=<relay.toml> [SHOTS=<folder for screenshots>] \
//   node page-e2e.cjs [check ...]
//
// signin-e2e.cjs beside this one checks "Sign in with Discord".
//
// OLD_MOSH=<mosh from 48d86c1, before `audiomosh/31`, with the same patch> adds the checks against
// an older app. KNOCK=1 adds the knock check: MOSH must then ask before it admits when KNOCK is set
// in its environment, which takes one more patch of a scratch build. BROWSER=firefox runs in
// Firefox, with a PipeWire that has only null sinks. CSP_BASE=<origin> runs the csp check against
// that copy of the site instead, such as wrangler serving site/stage.sh's Cloudflare files.
const playwright = require('playwright');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert');

const { SITE, MOSH, OLD_MOSH, CA, RELAY_BIN, RELAY_CONFIG, SHOTS, CSP_BASE, RELAY = 'https://localhost:3443/', BROWSER = 'chromium' } = process.env;
const engine = playwright[BROWSER];
for (const [k, v] of Object.entries({ SITE, MOSH, CA, RELAY_BIN, RELAY_CONFIG })) {
  if (!v) throw new Error(`set ${k}`);
}
const PORT = 8765;
const redact = (s) => String(s).replace(/mosh2[a-z0-9]{8,}/gi, 'mosh2…');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (...a) => console.log(redact(a.join(' ')));
const running = new Set();

async function until(what, test, ms = 20000) {
  const end = Date.now() + ms;
  for (;;) {
    const got = await test();
    if (got) return got;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(50);
  }
}

function start(cmd, args, env, stdin = '') {
  const child = spawn(cmd, args, { env, stdio: ['pipe', 'pipe', 'pipe'] });
  child.stdin.end(stdin);
  const p = { child, lines: [], ticket: null };
  for (const stream of [child.stdout, child.stderr]) {
    let rest = '';
    stream.on('data', (d) => {
      const parts = (rest + d).split('\n');
      rest = parts.pop();
      for (const line of parts) {
        const t = line.match(/^ticket: (mosh2\w+)/);
        if (t) p.ticket = t[1];
        else p.lines.push({ t: Date.now(), text: redact(line) });
      }
    });
  }
  running.add(p);
  p.exited = new Promise((r) => child.on('exit', () => { running.delete(p); r(); }));
  p.stop = async (signal = 'SIGINT') => { child.kill(signal); await p.exited; };
  p.log = (from = 0) => p.lines.filter((l) => l.t >= from);
  return p;
}

function mosh(args, stdin, { bin = MOSH, env = {} } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mosh-e2e-'));
  const p = start(bin, args, {
    PATH: process.env.PATH,
    HOME: dir,
    XDG_CONFIG_HOME: dir,
    XDG_RUNTIME_DIR: dir,
    NO_PROXY: 'localhost,127.0.0.1',
    MOSH_SPIKE_RELAY: RELAY,
    MOSH_SPIKE_RELAY_CA: CA,
    ...env,
  }, stdin);
  // Where it keeps its identity.
  p.home = dir;
  return p;
}

async function host(how) {
  const h = mosh(['host', '--name', 'host', '--output', 'none', '--publish', 'tone:440'], '', how);
  await until('a ticket', () => h.ticket);
  return h;
}

function serve() {
  const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.png': 'image/png', '.wasm': 'application/wasm' };
  const local = RELAY.replace(/\/$/, '');
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://x');
    const file = path.join(SITE, path.normalize(url.pathname.replace(/\/$/, '/index.html')));
    fs.readFile(file, (err, body) => {
      if (err) return res.writeHead(404).end();
      if (file.endsWith('index.html') && url.searchParams.has('relay')) {
        body = body.toString().replace("connect-src 'self' ", `connect-src 'self' ${local} ${local.replace('https:', 'wss:')} `);
      }
      res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
      res.end(body);
    });
  });
  return new Promise((r) => server.listen(PORT, '0.0.0.0', () => r(server)));
}

function probe() {
  window.violations = [];
  window.statuses = [];
  new MutationObserver(() => {
    const now = document.getElementById('status')?.textContent;
    if (now && now !== window.statuses.at(-1)) window.statuses.push(now);
  }).observe(document, { subtree: true, childList: true, characterData: true });
  document.addEventListener('securitypolicyviolation', (e) => window.violations.push(`${e.effectiveDirective} ${e.blockedURI}`));
  const connect = AudioNode.prototype.connect;
  AudioNode.prototype.connect = function (to, ...rest) {
    if (this instanceof AudioWorkletNode) {
      window.tap = this.context.createAnalyser();
      window.tap.fftSize = 32768;
      connect.call(this, window.tap);
    }
    return connect.call(this, to, ...rest);
  };
  window.played = () => {
    if (!window.tap) return null;
    const x = new Float32Array(window.tap.fftSize);
    window.tap.getFloatTimeDomainData(x);
    let rising = 0;
    let peak = 0;
    for (let i = 1; i < x.length; i++) {
      if (x[i - 1] < 0 && x[i] >= 0) rising++;
      peak = Math.max(peak, Math.abs(x[i]));
    }
    return { hz: Math.round((rising * window.tap.context.sampleRate) / x.length), peak: Number(peak.toFixed(3)) };
  };
}

// signin-e2e.cjs shares the helpers above.
module.exports = { PORT, redact, sleep, say, running, until, start, mosh, serve, probe };

if (require.main === module) (async () => {
  const server = await serve();
  const relay = start(RELAY_BIN, ['--config-path', RELAY_CONFIG], process.env);
  await until('the relay', () => fetch('http://127.0.0.1:3340/').then(() => true, () => false));
  const browser = await engine.launch(BROWSER === 'chromium' ? { args: ['--ignore-certificate-errors'] } : {});
  say(BROWSER, browser.version());
  const consoleLines = [];
  const context = await browser.newContext({ viewport: { width: 520, height: 900 }, deviceScaleFactor: 2, colorScheme: 'dark', ignoreHTTPSErrors: true });
  await context.addInitScript(probe);

  async function visit(ticket, at = 'localhost', query = `?relay=${RELAY}`) {
    const page = await context.newPage();
    page.on('console', (m) => consoleLines.push(redact(`${m.type()}: ${m.text()}`)));
    page.on('pageerror', (e) => consoleLines.push(redact(`pageerror: ${e.message}`)));
    page.requested = [];
    page.on('request', (r) => page.requested.push(new URL(r.url()).pathname));
    await page.goto(`http://${at}:${PORT}/join/${query}#${ticket}`);
    return page;
  }
  const shot = (page, name) => SHOTS && page.screenshot({ path: path.join(SHOTS, name), fullPage: true });
  const status = (page) => page.textContent('#status');
  const saying = (page, re, ms) => until(`status ${re}`, async () => re.test(await status(page)), ms);
  const counters = (page) => page.evaluate(() => window.moshListen);
  const violations = (page) => page.evaluate(() => window.violations);
  async function join(page, name = 'web tester') {
    await page.click('#listen');
    await page.waitForSelector('#join:not([hidden])');
    await page.fill('#name', name);
    await page.click('#join-button');
  }

  let failed = 0;
  const wanted = process.argv.slice(2);
  const check = async (name, run) => {
    if (wanted.length && !wanted.includes(name)) return;
    say(`== ${name}`);
    try {
      await run();
      say(`PASS ${name}`);
    } catch (e) {
      failed++;
      say(`FAIL ${name}: ${e.message}`);
      for (const p of running) say(p.log().slice(-15).map((l) => l.text).join('\n'));
    }
    for (const page of context.pages()) await page.close();
    for (const p of running) if (p !== relay) await p.stop('SIGKILL');
  };

  await check('listen', async () => {
    const h = await host();
    const page = await visit(h.ticket);
    assert.strictEqual(new URL(page.url()).hash, '');
    assert(!page.requested.some((p) => p.includes('/listen/')), 'nothing loads before the press');
    await shot(page, '1-invite.png');
    await page.click('#listen');
    await page.waitForSelector('#join:not([hidden])');
    assert.strictEqual(await page.inputValue('#name'), '');
    assert(!page.requested.some((p) => p.endsWith('.wasm')), 'no WebAssembly before Join');
    await page.fill('#name', 'web tester');
    await shot(page, '2-before-join.png');
    await page.click('#join-button');
    await until('5 s of audio', async () => (await counters(page)).decoded >= 250);
    await sleep(500);
    const c = await counters(page);
    const t0 = c.marks.start;
    say('  marks, ms from Join:', JSON.stringify(Object.fromEntries(Object.entries(c.marks).map(([k, v]) => [k, Math.round(v - t0)]))));
    say('  counters:', JSON.stringify({ frames: c.frames, gaps: c.gaps, decoded: c.decoded, decodeErrors: c.decodeErrors }));
    say('  player:', JSON.stringify(c.player));
    const played = await page.evaluate(() => window.played());
    say('  played:', JSON.stringify(played));
    assert(Math.abs(played.hz - 440) <= 3 && played.peak > 0.05);
    assert(c.player.peak > 0.05 && c.decodeErrors === 0 && c.marks.welcome && c.marks.firstPacket && c.marks.firstSound);
    say('  page text:', JSON.stringify([await status(page), await page.textContent('#host'), await page.textContent('#stage')]));
    say('  host log:', h.log().filter((l) => l.text.includes('web tester')).map((l) => l.text).join(' | '));
    const latency = await until('the own delay at the host', () => h.log().find((l) => /^latency "web tester" .* ms/.test(l.text)));
    say('  host log:', latency.text);
    await shot(page, '3-playing.png');

    const members = await page.evaluate(async ([ticket, relay]) => {
      const { default: init, Listener } = await import('/join/listen/mosh_listener.js');
      await init();
      let room;
      const second = await Listener.join(ticket, 'second', new Uint8Array(0), new Uint8Array(0), [relay], (e) => { room ??= e.type === 'room' ? e : undefined; }, () => {}, new Promise(() => {}));
      second.leave();
      return room.members.map(({ name, listenOnly }) => ({ name, listenOnly }));
    }, [h.ticket, RELAY]);
    say('  host state:', JSON.stringify(members));
    assert(members.find((m) => m.name === 'web tester').listenOnly);

    const level = async (v) => {
      await page.fill('#volume', String(v));
      await sleep(900);
      return (await page.evaluate(() => window.played())).peak;
    };
    const [full, half, none] = [await level(100), await level(50), await level(0)];
    say(`  volume 100, 50, 0: peaks ${full}, ${half}, ${none}; meter width ${await page.$eval('#level', (e) => e.style.width)}`);
    assert(Math.abs(half / full - 0.5) < 0.05 && none === 0);
    await level(80);

    const stored = await page.evaluate(() => ({ name: localStorage.getItem('audiomosh.web.name'), identity: /^[0-9a-f]{64}$/.test(localStorage.getItem('audiomosh.web.identity')), keys: Object.keys(localStorage).sort() }));
    say('  storage:', JSON.stringify(stored));
    assert(!JSON.stringify(await page.evaluate(() => [window.moshListen, { ...localStorage }, location.href])).includes(h.ticket));
    assert.deepStrictEqual(await violations(page), []);

    const before = Date.now();
    await page.click('#leave');
    const gone = await until('the host to drop the page', () => h.log(before).find((l) => l.text.startsWith('host ') && !l.text.includes('web tester')));
    say(`  Leave: the host dropped the member after ${gone.t - before} ms:`, gone.text);
    await saying(page, /^You left the room\.$/);
    assert(await page.isVisible('#join') && !(await page.isVisible('#room')) && !(await page.isVisible('#leave')));

    await page.click('#join-button');
    await until('audio again', async () => (await counters(page)).decoded >= 50);
    const closed = Date.now();
    await page.goto('about:blank');
    // Firefox drops the socket before the close leaves it, so its host waits out the idle timeout.
    const dropped = await until('the host to drop the page', () => h.log(closed).find((l) => l.text.startsWith('host ') && !l.text.includes('web tester')), BROWSER === 'firefox' ? 60000 : 20000);
    say(`  pagehide: the host dropped the member after ${dropped.t - closed} ms`);

    const again = await visit(h.ticket);
    await again.click('#listen');
    await again.waitForSelector('#join:not([hidden])');
    assert.strictEqual(await again.inputValue('#name'), 'web tester', 'the name of the last visit');
  });

  await check('new host', async () => {
    const h = await host();
    const app = mosh(['join', '-', '--name', 'app', '--output', 'none', '--publish', 'tone:660'], `${h.ticket}\n`);
    await until('the app guest', () => app.log().some((l) => l.text.startsWith('joined as')));
    const page = await visit(h.ticket);
    await join(page);
    await until('audio', async () => (await counters(page)).decoded >= 100);
    const before = Date.now();
    await h.stop('SIGINT');
    await saying(page, /You are in the room/);
    await until('the new host', async () => (await page.textContent('#host')) === 'app is hosting.', 80000);
    await until('its share', async () => Math.abs((await page.evaluate(() => window.played())).hz - 660) <= 7, 30000);
    say(`  the new host's 660 Hz played ${Date.now() - before} ms after the old one left`);
    say('  page text:', JSON.stringify([await status(page), await page.textContent('#host'), await page.textContent('#stage')]));
  });

  await check('ended', async () => {
    let h = await host();
    const page = await visit(h.ticket);
    await join(page);
    await until('audio', async () => (await counters(page)).decoded >= 20);
    await h.stop('SIGINT');
    await saying(page, /^The room has ended\.$/);
    assert(!(await page.isVisible('#join')), 'no way back into an ended room');
    say('  host leaves:', await status(page));

    h = await host();
    const taken = await visit(h.ticket);
    await join(taken, 'host');
    await saying(taken, /already uses that name/);
    say('  a taken name:', await status(taken));
    await taken.fill('#name', 'web tester');
    await taken.click('#join-button');
    await saying(taken, /You are in the room/);
    await h.stop('SIGKILL');
    await taken.close();

    h = await host();

    const at = h.ticket.length - 8;
    const forged = await visit(h.ticket.slice(0, at) + (h.ticket[at] === 'a' ? 'b' : 'a') + h.ticket.slice(at + 1));
    await join(forged);
    await saying(forged, /does not know this invite/);
    say('  wrong token:', await status(forged));
    await shot(forged, '4-error.png');
  });

  await check('relay override', async () => {
    const h = await host();
    const page = await visit(h.ticket, '127.0.0.2');
    await join(page);
    await saying(page, /relay/);
    say('  ?relay= on 127.0.0.2:', await status(page));
    assert.strictEqual(h.log().filter((l) => l.text.includes('web tester')).length, 0);
  });

  await check('no Opus', async () => {
    const h = await host();
    const page = await visit(h.ticket);
    await page.evaluate(() => { AudioDecoder.isConfigSupported = async () => ({ supported: false }); });
    await page.click('#listen');
    await saying(page, /cannot decode Opus/);
    say(' ', await status(page));
    assert(!page.requested.some((p) => p.endsWith('.wasm') || p.endsWith('mosh_listener.js')));
    assert(!(await page.isVisible('#join')));
  });

  await check('csp', async () => {
    // Every name resolves to this machine, so nothing leaves it.
    const strict = await engine.launch(BROWSER === 'chromium'
      ? { args: ['--host-resolver-rules=MAP *.iroh.link 127.0.0.2, MAP *.iroh.link. 127.0.0.2, MAP evil.example 127.0.0.2', '--no-proxy-server'] }
      : { firefoxUserPrefs: { 'network.dns.forceResolve': '127.0.0.2', 'network.proxy.type': 0 } });
    const page = await strict.newPage();
    await page.addInitScript(probe);
    await page.goto(`${CSP_BASE || `http://localhost:${PORT}`}/join/`);
    const got = await page.evaluate(async () => {
      const { default: init, Listener } = await import('/join/listen/mosh_listener.js');
      await init();
      const relays = Listener.default_relays();
      const urls = [...relays, 'https://evil.example/'].flatMap((r) => [r + 'ping', r.replace('https:', 'wss:') + 'relay']);
      for (const url of urls) {
        // Firefox throws for a blocked WebSocket, and still reports the violation.
        try {
          if (url.startsWith('wss:')) new WebSocket(url);
          else fetch(url, { mode: 'no-cors' }).catch(() => {});
        } catch {}
      }
      await new Promise((r) => setTimeout(r, 1000));
      return { relays, violations: window.violations };
    });
    await strict.close();
    say('  default_relays():', got.relays.join(' '));
    say('  violations:', got.violations.join(', '));
    // Cloudflare sends the policy as a header beside the meta tag, and each reports its own block.
    assert.strictEqual(new Set(got.violations).size, 2);
    assert(got.violations.every((v) => v.includes('evil.example')));
  });

  if (OLD_MOSH) {
    await check('old host', async () => {
      const h = await host({ bin: OLD_MOSH });
      const page = await visit(h.ticket);
      await join(page);
      await saying(page, /needs a newer version of AudioMosh/);
      say(' ', await status(page));
      assert(!(await page.isVisible('#join')) && !(await page.isVisible('#leave')));
      assert.strictEqual(h.log().filter((l) => l.text.includes('web tester')).length, 0);
      await shot(page, '6-old-host.png');
    });

    await check('fail-over to an older member', async () => {
      const h = await host();
      const page = await visit(h.ticket);
      await join(page);
      await until('audio', async () => (await counters(page)).decoded >= 50);
      const ann = mosh(['join', '-', '--name', 'ann', '--output', 'none', '--publish', 'tone:660'], `${h.ticket}\n`, { bin: OLD_MOSH });
      await until('ann', () => ann.log().some((l) => l.text.startsWith('joined as')));
      await sleep(2000);
      const killed = Date.now();
      await h.stop('SIGKILL');
      await until('ann to host', async () => (await page.textContent('#host')) === 'ann is hosting.', 70000);
      const inRoom = Date.now() - killed;
      await until('its share', async () => Math.abs((await page.evaluate(() => window.played())).hz - 660) <= 7, 30000);
      const statuses = await page.evaluate(() => window.statuses);
      say(`  ann hosting ${inRoom} ms after the kill, its 660 Hz playing after ${Date.now() - killed} ms`);
      say('  statuses:', JSON.stringify(statuses));
      say('  ann:', ann.log(killed).filter((l) => /hosting|Lost|Reconnect/.test(l.text)).map((l) => l.text).join(' | '));
      assert(statuses.some((s) => s.includes('Looking for the room')));
      assert.strictEqual(await status(page), 'You are in the room.');
      assert(ann.log(killed).some((l) => l.text.includes('"ann" is hosting now')));
    });
  }

  if (process.env.KNOCK) {
    await check('knock', async () => {
      const h = await host({ env: { KNOCK: '1' } });
      const cancels = () => h.log().filter((l) => l.text.includes('knock cancelled, 0 still waiting')).length;
      const page = await visit(h.ticket);
      await join(page);
      await saying(page, /Waiting for the host/);
      say(' ', await status(page));
      assert(await page.isVisible('#leave'));
      await shot(page, '5-knocking.png');
      let before = Date.now();
      await page.click('#leave');
      await until('the host to drop the knock', () => cancels() === 1);
      say(`  Leave while knocking: the host dropped the knock after ${Date.now() - before} ms`);
      await saying(page, /^You left the room\.$/);
      assert(await page.isVisible('#join') && !(await page.isVisible('#leave')));

      await page.click('#join-button');
      await saying(page, /Waiting for the host/);
      before = Date.now();
      await page.goto('about:blank');
      await until('the host to drop the knock again', () => cancels() === 2);
      say(`  pagehide while knocking: dropped after ${Date.now() - before} ms`);
    });
  }

  say(`page console: ${consoleLines.length} lines`);
  consoleLines.slice(0, 10).forEach((l) => say(' ', l));
  await browser.close();
  if (running.has(relay)) await relay.stop('SIGKILL');
  server.close();
  process.exit(failed ? 1 : 0);
})();

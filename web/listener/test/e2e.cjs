//   ../build.sh
//   MOSH=<mosh built with the web listener spike's mosh-spike-relay.patch> CA=<ca.der> \
//   RELAY_BIN=<iroh-relay> RELAY_CONFIG=<relay.toml> RELAY=https://localhost:3443/ \
//   node e2e.cjs [check ...]
//
// OLD_HOST=1 says MOSH predates `audiomosh/31`, so the page refuses to join its room.
//
// Serves ../ itself on localhost:8765. Needs Playwright with Chromium.
const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert');

const { MOSH, CA, RELAY_BIN, RELAY_CONFIG, RELAY = 'https://localhost:3443/' } = process.env;
for (const [k, v] of Object.entries({ MOSH, CA, RELAY_BIN, RELAY_CONFIG })) {
  if (!v) throw new Error(`set ${k}`);
}
const PORT = 8765;
const ROOT = path.join(__dirname, '..');
const redact = (s) => String(s).replace(/mosh2[a-z0-9]{8,}/gi, 'mosh2…');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (...a) => console.log(redact(a.join(' ')));
const running = new Set();
const key = (member, source) => member * 256 + source;

async function until(what, test, ms = 20000) {
  const end = Date.now() + ms;
  for (;;) {
    const got = await test();
    if (got) return got;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(50);
  }
}

function start(cmd, args, env, stdin) {
  const child = spawn(cmd, args, { env, stdio: ['pipe', 'pipe', 'pipe'] });
  const p = { child, lines: [], ticket: null };
  for (const stream of [child.stdout, child.stderr]) {
    let rest = '';
    stream.on('data', (d) => {
      const parts = (rest + d).split('\n');
      rest = parts.pop();
      for (const line of parts) {
        const t = line.match(/^ticket: (mosh2\w+)/);
        if (t) p.ticket = t[1];
        p.lines.push({ t: Date.now(), text: redact(line) });
      }
    });
  }
  if (stdin) child.stdin.write(`${stdin}\n`);
  running.add(p);
  p.exited = new Promise((r) => child.on('exit', () => { running.delete(p); r(); }));
  p.stop = async (signal = 'SIGINT') => { child.kill(signal); await p.exited; };
  p.log = (from = 0) => p.lines.filter((l) => l.t >= from && !l.text.startsWith('ticket:'));
  return p;
}

function mosh(args, stdin, relay = RELAY) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mosh-e2e-'));
  return start(MOSH, args, {
    PATH: process.env.PATH,
    HOME: dir,
    XDG_CONFIG_HOME: dir,
    XDG_RUNTIME_DIR: dir,
    NO_PROXY: 'localhost,127.0.0.1',
    MOSH_SPIKE_RELAY: relay,
    MOSH_SPIKE_RELAY_CA: CA,
  }, stdin);
}

async function host(extra = [], hz = 440, relay = RELAY) {
  const h = mosh(['host', '--name', 'host', '--output', 'none', '--publish', `tone:${hz}`, ...extra], undefined, relay);
  await until('a ticket', () => h.ticket);
  return h;
}

async function guest(ticket, name, hz) {
  const g = mosh(['join', '-', '--name', name, '--output', 'none', '--publish', `tone:${hz}`], ticket);
  await until(`${name} to join`, () => g.log().some((l) => l.text.startsWith('joined as')));
  return g;
}

const events = (page) => page.evaluate(() => window.api.events());
const audio = (page, from, to) => page.evaluate(([f, t]) => window.api.audio(f, t), [from, to]);
const tone = (page, key) => page.evaluate((k) => window.api.tone(k), key);
const join = (page, ticket, relays = [RELAY]) =>
  page.evaluate(([t, r]) => window.api.join(t, r), [ticket, relays]);
const event = (page, what, test, ms) =>
  until(what, async () => (await events(page)).find(test), ms);
const sequence = (list, t0) =>
  list.map((e) => {
    const extra = e.type === 'room' ? `(host ${e.host}, ${e.members.length} members)`
      : e.type === 'ended' ? `(${e.reason}${e.detail ? `: ${e.detail}` : ''})` : '';
    return `${e.type}${extra}@${e.t - t0}ms`;
  }).join(' > ');

async function listening(page, key, frames = 100) {
  await until(`${frames} frames of ${key}`, async () => (await audio(page))[key]?.frames >= frames);
}

const checks = {
  async join(page) {
    const h = await host();
    const t0 = Date.now();
    if (process.env.OLD_HOST) {
      assert.deepStrictEqual(await join(page, h.ticket), { ok: false, error: 'refused' });
      const ended = (await events(page)).at(-1);
      say('  events:', sequence(await events(page), t0));
      assert.match(ended.detail, /newer version of AudioMosh/);
      await h.stop();
      return;
    }
    assert.deepStrictEqual(await join(page, h.ticket), { ok: true });
    say(`  resolved after ${Date.now() - t0} ms`);
    await listening(page, key(0, 0), 250);
    const seen = await events(page);
    say('  events:', sequence(seen, t0));
    const room = seen.findLast((e) => e.type === 'room');
    say('  members:', JSON.stringify(room.members.map(({ avatar, ...m }) => m)));
    say('  avatar:', JSON.stringify(room.members[1].avatar));
    say('  stage:', JSON.stringify(room.stage));
    assert.strictEqual(room.members.find((m) => m.name === 'web').listenOnly, true);
    say('  audio:', JSON.stringify(await audio(page)));
    const heard = await tone(page, key(0, 0));
    say('  decoded:', JSON.stringify(heard));
    assert(Math.abs(heard.hz - 440) <= 5 && heard.peak > 0.05);
    say('  host log:', h.log().find((l) => l.text.includes('"web"')).text);
    await page.evaluate(() => window.api.setOwnDelay(180));
    const latency = await until('the own delay at the host', () =>
      h.log().find((l) => /^latency "web" .* ms$/.test(l.text)));
    say('  host log:', latency.text);

    const before = Date.now();
    await page.evaluate(() => window.api.leave());
    const gone = await until('the host to drop the page', () =>
      h.log(before).find((l) => l.text.startsWith('host ') && !l.text.includes('"web"')));
    say(`  leave(): host dropped the member after ${gone.t - before} ms:`, gone.text);
    await event(page, 'ended', (e) => e.type === 'ended');
    const after = await events(page);
    say('  events:', sequence(after.slice(-1), before));
    assert.strictEqual(after.at(-1).reason, 'left');
    const frames = (await audio(page))[key(0, 0)].frames;
    await sleep(500);
    assert.strictEqual((await audio(page))[key(0, 0)].frames, frames, 'no audio after ended');
    await h.stop();
  },

  async handoff(page) { await migrate(page, 'SIGINT'); },
  async failover(page) { await migrate(page, 'SIGKILL'); },

  async relay(page) {
    const h = await host();
    const sockets = [];
    const seen = (s) => sockets.push(s.url());
    page.on('websocket', seen);
    page.on('request', seen);
    const t0 = Date.now();
    const got = await join(page, h.ticket, ['https://relay.example.net/']);
    say(`  join: ${JSON.stringify(got)} after ${Date.now() - t0} ms`);
    say('  events:', sequence(await events(page), t0));
    await sleep(1000);
    page.off('websocket', seen);
    page.off('request', seen);
    say(`  requests and sockets from the page: ${sockets.length}`);
    say(`  host log lines naming web: ${h.log().filter((l) => l.text.includes('"web"')).length}`);
    assert.deepStrictEqual(got, { ok: false, error: 'relay' });
    assert.strictEqual(sockets.length, 0);
    const defaults = await page.evaluate(() => window.api.defaultRelays());
    say('  default_relays():', defaults.join(' '));
    await h.stop();
  },

  async ended(page) {
    const h = await host();
    assert((await join(page, h.ticket)).ok);
    await listening(page, key(0, 0), 20);
    let t0 = Date.now();
    await h.stop('SIGINT');
    await event(page, 'ended', (e) => e.type === 'ended');
    say('  host leaves, page alone:', sequence((await events(page)).slice(2), t0));

    const one = await host(['--invite-uses', '1']);
    const first = await guest(one.ticket, 'first', 660);
    t0 = Date.now();
    say('  used-up invite:', JSON.stringify(await join(page, one.ticket)),
      sequence(await events(page), t0));
    await first.stop();
    await one.stop('SIGKILL');

    const two = await host();
    const at = two.ticket.length - 8;
    const forged = two.ticket.slice(0, at) + (two.ticket[at] === 'a' ? 'b' : 'a') +
      two.ticket.slice(at + 1);
    t0 = Date.now();
    say('  wrong token:', JSON.stringify(await join(page, forged)), sequence(await events(page), t0));
    await two.stop('SIGKILL');
  },

  async expired(page) {
    const h = await host(['--invite-expires', '1']);
    await sleep(61000);
    const t0 = Date.now();
    say('  expired invite:', JSON.stringify(await join(page, h.ticket)),
      sequence(await events(page), t0));
    await h.stop('SIGKILL');
  },

  async lost(page) {
    const h = await host();
    assert((await join(page, h.ticket)).ok);
    await listening(page, key(0, 0), 20);
    const t0 = Date.now();
    await h.stop('SIGKILL');
    await event(page, 'ended', (e) => e.type === 'ended', 90000);
    say('  host killed, page alone:', sequence((await events(page)).slice(2), t0));
    assert.strictEqual((await events(page)).at(-1).reason, 'lost');
  },

  // Stops a relay of its own, so the shared one stays up.
  async down(page) {
    const { url, relay } = await ownRelay();
    const h = await host([], 440, url);
    await relay.stop('SIGKILL');
    const t0 = Date.now();
    const got = await join(page, h.ticket, [url]);
    say(`  relay down: ${JSON.stringify(got)} after ${Date.now() - t0} ms`,
      sequence(await events(page), t0));
    assert.deepStrictEqual(got, { ok: false, error: 'relay' });
    await h.stop('SIGKILL');
  },
};

async function migrate(page, signal) {
  const h = await host();
  const g = await guest(h.ticket, 'app', 660);
  assert((await join(page, h.ticket)).ok);
  await listening(page, key(0, 0));
  say('  before:', JSON.stringify(await tone(page, key(0, 0))), 'from member 0');
  const t0 = Date.now();
  await h.stop(signal);
  const room = await event(page, 'the new host', (e) => e.t >= t0 && e.type === 'room' && e.host === 1, 80000);
  await until('audio from the new host', async () => (await audio(page, room.t))[key(1, 0)]?.frames >= 100);
  const seen = await events(page);
  say('  events:', sequence(seen.filter((e) => e.t >= t0), t0));
  const old = (await audio(page))[key(0, 0)];
  const now = (await audio(page, room.t))[key(1, 0)];
  say(`  last frame of the old host at ${old.lastT - t0} ms, first of the new at ${now.firstT - t0} ms`);
  say('  audio:', JSON.stringify(await audio(page)));
  const heard = await tone(page, key(1, 0));
  say('  after:', JSON.stringify(heard), 'from member 1');
  assert(Math.abs(heard.hz - 660) <= 7 && heard.peak > 0.05);
  assert(seen.some((e) => e.t >= t0 && e.type === 'searching'));
  say('  new host log:', g.log(t0).filter((l) => /hosting|left|Lost|^host /.test(l.text))
    .map((l) => `${l.text} @${l.t - t0}ms`).slice(0, 4).join(' | '));
  await page.evaluate(() => window.api.leave());
  await event(page, 'ended', (e) => e.type === 'ended');
  await g.stop();
}

/** A second relay, on the ports after the first one's. */
async function ownRelay() {
  const config = fs.readFileSync(RELAY_CONFIG, 'utf8')
    .replace('127.0.0.1:3340', '127.0.0.1:3350')
    .replace('127.0.0.1:3443', '127.0.0.1:3453')
    .replace(/relay_urls = .*/, 'relay_urls = ["https://localhost:3453/"]');
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'mosh-e2e-')), 'relay.toml');
  fs.writeFileSync(file, config);
  const relay = start(RELAY_BIN, ['--config-path', file], process.env);
  await until('the second relay', () => fetch('http://127.0.0.1:3350/').then(() => true, () => false));
  return { url: 'https://localhost:3453/', relay };
}

function serve() {
  const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm' };
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://x').pathname.replace(/\/$/, '/index.html');
    const file = path.join(ROOT, path.normalize(url));
    fs.readFile(file, (err, body) => {
      if (err) return res.writeHead(404).end();
      res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
      res.end(body);
    });
  });
  return new Promise((r) => server.listen(PORT, 'localhost', () => r(server)));
}

(async () => {
  const wanted = process.argv.slice(2);
  const names = wanted.length ? wanted : process.env.OLD_HOST ? ['join'] : Object.keys(checks);
  const server = await serve();
  const relay = start(RELAY_BIN, ['--config-path', RELAY_CONFIG], process.env);
  await until('the relay', () => fetch('http://127.0.0.1:3340/').then(() => true, () => false));
  const browser = await chromium.launch({ args: ['--ignore-certificate-errors'] });
  const consoleLines = [];
  let failed = 0;
  for (const name of names) {
    say(`== ${name}`);
    const page = await browser.newPage();
    page.on('console', (m) => consoleLines.push(redact(`${m.type()}: ${m.text()}`)));
    page.on('pageerror', (e) => consoleLines.push(redact(`pageerror: ${e.message}`)));
    try {
      await page.goto(`http://localhost:${PORT}/test/`);
      await page.waitForFunction(() => window.ready);
      await checks[name](page);
      say(`PASS ${name}`);
    } catch (e) {
      failed++;
      say(`FAIL ${name}: ${e.message}`);
      for (const p of running) say(p.log().slice(-15).map((l) => l.text).join('\n'));
      say(JSON.stringify(await events(page).catch(() => [])).slice(0, 2000));
    }
    await page.close();
    for (const p of running) if (p !== relay) await p.stop('SIGKILL');
  }
  say(`page console: ${consoleLines.length} lines`);
  consoleLines.slice(0, 10).forEach((l) => say(' ', l));
  await browser.close();
  if (running.has(relay)) await relay.stop('SIGKILL');
  server.close();
  process.exit(failed ? 1 : 0);
})();

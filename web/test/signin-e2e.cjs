// "Sign in with Discord" on the invite page, end to end: the built page, the pass service's own
// code in workerd and `mosh` as the host. Discord is stood in for, and no production key is used.
// friends-e2e.cjs beside this one checks the friends list on the same rig.
//
//   SITE=<site/stage.sh's folder with listen/ from ../build.sh in join/listen, built with
//         signin-mosh.patch applied, so that the page believes the test service> \
//   API=<services/api with `npm ci` run> WRANGLER=<site/deploy's wrangler binary> \
//   MOSH=<mosh built with signin-mosh.patch> CA=<ca.der> \
//   RELAY_BIN=<iroh-relay> RELAY_CONFIG=<relay.toml> [SHOTS=<folder for screenshots>] \
//   node signin-e2e.cjs [check ...]
//
// signin-mosh.patch also carries the spike's relay variables, because
// prototypes/web-listener/harness/mosh-spike-relay.patch no longer applies to net.rs.
//
// SITE and API are absolute paths. The relay is the one page-e2e.cjs uses. CERT and KEY default to
// relay.pem and relay.key beside RELAY_CONFIG.
//
// The browser resolves discord.com, cdn.discordapp.com, api.audiomosh.party, audiomosh.party and
// oneeyeturner.github.io to one local HTTPS server, and every other name to nothing.
const playwright = require('playwright');
const assert = require('node:assert');
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { PORT, redact, sleep, say, running, until, start, mosh, serve, probe } = require('./page-e2e.cjs');

const { SITE, API, WRANGLER, CA, RELAY_BIN, RELAY_CONFIG, SHOTS, RELAY = 'https://localhost:3443/' } = process.env;
for (const k of ['SITE', 'API', 'WRANGLER', 'MOSH', 'CA', 'RELAY_BIN', 'RELAY_CONFIG']) {
  if (!process.env[k]) throw new Error(`set ${k}`);
}
const CERT = process.env.CERT ?? path.join(path.dirname(RELAY_CONFIG), 'relay.pem');
const KEY = process.env.KEY ?? path.join(path.dirname(RELAY_CONFIG), 'relay.key');

const FRONT = 8443;
const PAGES = 8788;
const LOCAL = `http://localhost:${PORT}`;
const PARTY = 'https://audiomosh.party';
const OLD = 'https://oneeyeturner.github.io';
const APP_ID = '1579251998383939636';
// The test service key of services/api/test/vectors/pass.json, which signin-mosh.patch pins.
const SERVICE_SEED = '11'.repeat(32);
const IDS = { friend: '700000000000000001', host: '700000000000000002', stranger: '700000000000000003' };
const AVATAR = 'ab'.repeat(16);
const FRIEND = { id: IDS.friend, username: 'webby', global_name: 'Webby', avatar: AVATAR };
const STRANGER = { id: IDS.stranger, username: 'sam', global_name: 'Sam', avatar: null };
const USED_UP = /^This invite has been used up/;
const random = () => crypto.randomBytes(12).toString('hex');

/** Discord as the page and the pass service see it, and what each asked it. `friends` holds each
 * account's friends by id. With `withhold`, a token is granted `identify` alone. With
 * `refuseScope`, a request for more is refused as a whole. */
const discord = { user: FRIEND, hold: false, withhold: false, refuseScope: false, friends: new Map(), codes: new Map(), tokens: new Map(), scopes: new Map(), authorizations: [], exchanges: [] };
/** Every request the local HTTPS server answered. */
const heard = [];

const bearer = (header) => (header ?? '').replace(/^Bearer /, '');

/** A token of `user` for `scope`, which the stand-in then honors. */
function issue(user, scope) {
  const token = `token-${random()}`;
  discord.tokens.set(token, user);
  discord.scopes.set(token, scope.split(' '));
  return token;
}

/** Discord's answer to the friends request made with `token`. */
function relationships(token) {
  const user = discord.tokens.get(token);
  if (!user) return { status: 401, body: {} };
  if (!discord.scopes.get(token).includes('relationships.read')) return { status: 403, body: {} };
  return { status: 200, body: (discord.friends.get(user.id) ?? []).map((u) => ({ type: 1, user: u })) };
}

function toDiscord(req, url, body, res) {
  const cors = req.headers.origin ? { 'access-control-allow-origin': req.headers.origin } : {};
  const json = (status, value) => {
    res.writeHead(status, { 'content-type': 'application/json', ...cors });
    res.end(JSON.stringify(value));
  };
  if (url.pathname === '/oauth2/authorize') {
    const q = url.searchParams;
    discord.authorizations.push({ query: q, referer: req.headers.referer });
    if (discord.hold) {
      res.writeHead(200, { 'content-type': 'text/html' });
      return res.end('<!doctype html><title>Discord stand-in</title><p>Discord stand-in</p>');
    }
    const code = `code-${random()}`;
    const scope = discord.withhold ? 'identify' : q.get('scope');
    discord.codes.set(code, { challenge: q.get('code_challenge'), redirect: q.get('redirect_uri'), user: discord.user, scope });
    const to = new URL(q.get('redirect_uri'));
    const refused = discord.refuseScope && q.get('scope') !== 'identify';
    to.search = new URLSearchParams({ ...(refused ? { error: 'invalid_scope' } : { code }), state: q.get('state') });
    res.writeHead(302, { location: to.href });
    return res.end();
  }
  if (req.method === 'OPTIONS') {
    res.writeHead(204, { ...cors, 'access-control-allow-headers': 'authorization' });
    return res.end();
  }
  if (url.pathname === '/api/v10/oauth2/token' && req.method === 'POST') {
    const form = new URLSearchParams(body.toString());
    const grant = discord.codes.get(form.get('code'));
    const verifier = form.get('code_verifier') ?? '';
    const ok = grant
      && form.get('grant_type') === 'authorization_code'
      && form.get('client_id') === APP_ID
      && form.get('redirect_uri') === grant.redirect
      && !form.has('client_secret')
      && crypto.createHash('sha256').update(verifier).digest('base64url') === grant.challenge;
    discord.exchanges.push({ ok: Boolean(ok), code: form.get('code'), verifier, cookie: req.headers.cookie });
    if (!ok) return json(400, { error: 'invalid_grant' });
    discord.codes.delete(form.get('code'));
    const token = issue(grant.user, grant.scope);
    return json(200, { access_token: token, token_type: 'Bearer', scope: grant.scope, expires_in: 604800 });
  }
  if (url.pathname === '/api/v10/users/@me') {
    const user = discord.tokens.get(bearer(req.headers.authorization));
    return user ? json(200, user) : json(401, { code: 0 });
  }
  if (url.pathname === '/api/v10/users/@me/relationships') {
    const answer = relationships(bearer(req.headers.authorization));
    return json(answer.status, answer.body);
  }
  res.writeHead(404, cors).end();
}

/** The pass service and its directory, as services/api has them, in workerd. Its one way out is
 * Discord: `@me` and the friends list. */
async function passService() {
  const { build } = require(path.join(API, 'node_modules/esbuild'));
  const { Miniflare, Response, convertV4MiniflareOptions } = require(path.join(API, 'node_modules/miniflare'));
  const bundle = await build({ entryPoints: [path.join(API, 'src/index.ts')], bundle: true, format: 'esm', write: false, external: ['cloudflare:workers'] });
  const config = JSON.parse(fs.readFileSync(path.join(API, 'wrangler.jsonc'), 'utf8').replace(/^\s*\/\/.*$/gm, ''));
  return new Miniflare(convertV4MiniflareOptions({
    modules: true,
    script: bundle.outputFiles[0].text,
    compatibilityDate: config.compatibility_date,
    bindings: { ...config.vars, PASS_SIGNING_KEY: SERVICE_SEED },
    durableObjects: { DIRECTORY: { className: 'Directory', useSQLite: true } },
    outboundService: (request) => {
      const token = bearer(request.headers.get('authorization'));
      if (request.url === 'https://discord.com/api/v10/users/@me/relationships') {
        const answer = relationships(token);
        return Response.json(answer.body, { status: answer.status });
      }
      const user = discord.tokens.get(token);
      if (request.url !== 'https://discord.com/api/v10/oauth2/@me' || !user) return Response.json({}, { status: 401 });
      return Response.json({ application: { id: APP_ID }, scopes: discord.scopes.get(token), user: { id: user.id } });
    },
  }));
}

async function toPassService(mf, req, body, res, entry) {
  const headers = {};
  for (const k of ['origin', 'content-type', 'access-control-request-method', 'access-control-request-headers']) {
    if (req.headers[k]) headers[k] = req.headers[k];
  }
  // The Worker answers one origin, https://audiomosh.party. A page on localhost, where the room
  // checks run for their local relay, is forwarded as that origin, and the Worker's allow-origin
  // is turned back. The "at audiomosh.party" check passes both through untouched.
  const local = headers.origin === LOCAL;
  if (local) headers.origin = PARTY;
  const answer = await mf.dispatchFetch(`https://api.audiomosh.party${req.url}`, { method: req.method, headers, body: body.length ? body : undefined });
  const out = Object.fromEntries(answer.headers);
  if (local && out['access-control-allow-origin'] === PARTY) out['access-control-allow-origin'] = LOCAL;
  entry.status = answer.status;
  res.writeHead(answer.status, out);
  res.end(Buffer.from(await answer.arrayBuffer()));
}

function front(mf) {
  const server = https.createServer({ cert: fs.readFileSync(CERT), key: fs.readFileSync(KEY) }, (req, res) => {
    const chunks = [];
    req.on('data', (d) => chunks.push(d));
    req.on('end', () => {
      const host = req.headers.host.split(':')[0];
      const url = new URL(req.url, `https://${host}`);
      const body = Buffer.concat(chunks);
      const entry = { host, method: req.method, path: url.pathname, origin: req.headers.origin, body: body.toString() };
      heard.push(entry);
      if (host === 'discord.com') return toDiscord(req, url, body, res);
      if (host === 'cdn.discordapp.com') {
        res.writeHead(200, { 'content-type': 'image/png' });
        return res.end(fs.readFileSync(path.join(SITE, 'join/icon.png')));
      }
      if (host === 'api.audiomosh.party') return toPassService(mf, req, body, res, entry).catch(() => res.destroy());
      // audiomosh.party and the old address: the site as Cloudflare Pages serves it, headers and all.
      http.get({ host: '127.0.0.1', port: PAGES, path: req.url }, (from) => {
        res.writeHead(from.statusCode, from.headers);
        from.pipe(res);
      });
    });
  });
  return new Promise((r) => server.listen(FRONT, '127.0.0.1', () => r(server)));
}

/** `wrangler pages dev` on the site as stage.sh lays it out for Cloudflare. */
async function cloudflarePages() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mosh-pages-'));
  const out = path.join(dir, 'site');
  const stage = spawn('bash', [path.join(__dirname, '../../site/stage.sh'), 'cloudflare', out, path.join(SITE, 'join/listen')], { stdio: 'inherit' });
  assert.strictEqual(await new Promise((r) => stage.on('exit', r)), 0);
  // The page with sign-in on at audiomosh.party, whichever way the file ships.
  const script = path.join(out, 'join/signin.js');
  const live = /^  var LIVE = (?:true|false);$/m;
  const source = fs.readFileSync(script, 'utf8');
  assert.match(source, live);
  fs.writeFileSync(script, source.replace(live, '  var LIVE = true;'));
  const child = spawn(WRANGLER, ['pages', 'dev', 'site', '--ip', '127.0.0.1', '--port', String(PAGES)], { cwd: dir, detached: true, stdio: 'ignore' });
  const stop = () => process.kill(-child.pid, 'SIGKILL');
  await until('wrangler pages dev', () => fetch(`http://127.0.0.1:${PAGES}/join/`).then((r) => r.ok, () => false), 60000).catch((e) => {
    stop();
    throw e;
  });
  return { stop };
}

/** Starts the services and the browser, and gives what a check does with them. */
async function rig() {
  // The run calls no real service: wrangler sends no telemetry, and neither it nor Miniflare asks
  // Cloudflare what a request looks like there.
  Object.assign(process.env, { WRANGLER_SEND_METRICS: 'false', WRANGLER_SEND_ERROR_REPORTS: 'false', CLOUDFLARE_CF_FETCH_ENABLED: 'false' });
  const serviceKey = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'mosh-service-')), 'service.key');
  fs.writeFileSync(serviceKey, Buffer.from(SERVICE_SEED, 'hex'), { mode: 0o600 });
  const mf = await passService();
  const servers = [await serve(), await front(mf)];
  const pages = await cloudflarePages();
  const relay = start(RELAY_BIN, ['--config-path', RELAY_CONFIG], process.env);
  await until('the relay', () => fetch('http://127.0.0.1:3340/').then(() => true, () => false));
  const to = `127.0.0.1:${FRONT}`;
  const rules = ['discord.com', 'cdn.discordapp.com', 'api.audiomosh.party', 'audiomosh.party', new URL(OLD).hostname].map((h) => `MAP ${h} ${to}`);
  // Chromium takes a proxy from the environment even with --no-proxy-server, and a proxy would
  // resolve the names itself and reach the real Discord.
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(https?|all|ftp)_proxy$/i.test(k)));
  const browser = await playwright.chromium.launch({
    env,
    args: ['--ignore-certificate-errors', '--no-proxy-server', `--host-resolver-rules=${rules.join(', ')}, MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1`],
  });
  say('chromium', browser.version());
  const reach = await browser.newPage({ ignoreHTTPSErrors: true });
  await reach.goto('https://discord.com/reach');
  assert(heard.some((r) => r.host === 'discord.com' && r.path === '/reach'), 'discord.com is not the stand-in');
  await reach.close();
  const requested = [];
  const consoleLines = [];

  /** A context of its own, so storage starts empty. */
  async function profile() {
    const context = await browser.newContext({ viewport: { width: 520, height: 900 }, deviceScaleFactor: 2, colorScheme: 'dark', ignoreHTTPSErrors: true });
    await context.addInitScript(probe);
    await context.addInitScript(() => {
      window.audioContexts = 0;
      window.AudioContext = class extends AudioContext {
        constructor(options) {
          super(options);
          window.audioContexts++;
        }
      };
    });
    context.on('request', (r) => requested.push({ url: r.url(), referer: r.headers().referer ?? '' }));
    context.on('page', (page) => {
      page.on('console', (m) => consoleLines.push(`${m.type()}: ${m.text()}`));
      page.on('pageerror', (e) => consoleLines.push(`pageerror: ${e.message}`));
    });
    return context;
  }
  async function visit(context, ticket, origin = LOCAL, marks = []) {
    const page = await context.newPage();
    const query = [...(origin === LOCAL ? [`relay=${RELAY}`] : []), ...marks].join('&');
    await page.goto(`${origin}/join/${query && `?${query}`}#${ticket}`);
    await page.waitForSelector('#discord:not([hidden])');
    return page;
  }
  const shot = (page, name) => SHOTS && page.screenshot({ path: path.join(SHOTS, name), fullPage: true });
  const status = (page) => page.textContent('#status');
  const saying = (page, re) => until(`status ${re}`, async () => re.test(await status(page)));
  const stored = (page) => page.evaluate(() => localStorage.getItem('audiomosh.web.discord'));
  const storage = (page) => page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, location.href]));
  async function join(page) {
    if (await page.isVisible('#listen')) await page.click('#listen');
    await page.waitForSelector('#join:not([hidden])');
    await page.fill('#name', 'web tester');
    await page.click('#join-button');
  }
  async function pressSignIn(page, button = '#discord-in') {
    const [popup] = await Promise.all([page.waitForEvent('popup'), page.click(button)]);
    return popup;
  }
  async function signIn(page, user = FRIEND, button = '#discord-in') {
    discord.user = user;
    const popup = await pressSignIn(page, button);
    if (!popup.isClosed()) await popup.waitForEvent('close');
    await page.waitForSelector('#discord-user:not([hidden])');
    return popup;
  }
  /** A host whose Discord friend is FRIEND and nobody else. */
  async function host(more = [], env = {}) {
    const h = mosh(['host', '--name', 'host', '--output', 'none', '--publish', 'tone:440', '--pass-service', serviceKey, '--discord', IDS.host, '--friend', IDS.friend, ...more], '', { env });
    await until('a ticket', () => h.ticket);
    return h;
  }
  /** A one-person invite that a `mosh join` peer has used up, given what `paste` makes of it. */
  async function usedUp(paste = (ticket) => ticket) {
    const h = await host(['--invite-uses', '1']);
    const app = mosh(['join', '-', '--name', 'app', '--output', 'none', '--publish', 'tone:660'], `${paste(h.ticket)}\n`);
    await until('the app guest', () => app.log().some((l) => l.text.startsWith('joined as')));
    return { h, app };
  }
  /** A host whose invite asks before it lets a stranger in, and says who waits. */
  const asking = () => host([], { MOSH_E2E_ASK: '1' });
  const knocks = (h) => h.log().filter((l) => l.text.startsWith('knocks ')).map((l) => l.text);
  const text = (page, id) => page.textContent(id);
  const top = async (page, selector) => (await page.locator(selector).boundingBox()).y;
  const background = (page, selector) => page.$eval(selector, (e) => getComputedStyle(e).backgroundColor);
  /** The room's 440 Hz is coming out of the page. */
  async function hears(page) {
    await until('audio', async () => (await page.evaluate(() => window.moshListen.decoded)) >= 250);
    await sleep(500);
    const played = await page.evaluate(() => window.played());
    assert(Math.abs(played.hz - 440) <= 3 && played.peak > 0.05, JSON.stringify(played));
    return played;
  }
  const roomLine = (p) => p.log().filter((l) => l.text.startsWith('host ')).at(-1)?.text ?? '';
  const walkedIn = (h) => h.log().some((l) => l.text.startsWith('a friend walked in'));

  let failed = 0;
  const wanted = process.argv.slice(2);
  const check = async (name, run) => {
    if (wanted.length && !wanted.includes(name)) return;
    say(`== ${name}`);
    discord.user = FRIEND;
    discord.hold = false;
    discord.withhold = false;
    discord.refuseScope = false;
    try {
      await run();
      say(`PASS ${name}`);
    } catch (e) {
      failed++;
      say(`FAIL ${name}: ${e.message}`);
      for (const p of running) say(p.log().slice(-15).map((l) => l.text).join('\n'));
    }
    for (const context of browser.contexts()) await context.close();
    for (const p of running) if (p !== relay) await p.stop('SIGKILL');
  };

  /** Says what the page's console held, closes everything and exits. */
  async function finish() {
    const tokens = [...discord.tokens.keys()];
    const spoken = consoleLines.filter((l) => tokens.some((t) => l.includes(t)));
    assert.strictEqual(spoken.length, 0, 'a token in the console');
    say(`page console: ${consoleLines.length} lines`);
    consoleLines.slice(0, 20).forEach((l) => say(' ', redact(l)));
    await browser.close();
    await mf.dispose();
    pages.stop();
    if (running.has(relay)) await relay.stop('SIGKILL');
    for (const server of servers) server.close();
    process.exit(failed ? 1 : 0);
  }

  return { browser, mf, serviceKey, requested, consoleLines, profile, visit, shot, saying, status, stored, storage, join, pressSignIn, signIn, host, usedUp, asking, knocks, text, top, background, hears, roomLine, walkedIn, check, finish };
}

module.exports = { rig, discord, heard, issue, IDS, FRIEND, STRANGER, SERVICE_SEED, LOCAL, PARTY, OLD, APP_ID };

if (require.main === module) (async () => {
  const { browser, requested, profile, visit, shot, saying, status, stored, storage, join, pressSignIn, signIn, host, usedUp, asking, knocks, text, top, background, hears, roomLine, walkedIn, check, finish } = await rig();

  await check('signed out', async () => {
    const { h } = await usedUp();
    const page = await visit(await profile(), h.ticket);
    await join(page);
    await saying(page, USED_UP);
    say('  signed out, a used-up invite:', await status(page));
    assert(!walkedIn(h) && !roomLine(h).includes('web tester'));
  });

  await check('sign in', async () => {
    const page = await visit(await profile(), 'mosh2' + 'a'.repeat(80));
    // A visitor who just follows the link: the row stands above Listen and says what it gets them.
    assert(await top(page, '#discord-in') < await top(page, '#listen'));
    assert.strictEqual(await text(page, '#discord-lead'), 'Discord friends walk in without waiting.');
    assert(!(await page.isVisible('#discord-first')) && !(await page.isVisible('#discord-why')));
    assert.notStrictEqual(await background(page, '#discord-in'), await background(page, '#open'));
    await shot(page, 'signin-button.png');
    await shot(page, 'signin-prominent.png');

    discord.hold = true;
    const held = await pressSignIn(page);
    await held.waitForURL(/discord\.com/);
    assert(await page.isVisible('#discord-cancel'));
    assert.strictEqual(await page.textContent('#discord-wait-text'), 'Waiting for Discord in the other window\u2026');
    assert.strictEqual(await held.evaluate(() => window.opener), null, "Discord's page has no opener");
    await shot(page, 'signin-waiting.png');
    await page.click('#discord-cancel');
    assert(await page.isVisible('#discord-in'));
    await held.close();
    discord.hold = false;

    const from = requested.length;
    const popup = await signIn(page);
    assert.strictEqual(await page.textContent('#discord-name'), 'Webby');
    await until('the picture', () => page.$eval('#discord-avatar', (img) => img.naturalWidth > 0));
    assert(!(await page.isVisible('#discord-renew')), 'no renewal with 7 days left');
    await shot(page, 'signin-signed-in.png');

    const { query, referer } = discord.authorizations.at(-1);
    assert.strictEqual(query.get('redirect_uri'), `${LOCAL}/join/discord/`);
    assert.strictEqual(query.get('scope'), 'identify relationships.read');
    assert.strictEqual(query.get('prompt'), null);
    assert.strictEqual(referer, undefined, 'Discord is told no referrer');
    const exchange = discord.exchanges.at(-1);
    assert(exchange.ok && !exchange.cookie);

    const record = JSON.parse(await stored(page));
    assert.deepStrictEqual(Object.keys(record), ['v', 'pass', 'expires_at_ms', 'name', 'avatar_id', 'avatar_hash', 'friends_scope']);
    assert(/^[0-9a-f]{284}$/.test(record.pass) && record.avatar_id === IDS.friend);
    say('  stored:', JSON.stringify({ ...record, pass: `${record.pass.length} hex` }));
    const token = [...discord.tokens.keys()].at(-1);
    const kept = await storage(page);
    assert(!kept.includes(token) && !kept.includes(exchange.code) && !kept.includes(exchange.verifier));

    assert.strictEqual(popup.url(), `${LOCAL}/join/discord/`, "the window's last address");
    const since = requested.slice(from);
    const withCode = since.filter((r) => r.url.includes(exchange.code));
    assert.deepStrictEqual(withCode.map((r) => new URL(r.url).pathname), ['/join/discord/'], 'only the redirect carries the code');
    for (const { url, referer } of since) {
      for (const secret of [token, record.pass, exchange.verifier]) assert(!url.includes(secret) && !referer.includes(secret), `a secret in ${new URL(url).pathname}`);
      assert(!referer.includes(exchange.code) && !referer.includes(query.get('state')), 'no referrer carries the answer');
      if (!url.startsWith('https://cdn.discordapp.com/')) assert(!url.includes(IDS.friend), `the Discord id in ${url}`);
    }
    say('  asked:', [...new Set(since.map((r) => new URL(r.url)).map((u) => u.host + u.pathname.replace(IDS.friend, '<id>')))].join(' '));
  });

  await check('friend walks in', async () => {
    const { h, app } = await usedUp();
    const page = await visit(await profile(), h.ticket);
    await signIn(page);
    await join(page);
    await saying(page, /^You are in the room\.$/);
    await hears(page);
    assert.strictEqual(await text(page, '#account'), 'Signed in as Webby.');
    assert(!(await page.evaluate(() => window.statuses)).some((s) => s.includes('Waiting for the host')), 'no knock');
    await until('the host to say a friend walked in', () => walkedIn(h));
    await until('the verified mark at the host', () => roomLine(h).includes('verified ["web tester"]'));
    await until('the mark at the other guest', () => roomLine(app).includes('verified ["web tester"]'));
    say('  host:', roomLine(h));
    assert.strictEqual(await page.textContent('#host'), 'host is hosting. Signed in with Discord.');
    await shot(page, 'signin-in-room.png');

    // The page dials the next host itself, and shows its pass again.
    await h.stop('SIGINT');
    await until('the new host', async () => (await page.textContent('#host')).startsWith('app is hosting.'), 80000);
    await until('the mark at the new host', () => roomLine(app).startsWith('host "app"') && roomLine(app).includes('verified ["web tester"]'), 30000);
    assert.strictEqual(await page.textContent('#host'), 'app is hosting. Signed in with Discord.');
    say('  new host:', roomLine(app));
  });

  await check('not a friend', async () => {
    const { h } = await usedUp();
    const context = await profile();
    const page = await visit(context, h.ticket);
    await signIn(page, STRANGER);
    await join(page);
    await saying(page, USED_UP);
    say('  signed in as a stranger, a used-up invite:', await status(page));
    assert(!walkedIn(h) && !roomLine(h).includes('web tester'));
    // The pass did go out: with a live link the same stranger gets in, marked.
    const open = await host();
    const again = await visit(context, open.ticket);
    await join(again);
    await until('the mark', () => roomLine(open).includes('verified ["web tester"]'));
    assert(!walkedIn(open));
  });

  await check('forged answer', async () => {
    const context = await profile();
    const page = await visit(context, 'mosh2' + 'a'.repeat(80));
    const exchanges = discord.exchanges.length;
    discord.hold = true;
    const held = await pressSignIn(page);
    await held.waitForURL(/discord\.com/);
    const other = await context.newPage();
    await other.goto(`${LOCAL}/join/`);
    const forged = 'x'.repeat(43);
    await other.evaluate((state) => {
      const channel = new BroadcastChannel('audiomosh.discord');
      for (const message of [{ state, code: 'attacker' }, { code: 'attacker' }, 'attacker', { state, error: 'access_denied' }]) channel.postMessage(message);
    }, forged);
    const byHand = await context.newPage();
    // It closes itself as soon as it has run.
    await byHand.goto(`${LOCAL}/join/discord/?code=attacker&state=${forged}`).catch(() => {});
    await sleep(1000);
    assert(await page.isVisible('#discord-cancel'), 'still waiting for its own answer');
    await page.click('#discord-cancel');
    const late = await context.newPage();
    await late.goto(`${LOCAL}/join/discord/?code=attacker&state=${discord.authorizations.at(-1).query.get('state')}`).catch(() => {});
    await sleep(1000);
    assert(await page.isVisible('#discord-in'));
    assert.strictEqual(await stored(page), null);
    assert.strictEqual(discord.exchanges.length, exchanges, 'no code was traded');
    say('  wrong state, a message with none, and a callback opened by hand: ignored, still signed out');
  });

  await check('sign out', async () => {
    const h = await host();
    const page = await visit(await profile(), h.ticket);
    await signIn(page);
    await join(page);
    await until('the mark', () => roomLine(h).includes('verified ["web tester"]'));
    await page.click('#leave');
    await until('the page to leave', () => !roomLine(h).includes('web tester'));
    const key = await page.evaluate(() => localStorage.getItem('audiomosh.web.identity'));
    await page.click('#discord-signout');
    assert.strictEqual(await stored(page), null);
    assert.strictEqual(await page.evaluate(() => localStorage.getItem('audiomosh.web.identity')), key);
    assert(await page.isVisible('#discord-in'));
    await join(page);
    await until('the page back', () => roomLine(h).includes('web tester'));
    await sleep(500);
    assert(roomLine(h).includes('verified []'), roomLine(h));
    assert.strictEqual(await page.textContent('#host'), 'host is hosting.');
    say('  after sign out:', roomLine(h));
  });

  await check('csp', async () => {
    const context = await profile();
    const page = await visit(context, 'mosh2' + 'a'.repeat(80));
    const tryAll = (urls) => page.evaluate(async (urls) => {
      for (const url of urls) await fetch(url, { mode: 'no-cors' }).catch(() => {});
    }, urls);
    await tryAll(['https://discord.com/api/v10/users/@me', 'https://api.audiomosh.party/healthz', 'https://cdn.discordapp.com/x', 'https://evil.example/x']);
    await page.evaluate(() => { new Image().src = 'https://evil.example/i.png'; });
    await sleep(500);
    const invite = await page.evaluate(() => window.violations);
    say('  invite page violations:', invite.join(', '));
    assert.deepStrictEqual(invite.map((v) => v.split('/x')[0]).sort(), ['connect-src https://cdn.discordapp.com', 'connect-src https://evil.example', 'img-src https://evil.example/i.png']);

    const callback = await context.newPage();
    await callback.addInitScript(() => { window.close = () => {}; });
    await callback.goto(`${LOCAL}/join/discord/`);
    const before = heard.length;
    const got = await callback.evaluate(async () => {
      for (const url of ['https://discord.com/x', 'https://api.audiomosh.party/x', 'https://evil.example/x', '/join/']) await fetch(url, { mode: 'no-cors' }).catch(() => {});
      await new Promise((r) => setTimeout(r, 500));
      return window.violations;
    });
    say('  callback page violations:', got.join(', '));
    assert.strictEqual(got.length, 4);
    assert(got.every((v) => v.startsWith('connect-src')));
    assert.strictEqual(heard.length, before);
  });

  await check('at audiomosh.party', async () => {
    const context = await profile();
    const from = heard.length;
    const page = await visit(context, 'mosh2' + 'a'.repeat(80), PARTY);
    // An account of its own: the directory takes 4 check-ins of one account and then slows it.
    const popup = await signIn(page, { ...FRIEND, id: '700000000000000009' });
    assert.strictEqual(await page.textContent('#discord-name'), 'Webby');
    assert.strictEqual(discord.authorizations.at(-1).query.get('redirect_uri'), `${PARTY}/join/discord/`);
    assert.strictEqual(popup.url(), `${PARTY}/join/discord/`);
    assert(await stored(page));
    assert.deepStrictEqual(await page.evaluate(() => window.violations), []);
    await until('the check-in', () => heard.slice(from).some((r) => r.method === 'POST' && r.path === '/v1/directory' && r.status));
    const api = heard.slice(from).filter((r) => r.host === 'api.audiomosh.party').map((r) => `${r.method} ${r.path} ${r.origin} ${r.status}`);
    say('  the pass service heard:', api.join(', '));
    assert.deepStrictEqual(api.sort(), [`OPTIONS /v1/directory ${PARTY} 204`, `OPTIONS /v1/pass ${PARTY} 204`, `POST /v1/directory ${PARTY} 200`, `POST /v1/pass ${PARTY} 200`]);
  });

  await check('old address to sign in', async () => {
    const context = await profile();
    const ticket = 'mosh2' + 'a'.repeat(80);
    const old = await context.newPage();
    await old.goto(`${OLD}/join/#${ticket}`);
    await old.waitForSelector('#moved-row:not([hidden])');
    assert(!(await old.isVisible('#discord')), 'no sign-in at the old address');
    assert.strictEqual(await old.getAttribute('#moved', 'href'), `${PARTY}/join/?signin#${ticket}`);
    assert.strictEqual(await text(old, '#moved-row'), "Want to skip waiting in your Discord friends' rooms? Sign in with Discord at audiomosh.party.");
    assert(await top(old, '#moved-row') < await top(old, '#listen'));
    await shot(old, 'signin-old-address.png');
    await old.click('#moved');
    await old.waitForURL(`${PARTY}/join/`);
    await old.waitForSelector('#discord:not([hidden])');
    assert.strictEqual(old.url(), `${PARTY}/join/`, 'no fragment left');
    assert.strictEqual(await text(old, '#discord-first'), 'Sign in with Discord first');
    assert(await old.isVisible('#discord-first'));
    assert.strictEqual(await text(old, '#discord-why'), "Your Discord friends' rooms let you in without waiting.");
    assert(await old.isVisible('#discord-why') && !(await old.isVisible('#discord-lead')));
    assert(await top(old, '#discord-in') < await top(old, '#listen'));
    // The page's primary button, as Open AudioMosh is, and as wide.
    assert.strictEqual(await background(old, '#discord-in'), await background(old, '#open'));
    assert.strictEqual((await old.locator('#discord-in').boundingBox()).width, (await old.locator('#open').boundingBox()).width);
    assert(await old.isEnabled('#listen'), 'listening is never blocked');
    await shot(old, 'signin-first.png');
    await signIn(old);
    assert.strictEqual(await text(old, '#discord-next'), 'Now press Listen in the browser.');
    assert(await old.isVisible('#discord-next'));
    await old.click('#listen');
    await old.waitForSelector('#join:not([hidden])');
    assert(!(await old.isVisible('#discord-next')));
    assert.strictEqual(await text(old, '#account'), 'Signed in as Webby.');
    assert.deepStrictEqual(await old.evaluate(() => window.violations), []);
  });

  await check('arrives to sign in, then walks in', async () => {
    // The app takes the link of a sign-in arrival: a friend who pastes it into AudioMosh joins.
    const { h } = await usedUp((ticket) => `${PARTY}/join/?signin#${ticket}`);
    const page = await visit(await profile(), h.ticket, LOCAL, ['signin']);
    assert.strictEqual(page.url(), `${LOCAL}/join/?relay=${RELAY}`, 'neither the ticket nor the mark is left');
    assert(await page.isVisible('#discord-first'));
    await signIn(page);
    assert(await page.isVisible('#discord-next'));
    await join(page);
    await saying(page, /^You are in the room\.$/);
    await until('the host to say a friend walked in', () => walkedIn(h));
    await until('the verified mark at the host', () => roomLine(h).includes('verified ["web tester"]'));
    assert(!(await page.evaluate(() => window.statuses)).some((s) => s.includes('Waiting for the host')), 'no knock');
  });

  await check('knocks, signs in, walks in', async () => {
    const h = await asking();
    const context = await profile();
    const page = await visit(context, h.ticket);
    await join(page);
    await saying(page, /^Waiting for the host to let you in\u2026$/);
    await until('the knock at the host', () => knocks(h).length === 1);
    const first = knocks(h)[0];
    assert.match(first, /"web tester"/);
    assert(await page.isVisible('#knock-signin'));
    assert.strictEqual(await text(page, '#knock-signin p'), "Sign in with Discord to skip this wait in your Discord friends' rooms.");
    // Signing in here sends the account to the host with no further press, so it says so here.
    assert(await page.getByText('The host of a room you join sees your Discord account.').filter({ visible: true }).isVisible());
    assert.strictEqual(await page.getByText('The host of a room you join sees your Discord account.').filter({ visible: true }).count(), 1);
    assert.strictEqual(await text(page, '#account'), 'Not signed in with Discord.');
    assert(!(await page.isVisible('#discord-in')), 'one sign-in button on the screen');
    await shot(page, 'signin-knocking.png');

    // Cancelled: the knock stays as it was.
    discord.hold = true;
    const held = await pressSignIn(page, '#knock-signin-button');
    await held.waitForURL(/discord\.com/);
    // The offer shows the sign-in under way, and no button to start a second one.
    assert(!(await page.isVisible('#knock-signin-button')) && !(await page.isVisible('#discord-wait')));
    assert.strictEqual(await text(page, '#knock-wait-text'), 'Waiting for Discord in the other window\u2026');
    assert(await page.isVisible('#knock-wait'));
    await page.click('#knock-cancel');
    await held.close();
    discord.hold = false;
    await sleep(500);
    assert(await page.isVisible('#knock-signin'));
    assert.deepStrictEqual(knocks(h), [first]);

    await signIn(page, FRIEND, '#knock-signin-button');
    // Nothing more is pressed.
    await saying(page, /^You are in the room\.$/);
    const played = await hears(page);
    await until('the host to say a friend walked in', () => walkedIn(h));
    await until('the verified mark at the host', () => roomLine(h).includes('verified ["web tester"]'));
    await until('nobody left waiting', () => knocks(h).at(-1) === 'knocks []');
    assert((await page.evaluate(() => window.statuses)).includes('Signed in. Joining again\u2026'));
    assert.strictEqual(await page.evaluate(() => window.audioContexts), 1, "the first press's AudioContext");
    assert.strictEqual(await text(page, '#host'), 'host is hosting. Signed in with Discord.');
    assert.strictEqual(await text(page, '#account'), 'Signed in as Webby.');
    assert(!(await page.isVisible('#knock-signin')) && !(await page.isVisible('#join')));
    say('  host:', knocks(h).join(' then '), '| played:', JSON.stringify(played));

    // Signed out in the room: the host still counts the pass it checked, and the page says so.
    await page.click('#discord-signout');
    assert.strictEqual(await text(page, '#account'), 'Signed out of Discord. This host shows you as signed in until you leave.');
  });

  await check('signed in, not a friend, waits', async () => {
    const h = await asking();
    const context = await profile();
    const page = await visit(context, h.ticket);
    await signIn(page, STRANGER);
    await join(page);
    await saying(page, /^Waiting for the host/);
    await until('the knock at the host', () => knocks(h).length === 1);
    assert(!(await page.isVisible('#knock-signin')));
    assert.strictEqual(await text(page, '#account'), 'Signed in as Sam.');
    await page.click('#leave');
    await until('the host to drop the knock', () => knocks(h).at(-1) === 'knocks []');
    await context.close();

    // A stranger who signs in from the waiting screen knocks once more, with nothing extra after.
    const late = await visit(await profile(), h.ticket);
    const from = knocks(h).length;
    await join(late);
    await until('the knock', () => knocks(h).length > from);
    const before = knocks(h).at(-1);
    await signIn(late, STRANGER, '#knock-signin-button');
    await until('the new knock', () => /"web tester"/.test(knocks(h).at(-1)) && knocks(h).at(-1) !== before);
    await saying(late, /^Waiting for the host/);
    await sleep(1000);
    assert(!(await late.isVisible('#knock-signin')));
    assert.strictEqual(await text(late, '#account'), 'Signed in as Sam.');
    assert.strictEqual(knocks(h).filter((l) => l !== 'knocks []').length, 3, knocks(h).join(' then '));
    assert(!walkedIn(h));
  });

  await check('cannot sign in', async () => {
    for (const [missing, take] of [
      // about:blank, where the script runs too, has no SubtleCrypto.
      ['Ed25519 in Web Crypto', () => { if (window.SubtleCrypto) SubtleCrypto.prototype.importKey = async () => { throw new DOMException('Unrecognized name.', 'NotSupportedError'); }; }],
      ['BroadcastChannel', () => { delete window.BroadcastChannel; }],
    ]) {
      const context = await profile();
      await context.addInitScript(take);
      const page = await context.newPage();
      await page.goto(`${PARTY}/join/?signin#mosh2${'a'.repeat(80)}`);
      await page.waitForSelector('#discord-unable:not([hidden])');
      assert.strictEqual(await text(page, '#discord-unable'), `Update your browser to sign in with Discord. This one lacks ${missing}.`);
      assert(!(await page.isVisible('#discord')));
      assert(await page.isEnabled('#listen') && await page.isVisible('#listen'));
      await context.close();
    }
  });

  await finish();
})();

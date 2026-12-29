// The invite page's friends list, end to end, on the rig of signin-e2e.cjs: the built page, the
// pass service and its directory in workerd, a local relay, and `mosh` peers as the friends.
// Discord is stood in for, and no production key is used.
//
// It takes signin-e2e.cjs's environment, with SITE's listener built and MOSH built with
// signin-mosh.patch applied:
//
//   node friends-e2e.cjs [check ...]
//
// SHOTS=<folder> saves web-friends.png, the signed-in page with a friend's room and Listen.
const assert = require('node:assert');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { say, sleep, until, mosh } = require('./page-e2e.cjs');
const { rig, discord, heard, issue, LOCAL } = require('./signin-e2e.cjs');

const { SHOTS, RELAY = 'https://localhost:3443/' } = process.env;
const PKCS8 = Buffer.from('302e020100300506032b657004220420', 'hex');

/** The public half of a device's 32-byte `seed`, and its signature over `message`. */
function device(seed) {
  const key = crypto.createPrivateKey({ key: Buffer.concat([PKCS8, seed]), format: 'der', type: 'pkcs8' });
  const pub = crypto.createPublicKey(key).export({ format: 'der', type: 'spki' }).subarray(-32);
  return { pub: pub.toString('hex'), sign: (message) => crypto.sign(null, message, key).toString('hex') };
}

/** A Discord account of one check: the directory counts check-ins by account. */
let accounts = 0;
const account = (name) => ({ id: String(710000000000000000n + BigInt(++accounts)), username: name.toLowerCase(), global_name: name, avatar: null });
/** Discord friendship is mutual. */
function befriend(one, ...others) {
  for (const other of others) {
    for (const [a, b] of [[one, other], [other, one]]) discord.friends.set(a.id, [...(discord.friends.get(a.id) ?? []), b]);
  }
}

(async () => {
  const r = await rig();
  const { mf, serviceKey, profile, signIn, stored, storage, shot, hears, check, finish, consoleLines } = r;

  /** Checks `seed`'s device in for `user`, as the app does, and gives the directory's answer. */
  async function checkIn(seed, user) {
    const token = issue(user, 'identify relationships.read');
    const { pub, sign } = device(seed);
    const timestamp = Date.now();
    const at = Buffer.alloc(8);
    at.writeBigUInt64BE(BigInt(timestamp));
    const message = Buffer.concat([Buffer.from('audiomosh-directory-v1'), Buffer.from(pub, 'hex'), at, crypto.createHash('sha256').update(token).digest()]);
    const body = JSON.stringify({ token, device_key: pub, timestamp_ms: timestamp, signature: sign(message) });
    const answer = await mf.dispatchFetch('https://api.audiomosh.party/v1/directory', { method: 'POST', headers: { 'content-type': 'application/json' }, body });
    assert.strictEqual(answer.status, 200, await answer.clone().text());
    return answer.json();
  }
  const identityOf = (peer) => fs.readFileSync(path.join(peer.home, 'audiomosh/identity.key'));
  const peer = (args, user, friend, env = {}) => mosh([...args, '--pass-service', serviceKey, '--discord', user.id, '--friend', friend.id], '', { env });

  /** `mosh host` as `user`, who lists `friend`, checked in to the directory. */
  async function hosting(user, friend, env) {
    const h = peer(['host', '--name', user.global_name, '--output', 'none', '--publish', 'tone:440'], user, friend, env);
    await until('a ticket', () => h.ticket);
    await checkIn(identityOf(h), user);
    return h;
  }
  /** `mosh friends`: AudioMosh open in no room. */
  async function sitting(user, friend) {
    const p = peer(['friends'], user, friend);
    await until('the lobby', () => p.log().some((l) => l.text.startsWith('friend-link: ')));
    await checkIn(identityOf(p), user);
    return p;
  }

  /** The page with no invite, as `user` signs in on it. */
  async function open(context) {
    const page = await context.newPage();
    await page.goto(`${LOCAL}/join/?relay=${RELAY}`);
    await page.waitForSelector('#discord:not([hidden])');
    return page;
  }
  const rows = (page) => page.$$eval('#friends-list li', (items) => items.map((li) => [...li.children].map((c) => c.textContent)));
  const note = (page) => page.$eval('#friends-note', (e) => (e.hidden ? '' : e.textContent));
  const listen = (page) => page.locator('#friends-list button', { hasText: 'Listen' });
  const pageKey = async (page) => device(Buffer.from(await page.evaluate(() => localStorage.getItem('audiomosh.web.identity')), 'hex')).pub;
  const posts = (from, pathname) => heard.slice(from).filter((q) => q.host === 'api.audiomosh.party' && q.method === 'POST' && q.path === pathname);
  const decoded = (page) => page.evaluate(() => window.moshListen.decoded);

  /** Audio keeps arriving through `ms`, with no gap of half a second. */
  async function keepsPlaying(page, ms) {
    const end = Date.now() + ms;
    let before = await decoded(page);
    while (Date.now() < end) {
      await sleep(500);
      const now = await decoded(page);
      // 50 frames a second; a connection cut off gets none.
      assert(now - before >= 10, `only ${now - before} frames in half a second`);
      before = now;
    }
  }

  await check('walks in with no invite', async () => {
    const [webby, ada, lou, gone] = [account('Webby'), account('Ada'), account('Lou'), account('Gus')];
    befriend(webby, ada, lou, gone);
    const h = await hosting(ada, webby);
    await sitting(lou, webby);
    // Listed, and not there: a browser closed, a computer off.
    await checkIn(crypto.randomBytes(32), gone);
    await sleep(1000);

    const context = await profile();
    const page = await open(context);
    assert.strictEqual(await page.textContent('#discord-in'), "Sign in with Discord to see friends' rooms");
    assert.match(await page.textContent('#discord-shares'), /^AudioMosh sees your Discord account, name, picture and friends list\./);
    assert(await page.isVisible('#discord-shares') && await page.isVisible('#list') && !(await page.isVisible('#friends')));
    assert(!(await page.isVisible('#listen')) && !(await page.isVisible('#discord-lead')));
    await shot(page, 'friends-signed-out.png');

    await signIn(page, webby);
    assert.strictEqual(discord.authorizations.at(-1).query.get('scope'), 'identify relationships.read');
    await until('the room and the open friend', async () => (await rows(page)).length === 2);
    assert.deepStrictEqual(await rows(page), [["Ada's room", '1 of 16', 'Listen'], ['Lou', 'Has AudioMosh open']]);
    // The silent device has the whole wait, and then the round is over.
    await until('the round to end', async () => (await note(page)) === '' && await page.locator('#look-again').isDisabled());
    await sleep(4500);
    assert.strictEqual((await rows(page)).length, 2);
    await shot(page, 'web-friends.png');
    const record = JSON.parse(await page.evaluate(() => localStorage.getItem('audiomosh.web.friends')));
    assert.deepStrictEqual(record.friends.map((f) => f.name).sort(), ['Ada', 'Gus', 'Lou']);
    const kept = await storage(page);
    for (const token of discord.tokens.keys()) assert(!kept.includes(token), 'a token in storage');

    await listen(page).click();
    await until('the room', async () => (await page.textContent('#status')) === 'You are in the room.');
    await hears(page);
    assert.strictEqual(await page.textContent('#account'), 'Signed in as Webby.');
    assert.strictEqual(await page.textContent('#host'), 'Ada is hosting. Signed in with Discord.');
    await until('the host to say a friend walked in', () => h.log().some((l) => l.text.startsWith('a friend walked in')));
    assert(h.log().some((l) => l.text.includes('verified ["Webby"]')), 'the verified mark at the host');
    assert(!(await page.evaluate(() => window.statuses)).some((s) => s.includes('Waiting for the host')), 'no knock');
    assert(await page.isVisible('#friends'), 'the list stays');
    say('  walked in:', h.log().filter((l) => l.text.startsWith('host ')).at(-1).text);

    // The page asks again while it listens, on the same connection to the relay.
    await until('Look again', () => page.locator('#look-again').isEnabled(), 30000);
    const asking = keepsPlaying(page, 6000);
    await page.click('#look-again');
    await asking;
    await until('the new headcount', async () => (await rows(page))[0][1] === '2 of 16');
    say('  asked again while listening: the sound went on, and the list reads', JSON.stringify(await rows(page)));

    // Another tab of this browser does not ask, and does not cut the room off.
    const from = posts(0, '/v1/directory').length;
    const second = await context.newPage();
    await second.goto(`${LOCAL}/join/?relay=${RELAY}`);
    const other = keepsPlaying(page, 5000);
    await until('the other tab to say why', async () => (await note(second)) === 'You are listening in another tab. Press Look again once you leave that room.');
    await other;
    assert.strictEqual(posts(0, '/v1/directory').length, from, 'a reload files nothing');
    await page.click('#leave');
    await until('the page to leave', async () => (await page.textContent('#status')) === 'You left the room.');
    await second.click('#look-again');
    await until('the room in the other tab', async () => (await listen(second).count()) === 1);
    say('  another tab waited, then listed:', JSON.stringify(await rows(second)));
    assert(!(await page.evaluate(() => window.statuses)).some((s) => s.includes('Looking for the room')), 'the room was never lost');
  });

  await check('walk-in off shows no Listen', async () => {
    const [webby, ada, bo] = [account('Webby'), account('Ada'), account('Bo')];
    befriend(webby, ada, bo);
    await hosting(ada, webby, { MOSH_E2E_NO_WALKIN: '1' });
    // This one says friends walk in, and its gate takes none: the ask is older than its word.
    const shut = await hosting(bo, webby, { MOSH_E2E_DOOR_SHUT: '1' });
    await sleep(1000);
    const page = await open(await profile());
    await signIn(page, webby);
    await until('both rooms', async () => (await rows(page)).length === 2);
    const [first, second] = await rows(page);
    assert.deepStrictEqual(first, ["Ada's room", '1 of 16', 'Ask for an invite link to join.']);
    assert.deepStrictEqual(second, ["Bo's room", '1 of 16', 'Listen']);
    assert.strictEqual(await listen(page).count(), 1);
    await listen(page).click();
    await until('the refusal', async () => (await page.textContent('#status')) === 'This room is not letting friends walk in.');
    assert(!(await page.isVisible('#join')) && !(await page.isVisible('#leave')));
    assert(!shut.log().some((l) => l.text.startsWith('a friend walked in')));
    say('  walk-in off:', JSON.stringify(first), '| a shut door:', await page.textContent('#status'));
  });

  await check('Discord withholds the friends list', async () => {
    const webby = account('Webby');
    const from = heard.length;
    discord.withhold = true;
    const page = await open(await profile());
    await signIn(page, webby);
    assert(await page.isVisible('#see-friends') && await page.isVisible('#see-shares'));
    assert(!(await page.isVisible('#look-again')) && !(await page.isVisible('#find-friends')));
    assert.strictEqual(JSON.parse(await stored(page)).friends_scope, false);
    await sleep(500);
    assert.deepStrictEqual(posts(from, '/v1/directory'), [], 'nothing is filed');
    assert(!heard.slice(from).some((q) => q.path === '/api/v10/users/@me/relationships'), 'no list is read');

    // And a Discord that refuses the whole request: the second press goes without the list.
    discord.withhold = false;
    discord.refuseScope = true;
    const refused = await open(await profile());
    discord.user = webby;
    await r.pressSignIn(refused);
    await until('the sentence', async () => (await refused.textContent('#discord-failure')) === 'Discord did not share your friends list. Sign in again to go on without it.');
    assert(await refused.isVisible('#discord-in'));
    await signIn(refused, webby);
    assert.strictEqual(discord.authorizations.at(-1).query.get('scope'), 'identify');
    assert(!(await refused.isVisible('#see-friends')) && !(await refused.isVisible('#find-friends')));
    assert.strictEqual(await note(refused), 'Discord did not share your friends list. Sign in again to go on without it.');
    say('  signed in without the list, both ways');

    // Asked again once Discord gives it.
    discord.refuseScope = false;
    await signIn(page, webby, '#see-friends');
    await until('the list', async () => (await note(page)) === 'None of your Discord friends is signed in to AudioMosh yet.');
  });

  await check('sign out takes the browser out of the directory', async () => {
    const [webby, ada] = [account('Webby'), account('Ada')];
    befriend(webby, ada);
    const adas = crypto.randomBytes(32);
    await checkIn(adas, ada);
    const page = await open(await profile());
    await signIn(page, webby);
    await until('the check-in', () => page.evaluate(() => localStorage.getItem('audiomosh.web.friends')));
    const key = await pageKey(page);
    const listed = async () => (await checkIn(adas, ada)).friends.find((f) => f.id === webby.id)?.devices ?? [];
    assert.deepStrictEqual(await listed(), [key], "the Worker lists the page's key");
    const from = heard.length;
    await page.click('#discord-signout');
    assert(await page.isVisible('#discord-in') && !(await page.isVisible('#friends')));
    assert.strictEqual(await stored(page), null);
    assert.strictEqual(await page.evaluate(() => localStorage.getItem('audiomosh.web.friends')), null);
    assert.strictEqual(await pageKey(page), key, 'the key stays');
    await until('the removal', () => posts(from, '/v1/directory/remove').some((q) => q.status === 200));
    assert(!posts(from, '/v1/directory/remove')[0].body.includes('token'), 'no token is left to send');
    assert.deepStrictEqual(await listed(), [], 'the Worker no longer lists it');
    say('  the directory listed the page, and after Sign out it does not');
  });

  // Nothing the page printed holds a Discord id, a device key or a pass.
  const spoken = consoleLines.filter((l) => /71\d{16}|[0-9a-f]{64}/.test(l));
  assert.deepStrictEqual(spoken, []);
  await finish();
})();

const { chromium } = require('playwright');
const assert = require('assert');
// Drives the prototype the way a member would and asserts what changes: node tools/check.cjs
const FILE = 'file://' + require('path').resolve(__dirname, '../index.html');
const OUT = require('os').tmpdir() + '/';
(async () => {
  const b = await chromium.launch();
  const ctx = await b.newContext({ viewport: { width: 1440, height: 1100 }, deviceScaleFactor: 1 });
  const p = await ctx.newPage();
  const errors = [], reqs = [];
  p.on('pageerror', (e) => errors.push(String(e))); p.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
  p.on('request', (r) => reqs.push(r.url()));
  await p.goto(FILE + '?motion=reduce'); await p.evaluate(() => localStorage.clear()); await p.reload(); await p.waitForTimeout(300);
  const heading = () => p.textContent('#picker-h');
  const bytes = () => p.textContent('[data-testid="bytes"]');
  const log = [];

  // Picker A: the wheel, by keyboard.
  await p.check('input[name="variant"][value="wheel"]', { force: true });
  const before = await heading();
  await p.focus('[data-k="wheel"]'); await p.keyboard.press('ArrowRight'); await p.keyboard.press('ArrowRight');
  const after = await heading();
  assert.notStrictEqual(before, after); assert.strictEqual(await p.evaluate(() => document.activeElement.dataset.k), 'wheel');
  log.push(`wheel: ${before} -> ${after}, focus stays on the wheel`);
  await p.click('[data-k="tone-6"]'); log.push(`wheel tone 7: ${await heading()}`);
  // Picker C: the chart, by click then arrow keys.
  await p.check('input[name="variant"][value="chart"]', { force: true });
  await p.click('label[title^="Rose, bright"]'); const c1 = await heading();
  await p.keyboard.press('ArrowRight'); const c2 = await heading();
  log.push(`chart: click ${c1}, ArrowRight ${c2}, focus ${await p.evaluate(() => document.activeElement.dataset.k)}`);
  // Picker B: the sliders.
  await p.check('input[name="variant"][value="sliders"]', { force: true });
  await p.focus('[data-k="hue"]'); for (let i = 0; i < 4; i++) await p.keyboard.press('ArrowLeft');
  await p.waitForTimeout(250);
  log.push(`sliders: hue x4 left -> ${await heading()}, valuetext ${await p.getAttribute('[data-k="hue"]', 'aria-valuetext')}`);

  // Locks: keep the head and its skin, randomize 6 times.
  const look = () => p.evaluate(() => JSON.stringify(state.look));
  await p.click('[data-k="lock"]');
  assert.strictEqual(await p.getAttribute('[data-k="lock"]', 'aria-pressed'), 'true');
  const L0 = JSON.parse(await look()); let changed = new Set();
  for (let i = 0; i < 6; i++) { await p.click('[data-act="random"]'); const L = JSON.parse(await look());
    assert.strictEqual(L.alien.head, L0.alien.head); assert.strictEqual(L.alien.skin, L0.alien.skin);
    for (const k of Object.keys(L.alien)) if (L.alien[k] !== L0.alien[k]) changed.add(k); }
  log.push(`locks: head ${L0.alien.head} and skin kept over 6 randomizes; changed: ${[...changed].join(', ')}`);
  await p.click('[data-act="unlock"]');

  // Saved looks.
  const names = () => p.$$eval('.slots .slot', (s) => s.map((x) => x.getAttribute('aria-label')));
  log.push(`slots: ${JSON.stringify(await names())}`);
  await p.click('[data-k="slot-2"]'); log.push(`save into 3: ${JSON.stringify((await names())[2])}`);
  await p.click('[data-k="slot-1"]'); const worn = JSON.parse(await look());
  assert.strictEqual(worn.alien.head, 'heart'); log.push(`wear 2: ${JSON.stringify((await names())[1])}; said "${await p.textContent('#mk-said')}"`);
  await p.click('[data-k="more-0"]'); assert.strictEqual(await p.getAttribute('[data-k="more-0"]', 'aria-expanded'), 'true');
  log.push(`menu focus: ${await p.evaluate(() => document.activeElement.textContent)}`);
  await p.click('[data-k="mi-replace"]');
  await (await p.$('#mk-top')).screenshot({ path: OUT + 'slot-confirm.png' });
  log.push(`confirm focus: ${await p.evaluate(() => document.activeElement.textContent)}`);
  await p.keyboard.press('Escape'); log.push(`Escape returns focus to: ${await p.evaluate(() => document.activeElement.getAttribute('aria-label'))}`);
  await p.click('[data-k="more-2"]'); await p.click('[data-k="mi-rename"]'); await p.fill('#rename-in', 'Disco'); await p.keyboard.press('Enter');
  log.push(`rename 3: ${JSON.stringify((await names())[2])}`);
  // A name with quotes and markup stays text: in the slot, its label, the rename box and the room menu.
  const nasty = 'Disco "Max" <i>x';
  await p.click('[data-k="more-2"]'); await p.click('[data-k="mi-rename"]'); await p.fill('#rename-in', nasty); await p.keyboard.press('Enter');
  assert.strictEqual(await p.textContent('[data-k="slot-2"] .nm'), nasty);
  assert.strictEqual(await p.getAttribute('[data-k="slot-2"]', 'aria-label'), `Wear saved look 3, ${nasty}, wearing now`);
  await p.click('[data-k="more-2"]'); await p.click('[data-k="mi-rename"]');
  assert.strictEqual(await p.inputValue('#rename-in'), nasty); await p.keyboard.press('Escape');
  await p.click('[data-act="quick"]');
  assert.strictEqual(await p.textContent('.quick button[data-k="quick-2"] span:last-child'), nasty);
  assert.strictEqual(await p.$$eval('#members i, #mk-top i', (els) => els.length), 0);
  await p.click('[data-act="quick"]');
  log.push(`markup in a name stays text: ${JSON.stringify(nasty)} in the slot, its label, the rename box and the room menu`);
  await p.click('[data-k="more-2"]'); await p.click('[data-k="mi-rename"]'); await p.fill('#rename-in', 'Disco'); await p.keyboard.press('Enter');
  await p.click('[data-k="more-2"]'); await p.click('[data-k="mi-delete"]'); await p.click('[data-k="delete-yes"]');
  log.push(`delete 3: ${JSON.stringify((await names())[2])}, focus ${await p.evaluate(() => document.activeElement.getAttribute('aria-label'))}`);
  await p.reload(); await p.waitForTimeout(200); log.push(`after reload: ${JSON.stringify(await names())}`);

  // The room's quick switch.
  await p.click('[data-act="quick"]'); await p.waitForTimeout(100);
  await (await p.$('.room')).screenshot({ path: OUT + 'room-quick.png' });
  await p.focus('.quick button[aria-label^="Wear saved look 2"]'); await p.keyboard.press('Enter');
  const roomFocus = await p.evaluate(() => document.activeElement.dataset.k);
  assert.strictEqual(roomFocus, 'looks-btn');
  log.push(`room switch: wearing ${JSON.parse(await look()).alien.head} head, list ${await p.$$eval('.quick', (q) => q.length)} popovers open, focus ${roomFocus}`);
  await p.keyboard.press('Enter'); await p.keyboard.press('Shift+Tab'); await p.keyboard.press('Enter');
  log.push(`Looks menu opened and closed by keyboard, focus ${await p.evaluate(() => document.activeElement.dataset.k)}`);
  assert.strictEqual(await p.evaluate(() => document.activeElement.dataset.k), 'looks-btn');

  // Tabs by keyboard: Alien -> Saucer with ArrowRight, parts with End.
  await p.focus('#tab-alien'); await p.keyboard.press('ArrowRight');
  log.push(`tab: ${await p.evaluate(() => document.activeElement.id)} selected=${await p.getAttribute('#tab-saucer', 'aria-selected')}`);
  await p.focus('[data-k="part-hull"]'); await p.keyboard.press('End');
  log.push(`parts End: ${await p.evaluate(() => document.activeElement.dataset.k)}`);

  // Reduced motion stills the lights; full motion runs them.
  log.push(`reduced: light animation ${await p.$eval('.light', (e) => getComputedStyle(e).animationName)}`);
  await p.check('input[name="motion"][value="full"]', { force: true });
  log.push(`full: light animation ${await p.$eval('.light', (e) => getComputedStyle(e).animationName)}`);
  log.push(`bytes: ${await bytes()}`);
  // Unknown test bar values in the URL keep the defaults, and the page still draws.
  const bad = await ctx.newPage(); const badErrors = [];
  bad.on('pageerror', (e) => badErrors.push(String(e)));
  await bad.goto(FILE + '?variant=nope&theme=x&motion=y&size=99&side=z&part=q'); await bad.waitForTimeout(200);
  const drawn = await bad.evaluate(() => ({ variant: state.variant, theme: state.theme, size: state.size, side: state.side, tiles: document.querySelectorAll('#mk-tiles .tile').length, crafts: document.querySelectorAll('.craft').length }));
  assert.deepStrictEqual(badErrors, []); assert.strictEqual(drawn.variant, 'sliders'); assert.ok(drawn.tiles > 0 && drawn.crafts > 0);
  log.push(`bad URL values: ${JSON.stringify(drawn)}`);
  // Saucer tiles: the ship, its glow and its feet stay above the label, for every hull.
  await bad.goto(FILE + '?side=saucer&part=hull'); await bad.waitForTimeout(200);
  const overlap = await bad.evaluate(() => Math.max(...[...document.querySelectorAll('#mk-tiles .tile')].map((t) => {
    const cap = t.querySelector('.cap').getBoundingClientRect().top;
    return Math.max(...[...t.querySelectorAll('.pic svg *')].filter((e) => e instanceof SVGGraphicsElement && !e.closest('defs') && !['g', 'svg'].includes(e.tagName)).map((e) => e.getBoundingClientRect().bottom - cap));
  })));
  assert.ok(overlap <= 0, `hull tile art reaches ${overlap} px into the label`);
  log.push(`hull tiles: lowest art ends ${(-overlap).toFixed(1)} px above the label`);
  console.log(log.join('\n'));
  console.log('errors', errors, 'outside requests', reqs.filter((u) => !u.startsWith('file:')).length);
  if (errors.length || reqs.some((u) => !u.startsWith('file:'))) process.exitCode = 1;
  await b.close();
})().catch((e) => { console.error('FAIL', e.message); process.exit(1); });

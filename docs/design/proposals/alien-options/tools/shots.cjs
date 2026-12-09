// Retakes the proposal's pictures: node shots.cjs <out dir>. Reduced motion, so every still is the same.
const { chromium } = require('playwright');
const FILE = 'file://' + require('path').resolve(__dirname, '../index.html');
const OUT = process.argv[2];
(async () => {
  const b = await chromium.launch();
  const ctx = await b.newContext({ viewport: { width: 1440, height: 1200 }, deviceScaleFactor: 2 });
  const p = await ctx.newPage();
  const go = async (q) => { await p.goto(FILE + '?motion=reduce&' + q); await p.waitForTimeout(250); };
  const shot = async (sel, name) => (await p.$(sel)).screenshot({ path: `${OUT}/${name}.png` });
  await go(''); await p.evaluate(() => localStorage.clear());
  for (const theme of ['dark', 'light']) {
    await go(`theme=${theme}`);
    await shot('.settings', `maker-${theme}`);
    await shot('.room', `room-${theme}`);
  }
  await go('size=16'); await shot('.room', 'room-16');
  await go('size=8&theme=light'); await shot('.room', 'room-8-light');
  for (const v of ['wheel', 'sliders', 'chart']) { await go(`variant=${v}`); await shot('#mk-picker', `picker-${v}`); }
  await go('side=saucer&part=trail'); await shot('.settings', 'saucer-maker');
  for (const side of ['alien', 'saucer']) {
    await go(`side=${side}`);
    const keys = await p.$$eval('#mk-parts [data-key]', (x) => x.map((e) => e.dataset.key));
    for (const k of keys) { await p.click(`#mk-parts [data-key="${k}"]`); await p.waitForTimeout(60); await shot('#mk-tiles', `tiles-${side}-${k}`); }
  }
  await go(''); await shot('#wall', 'wall'); await shot('#counts', 'counts'); await shot('#checks', 'checks'); await shot('#travel', 'travel');
  await p.click('[data-k="more-1"]'); await p.click('[data-k="mi-replace"]');
  { const a = await (await p.$('#mk-top')).boundingBox(), m = await (await p.$('.slot-menu')).boundingBox();
    await p.screenshot({ path: `${OUT}/slots-confirm.png`, clip: { x: a.x, y: a.y, width: a.width, height: Math.max(a.y + a.height, m.y + m.height + 8) - a.y } }); }
  await go(''); await p.click('[data-act="quick"]'); await shot('.room', 'room-quick');
  await b.close();
})();

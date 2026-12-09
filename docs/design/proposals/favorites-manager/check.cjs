const { chromium } = require('playwright');
const assert = (c, m) => { if (!c) { console.log('FAIL', m); process.exitCode = 1; } else console.log('ok  ', m); };
(async () => {
  const b = await chromium.launch(); const p = await b.newPage({ viewport: { width: 1440, height: 860 } });
  const errs = []; p.on('pageerror', e => errs.push(String(e)));
  const reqs = []; p.on('request', r => { if (!/^(file|data):/.test(r.url())) reqs.push(r.url()); });
  const url = 'file://' + require('node:path').join(__dirname, 'index.html');
  await p.goto(url + '#'); await p.evaluate(() => window.proto.ready);
  const S = () => p.evaluate(() => ({ n: proto.S.favs.length, shown: proto.S.shown.length, sel: proto.S.selected.size, active: proto.S.active, q: proto.S.query, open: proto.S.open, focus: document.activeElement?.id || document.activeElement?.className }));
  assert((await p.evaluate(() => document.querySelectorAll('.app svg use').length)) > 0, 'page draws');
  const n0 = (await S()).n; assert(n0 === 499, `seeded ${n0} favorites (500 with Night Pool)`);
  await p.click('#stage-heart'); assert((await S()).n === 500, 'heart adds Night Pool');
  assert((await p.evaluate(() => proto.S.favs[0].title)) === 'Night Pool', 'Night Pool is newest');
  await p.click('#open-stage'); let s = await S();
  assert(s.open && s.focus === 'fm-q', 'opening focuses the search');
  assert(s.active === 0, 'the first row is active, for Enter');
  assert((await p.locator('.fm .row').count()) < 40, `only visible rows drawn (${await p.locator('.fm .row').count()})`);
  await p.keyboard.type('senor'); s = await S();
  const titles = await p.evaluate(() => proto.S.shown.map(f => f.title + ' / ' + f.artist));
  assert(s.shown > 0 && titles.every(t => /señor/i.test(t)), `"senor" finds Señor in every hit (${s.shown})`);
  assert((await p.locator('.fm mark').first().textContent()) === 'Señor', 'the match is marked on the accented text');
  await p.keyboard.press('Escape'); s = await S(); assert(s.q === '' && s.open, 'Esc clears the search first');
  await p.keyboard.press('ArrowDown'); s = await S(); assert(s.focus.includes('list'), 'Down moves into the list');
  await p.keyboard.press('ArrowDown'); await p.keyboard.press('Space'); await p.keyboard.press('Shift+ArrowDown'); await p.keyboard.press('Shift+ArrowDown');
  s = await S(); assert(s.sel === 3, `Space and Shift+Down select 3 (${s.sel})`);
  await p.keyboard.press('Delete'); s = await S(); assert(s.n === 497 && s.sel === 0, 'Delete removes the 3');
  assert(await p.locator('.fm .toast [data-undo]').isVisible(), 'the toast offers Undo');
  await p.keyboard.press('Control+z'); s = await S(); assert(s.n === 500, 'Ctrl+Z restores them');
  assert(s.sel === 3, 'the restored songs come back selected');
  await p.keyboard.press('Escape'); s = await S(); assert(s.sel === 0 && s.open, 'Esc clears the selection next');
  await p.keyboard.press('g'); s = await S(); assert(s.focus === 'fm-q' && s.q === 'g', 'typing in the list searches');
  await p.keyboard.press('Escape'); await p.keyboard.press('Escape'); s = await S();
  assert(!s.open && s.focus === 'open-stage', 'Esc closes and focus returns to the button ' + JSON.stringify(s));
  // Tab stays in the dialog.
  await p.click('#open-stage');
  for (let k = 0; k < 12; k++) await p.keyboard.press('Tab');
  assert(await p.evaluate(() => !!document.activeElement.closest('.fm')), 'Tab stays in the dialog');
  // End reaches the last song through the window.
  await p.focus('#fm-list'); await p.keyboard.press('End'); s = await S();
  assert(s.active === 499 && (await p.locator('.fm .row.active').count()) === 1, 'End reaches row 500 and draws it');
  // Grid keys.
  await p.evaluate(() => { location.hash = 'layout=grid&open=1'; }); await p.waitForTimeout(200);
  await p.evaluate(() => { proto.openManager(); }); await p.focus('#fm-list');
  await p.keyboard.press('Home'); await p.keyboard.press('ArrowDown'); s = await S();
  const cols = await p.evaluate(() => proto.S.active); assert(cols === 5, `Down in the grid moves a row of ${cols}`);
  // Reduced motion stops animations.
  await p.evaluate(() => { location.hash = 'motion=reduce&open=1'; }); await p.waitForTimeout(200);
  const dur = await p.evaluate(() => getComputedStyle(document.querySelector('.bars i')).animationDuration);
  assert(parseFloat(dur) < 0.01, `reduced motion: stage bars animation ${dur}`);
  // Lobby: nothing queues.
  await p.evaluate(() => { location.hash = 'room=lobby'; }); await p.waitForTimeout(200);
  await p.evaluate(() => proto.openManager());
  assert((await p.locator('.fm [data-act=queue]').count()) === 0, 'in the lobby no row offers Queue');
  assert(errs.length === 0, 'no page errors ' + errs.join(';'));
  assert(reqs.length === 0, 'no outside requests ' + reqs.join(';'));
  await b.close();
})();

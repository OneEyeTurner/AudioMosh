// Runs index.html in headless Chromium against the built wasm and prints what it measured.
// First: cargo build --release --target wasm32-unknown-unknown. Then: node test/check.cjs
const assert = require('node:assert');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');

const files = {
  '/': [path.join(__dirname, 'index.html'), 'text/html'],
  '/player-worklet.js': [path.join(__dirname, '../../www/player-worklet.js'), 'text/javascript'],
  '/mosh_player.wasm': [path.join(__dirname, '../target/wasm32-unknown-unknown/release/mosh_player.wasm'), 'application/wasm'],
};

(async () => {
  const server = http.createServer((req, res) => {
    const file = files[req.url];
    if (!file) return res.writeHead(404).end();
    res.writeHead(200, { 'content-type': file[1] });
    fs.createReadStream(file[0]).pipe(res);
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const browser = await chromium.launch({ args: ['--mute-audio', '--autoplay-policy=no-user-gesture-required'] });
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error(e));
    page.on('console', (m) => console.error(m.text()));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.run);
    const got = await page.evaluate(() => window.run());
    console.log(JSON.stringify(got, null, 1));
    assert.deepStrictEqual(got.errors, []);
    assert.strictEqual(got.firstSoundMessages, 1);
    assert(Math.abs(got.toneHz - 440) < 2, 'the tone plays');
    for (const { atS, delayMs } of got.clicks.filter((c) => c.atS < 5 || c.atS > 7)) {
      assert(Math.abs(delayMs - 200) <= 40, `delay ${delayMs} ms at ${atS} s`);
    }
    console.log('ok');
  } finally {
    await browser.close();
    server.close();
  }
})();

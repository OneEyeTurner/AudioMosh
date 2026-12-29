// The page's decode path keeps each frame's sequence number through WebCodecs, across a loss and a
// swap. Headless Chromium, no network, no sound: the worklet is a recorder.
//
//   LISTEN=<folder from ../build.sh> node seq-check.cjs
const assert = require('node:assert');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');

const { LISTEN } = process.env;
if (!LISTEN) throw new Error('set LISTEN');
const SENT = [...Array(30).keys()].filter((i) => i !== 7 && i !== 8 && i !== 9);
[SENT[12], SENT[13]] = [SENT[13], SENT[12]];

(async () => {
  const server = http.createServer((req, res) => {
    if (req.url === '/') return res.writeHead(200, { 'content-type': 'text/html' }).end('<!doctype html>');
    fs.readFile(path.join(LISTEN, path.basename(req.url)), (err, body) => {
      if (err) return res.writeHead(404).end();
      res.writeHead(200, { 'content-type': 'text/javascript' }).end(body);
    });
  });
  await new Promise((r) => server.listen(0, 'localhost', r));
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(`http://localhost:${server.address().port}/`);
  const got = await page.evaluate(async (sent) => {
    // listen.js takes the page's key and pass from signin.js as it loads.
    window.moshPage = {};
    const { Visit } = await import('/listen.js');
    const packets = [];
    const encoder = new AudioEncoder({
      output: (chunk) => {
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        packets.push(bytes);
      },
      error: (e) => console.error(e.message),
    });
    encoder.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2 });
    for (let seq = 0; seq < 30; seq++) {
      const tone = new Float32Array(2 * 960).map((_, i) => 0.2 * Math.sin((2 * Math.PI * 440 * (seq * 960 + (i % 960))) / 48000));
      encoder.encode(new AudioData({ format: 'f32-planar', sampleRate: 48000, numberOfChannels: 2, numberOfFrames: 960, timestamp: seq * 20000, data: tone }));
    }
    await encoder.flush();

    const posted = [];
    window.moshListen.marks = {};
    const visit = new Visit({}, () => {});
    visit.node = { port: { postMessage: (m) => posted.push(m) } };
    visit.stage = new Set([1]);
    for (const seq of sent) visit.audio(1, seq, packets[seq]);
    await visit.decoders.get(1).decoder.flush();

    // What the outputs' own timestamps say, fed the same way.
    const stamped = [];
    const plain = new AudioDecoder({
      output: (data) => {
        stamped.push(data.timestamp / 20000);
        data.close();
      },
      error: (e) => console.error(e.message),
    });
    plain.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2 });
    for (const seq of sent) plain.decode(new EncodedAudioChunk({ type: 'key', timestamp: seq * 20000, data: packets[seq] }));
    await plain.flush();
    return { encoded: packets.length, seqs: posted.map((m) => m.seq), samples: posted.map((m) => m.pcm.length), stamped };
  }, SENT);
  await browser.close();
  server.close();
  console.log('sent   ', SENT.join(' '));
  console.log('worklet', got.seqs.join(' '));
  console.log('stamped', got.stamped.join(' '));
  assert(got.encoded >= 30, String(got.encoded));
  assert.deepStrictEqual(got.seqs, SENT);
  assert(got.samples.every((n) => n === 1920), String(got.samples));
  console.log('PASS seqs survive the decoder');
})();

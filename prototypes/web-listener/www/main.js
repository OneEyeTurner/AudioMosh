import init, { join } from './pkg/web_listener.js';

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const RELAY = params.get('relay') ?? '';
const TARGET_FRAMES = Number(params.get('target') ?? 10);
const NAME = (params.get('name') ?? 'web listener').slice(0, 32);
const IDENTITY = 'audiomosh.web.identity';

const spike = (window.spike = {
  t: { load: performance.now() },
  stats: { packets: 0, gaps: 0, reordered: 0, decoded: 0, decodeErrors: 0 },
  player: null,
  error: null,
});

// The fragment never reaches a server.
const invite = location.hash.slice(1);

function status(text) { $('status').textContent = text; }
function mark(name) { if (spike.t[name] === undefined) spike.t[name] = performance.now(); }

function identity() {
  let hex = localStorage.getItem(IDENTITY);
  if (params.has('fresh') || !/^[0-9a-f]{64}$/.test(hex ?? '')) {
    const b = crypto.getRandomValues(new Uint8Array(32));
    hex = Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
    localStorage.setItem(IDENTITY, hex);
  }
  return Uint8Array.from(hex.match(/../g), (h) => parseInt(h, 16));
}

let ctx, node, decoder, listener;
let lastSeq = null;
let lastKey = null;

async function audio() {
  ctx = new AudioContext({ sampleRate: 48000, latencyHint: 'playback' });
  await ctx.audioWorklet.addModule('player-worklet.js');
  node = new AudioWorkletNode(ctx, 'mosh-player', {
    numberOfInputs: 0,
    outputChannelCount: [2],
    processorOptions: { targetFrames: TARGET_FRAMES },
  });
  node.connect(ctx.destination);
  node.port.onmessage = (e) => {
    const m = e.data;
    if (m.firstSound !== undefined) {
      // Context time to page time, at the speaker: getOutputTimestamp pairs the two.
      const ts = ctx.getOutputTimestamp();
      spike.t.firstSound = ts.performanceTime + (m.firstSound - ts.contextTime) * 1000;
      status('Listening.');
    }
    if (m.stats) {
      spike.player = m.stats;
      $('s-buffer').textContent = `${m.stats.bufferedMs} ms`;
      $('s-missing').textContent = m.stats.missing;
      $('s-stalls').textContent = m.stats.stalls;
      $('level').style.width = `${Math.min(100, Math.round(m.peak * 100))}%`;
    }
  };
  await ctx.resume();
  spike.outputLatencyMs = (ctx.baseLatency + (ctx.outputLatency || 0)) * 1000;

  const config = { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 };
  const ok = typeof AudioDecoder !== 'undefined' && (await AudioDecoder.isConfigSupported(config)).supported;
  if (!ok) throw new Error('This browser cannot decode Opus with WebCodecs.');
  decoder = new AudioDecoder({
    output: (data) => {
      const seq = Math.round(data.timestamp / 20000) >>> 0;
      const n = data.numberOfFrames;
      const L = new Float32Array(n);
      const R = new Float32Array(n);
      data.copyTo(L, { planeIndex: 0, format: 'f32-planar' });
      data.copyTo(R, { planeIndex: data.numberOfChannels > 1 ? 1 : 0, format: 'f32-planar' });
      data.close();
      spike.stats.decoded++;
      node.port.postMessage({ seq, L, R }, [L.buffer, R.buffer]);
    },
    error: () => { spike.stats.decodeErrors++; },
  });
  decoder.configure(config);
}

function onFrame(member, source, seq, opus) {
  mark('firstPacket');
  const key = `${member}:${source}`;
  if (key !== lastKey) {
    lastKey = key;
    lastSeq = null;
    node.port.postMessage({ reset: true });
  }
  const s = spike.stats;
  s.packets++;
  if (lastSeq !== null) {
    const d = (seq - lastSeq) | 0;
    if (d > 1) s.gaps += d - 1;
    else if (d <= 0) s.reordered++;
  }
  if (lastSeq === null || ((seq - lastSeq) | 0) > 0) lastSeq = seq;
  decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: seq * 20000, data: opus }));
}

function onEvent(kind, detail) {
  mark(kind);
  if (kind === 'welcome' || kind === 'state') {
    $('stage').hidden = false;
    $('stage').textContent = detail.replace(/^(\d+) members, on stage: /, (_, n) => `${n} in the room. On stage: `);
  }
  if (kind === 'connected') status('Joining the room…');
  if (kind === 'welcome') status('In the room. Filling the buffer…');
  if (kind === 'knocking') status('Waiting for the host to let you in…');
  if (kind === 'closed') status('The room closed.');
}

async function listen() {
  $('listen').disabled = true;
  spike.t.start = performance.now();
  try {
    await audio();
    status('Connecting through the relay…');
    await init();
    mark('wasmReady');
    listener = await join(invite, NAME, identity(), RELAY, onFrame, onEvent);
    $('leave').hidden = false;
    setInterval(() => {
      const relay = listener.home_relay();
      if (relay) $('s-relay').textContent = new URL(relay).host;
      const ms = listener.rtt_ms();
      spike.rttMs = ms;
      $('s-rtt').textContent = Number.isFinite(ms) ? `${Math.round(ms)} ms` : '–';
      $('s-packets').textContent = spike.stats.packets;
    }, 500);
  } catch (e) {
    spike.error = String(e.message ?? e);
    status(spike.error);
  }
}

$('volume').addEventListener('input', (e) => node?.port.postMessage({ gain: e.target.value / 100 }));
$('leave').addEventListener('click', () => { listener?.leave(); status('You left the room.'); $('leave').hidden = true; });
$('listen').addEventListener('click', listen);

if (!invite.toLowerCase().startsWith('mosh2')) {
  status('This page has no invite in it. Open the invite link again.');
} else {
  status('Press Listen to join the room.');
  $('listen').disabled = false;
  if (params.has('autostart')) listen();
}

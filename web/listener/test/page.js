// Calls the listener's API and records every event and audio callback, with its time, for
// e2e.cjs to read. Plays nothing: decoded samples are only measured.
import init, { Listener } from '../pkg/mosh_listener.js';

await init();
let listener = null;
let events = [];
let frames = [];

window.api = {
  defaultRelays: () => Listener.default_relays(),

  async join(ticket, relays, name = 'web') {
    events = [];
    frames = [];
    const onEvent = (e) => events.push({ t: Date.now(), ...e });
    const onAudio = (key, seq, payload) => frames.push({ t: Date.now(), key, seq, payload });
    try {
      listener = await Listener.join(ticket, name, new Uint8Array(0), relays, onEvent, onAudio);
      return { ok: true, keyBytes: listener.key().length };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  },

  setOwnDelay: (ms) => listener.set_own_delay(ms),
  leave: () => listener.leave(),
  events: () => events,

  /** Audio callbacks in [from, to), by stream key. */
  audio(from = 0, to = Infinity) {
    const by = {};
    for (const f of frames) {
      if (f.t < from || f.t >= to) continue;
      const s = (by[f.key] ??= { frames: 0, firstSeq: f.seq, firstT: f.t, gaps: 0, bytes: 0 });
      if (s.lastSeq !== undefined && f.seq !== s.lastSeq + 1) s.gaps++;
      Object.assign(s, { lastSeq: f.seq, lastT: f.t });
      s.frames++;
      s.bytes += f.payload.length;
    }
    return by;
  },

  /** The pitch and level of the last second of one stream, decoded with WebCodecs. */
  async tone(key) {
    const last = frames.filter((f) => f.key === key).slice(-50);
    const samples = [];
    const decoder = new AudioDecoder({
      output: (data) => {
        const plane = new Float32Array(data.numberOfFrames);
        data.copyTo(plane, { planeIndex: 0, format: 'f32-planar' });
        data.close();
        samples.push(...plane);
      },
      error: (e) => console.error(e.message),
    });
    decoder.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2 });
    last.forEach((f, i) =>
      decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: i * 20000, data: f.payload })));
    await decoder.flush();
    // The decoder's first frames ramp up.
    const steady = samples.slice(4800);
    let rising = 0;
    for (let i = 1; i < steady.length; i++) if (steady[i - 1] < 0 && steady[i] >= 0) rising++;
    const peak = steady.reduce((m, x) => Math.max(m, Math.abs(x)), 0);
    return { hz: Math.round((rising * 48000) / steady.length), peak: Number(peak.toFixed(3)) };
  },
};
window.ready = true;

// Playout for one stream: decoded 20 ms frames in, 128-sample blocks out, on the audio thread.
// A frame plays in the slot its seq names. The buffer fills to `target` frames before it plays,
// as the native receiver's 200 ms target does. A frame missing at its slot plays as silence
// (WebCodecs has no loss concealment). An empty buffer that misses 3 slots in a row stalls and
// fills again. Holding 8 frames over the target drops the oldest, which follows the host's clock.
const FRAME = 960;
const before = (a, b) => ((a - b) | 0) < 0;

class Player extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.target = options.processorOptions.targetFrames;
    this.gain = 0.8;
    this.reset();
    this.stats = { played: 0, missing: 0, late: 0, stalls: 0, skipped: 0 };
    this.firstSound = null;
    this.peak = 0;
    this.lastReport = 0;
    this.port.onmessage = (e) => {
      const m = e.data;
      if (m.gain !== undefined) this.gain = m.gain;
      if (m.reset) this.reset();
      if (m.seq === undefined) return;
      if (this.next !== null && before(m.seq, this.next)) { this.stats.late++; return; }
      this.frames.set(m.seq, m);
    };
  }

  reset() {
    this.frames = new Map();
    this.next = null;
    this.playing = false;
    this.cur = null;
    this.off = 0;
    this.emptyRun = 0;
  }

  oldest() {
    let o = null;
    for (const s of this.frames.keys()) if (o === null || before(s, o)) o = s;
    return o;
  }

  take() {
    const o = this.oldest();
    // A seq far ahead of the slot is a new stream or a long gap: play from it.
    if (o !== null && !this.frames.has(this.next) && ((o - this.next) | 0) > this.target) this.next = o;
    while (this.frames.size > this.target + 8) {
      const first = this.oldest();
      if (before(this.next, first)) this.next = first;
      this.frames.delete(this.next);
      this.next = (this.next + 1) >>> 0;
      this.stats.skipped++;
    }
    const f = this.frames.get(this.next);
    this.frames.delete(this.next);
    this.next = (this.next + 1) >>> 0;
    if (f) { this.emptyRun = 0; this.stats.played++; return f; }
    this.stats.missing++;
    if (this.frames.size === 0 && ++this.emptyRun >= 3) {
      this.stats.stalls++;
      this.playing = false;
      this.next = null;
      return null;
    }
    return { L: null, R: null };
  }

  process(_inputs, outputs) {
    const [L, R] = outputs[0];
    if (!this.playing && this.frames.size >= this.target) {
      this.playing = true;
      if (this.next === null) this.next = this.oldest();
    }
    for (let i = 0; i < L.length; i++) {
      if (this.playing && this.cur === null) { this.cur = this.take(); this.off = 0; }
      if (!this.playing || this.cur === null) { L[i] = 0; R[i] = 0; continue; }
      const l = this.cur.L ? this.cur.L[this.off] * this.gain : 0;
      const r = this.cur.R ? this.cur.R[this.off] * this.gain : 0;
      L[i] = l; R[i] = r;
      const a = Math.max(Math.abs(l), Math.abs(r));
      if (a > this.peak) this.peak = a;
      if (this.firstSound === null && a > 0.01) {
        this.firstSound = currentTime + i / sampleRate;
        this.port.postMessage({ firstSound: this.firstSound });
      }
      if (++this.off === FRAME) this.cur = null;
    }
    if (currentTime - this.lastReport >= 0.1) {
      this.lastReport = currentTime;
      this.port.postMessage({
        stats: { ...this.stats, bufferedMs: this.frames.size * 20, playing: this.playing },
        peak: this.peak,
      });
      this.peak = 0;
    }
    return true;
  }
}

registerProcessor('mosh-player', Player);

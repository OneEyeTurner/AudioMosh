// The `mosh-player` processor: a shell over the wasm player in `web/player`.

const RATE = 48000;
const FRAME_LEN = 1920;
const MAX_STAGE = 4;
const QUANTUM = 128;
const STATS_EVERY_S = 0.25;
const AUDIBLE = 0.01;

class MoshPlayer extends AudioWorkletProcessor {
  constructor() {
    super();
    if (sampleRate !== RATE) throw new Error(`mosh-player needs a ${RATE} Hz AudioContext, not ${sampleRate}`);
    this.wasm = null;
    this.stage = [];
    this.volume = 1;
    this.heard = false;
    this.nextStats = 0;
    this.port.onmessage = (e) => this.receive(e.data);
  }

  receive(m) {
    switch (m.type) {
      case 'init':
        this.init(m.wasm);
        break;
      case 'frame':
        this.push(m);
        break;
      case 'stage':
        this.stage = m.seats;
        this.applyStage();
        break;
      case 'volume':
        this.volume = m.value;
        this.wasm?.player_set_volume(this.player, this.volume);
        break;
      case 'reset':
        this.wasm?.player_reset(this.player);
        break;
    }
  }

  init(bytes) {
    const { exports } = new WebAssembly.Instance(new WebAssembly.Module(bytes), {});
    this.wasm = exports;
    this.player = exports.player_new();
    exports.player_set_volume(this.player, this.volume);
    this.applyStage();
    this.port.postMessage({ type: 'ready' });
  }

  push({ key, seq, pcm }) {
    if (!this.wasm || pcm.length !== FRAME_LEN) return;
    const at = this.wasm.player_frame_ptr(this.player);
    new Float32Array(this.wasm.memory.buffer, at, FRAME_LEN).set(pcm);
    this.wasm.player_push(this.player, key, seq);
  }

  applyStage() {
    if (!this.wasm) return;
    const seats = this.stage.slice(0, MAX_STAGE);
    const at = this.wasm.player_stage_ptr(this.player);
    const pairs = new Uint32Array(this.wasm.memory.buffer, at, 2 * MAX_STAGE);
    seats.forEach(({ key, level }, i) => pairs.set([key, level], 2 * i));
    this.wasm.player_set_stage(this.player, seats.length);
  }

  process(_inputs, outputs) {
    if (!this.wasm) return true;
    const at = this.wasm.player_render(this.player);
    // A push can grow the wasm memory, which detaches every view of the old one.
    if (this.block?.buffer !== this.wasm.memory.buffer || this.block.byteOffset !== at) {
      this.block = new Float32Array(this.wasm.memory.buffer, at, 2 * QUANTUM);
      this.left = this.block.subarray(0, QUANTUM);
      this.right = this.block.subarray(QUANTUM);
    }
    const [left, right] = outputs[0];
    left.set(this.left);
    right?.set(this.right);
    if (!this.heard) this.listen();
    if (currentTime >= this.nextStats) this.report();
    return true;
  }

  listen() {
    const i = this.block.findIndex((s) => Math.abs(s) > AUDIBLE);
    if (i < 0) return;
    this.heard = true;
    const first = this.left.findIndex((l, j) => Math.abs(l) > AUDIBLE || Math.abs(this.right[j]) > AUDIBLE);
    this.port.postMessage({ type: 'firstSound', contextTime: currentTime + first / RATE });
  }

  report() {
    this.nextStats = currentTime + STATS_EVERY_S;
    const at = this.wasm.player_stats(this.player);
    const [bufferedMs, lost, late, stalls, driftMs, peak] = new Float64Array(this.wasm.memory.buffer, at, 6);
    this.port.postMessage({ type: 'stats', bufferedMs, lost, late, stalls, driftMs, peak });
  }
}

registerProcessor('mosh-player', MoshPlayer);

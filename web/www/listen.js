// The invite page's listener. `join.js` imports this when the friend presses "Listen in the
// browser" and hands it the ticket. The ticket stays in memory: it goes to the guest in
// `mosh_listener.js` and nowhere else. The guest joins the room, this decodes each Opus frame with
// WebCodecs, and `player-worklet.js` plays it.

const IDENTITY = 'audiomosh.web.identity';
const NAME = 'audiomosh.web.name';
const OPUS = { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 };
const FRAME_US = 20000;
/** The player's jitter buffer target, `TARGET_FRAMES` in `web/player/src/stream.rs`. */
const BUFFER_MS = 200;
const LOCAL = ['localhost', '127.0.0.1'];

const NO_OPUS = "This browser cannot play the room's audio, because it cannot decode Opus. Use a current Chrome, Edge, Firefox or Safari, or get AudioMosh.";
const NOT_LOADED = 'The listener could not load. Open the invite link again.';
const ENDED = {
  left: 'You left the room.',
  kicked: 'The host removed you from the room.',
  'room-ended': 'The room has ended.',
  'invite-expired': 'This invite has expired, so ask your friend for a new link.',
  'invite-used-up': 'This invite has been used up, so ask your friend for a new link.',
  'invite-unknown': 'The host does not know this invite, so ask your friend for a new link.',
  'not-admitted': 'The host did not let you in.',
  lost: 'The connection to the room was lost.',
  relay: 'This page could not reach the room through the relay.',
};
/** The endings after which the same invite can work again, at once or under another name. */
const AGAIN = ['left', 'lost', 'relay', 'refused', 'not-admitted'];

/** A refusal's own words, which may lack a capital and a full stop. */
const sentence = (text) => `${text.charAt(0).toUpperCase()}${text.slice(1).replace(/\.?$/, '.')}`;

/** What the measurement harness reads. It never holds the ticket, the token or the key. */
const counters = (window.moshListen = {});

function restart() {
  Object.assign(counters, {
    timeOrigin: performance.timeOrigin,
    marks: { start: performance.now() },
    frames: 0,
    gaps: 0,
    decoded: 0,
    decodeErrors: 0,
    player: null,
  });
}

function mark(name) {
  counters.marks[name] ??= performance.now();
}

const $ = (id) => document.getElementById(id);

const say = (text) => {
  $('status').textContent = text;
};

// A browser may refuse storage. Then the name and the identity last as long as the page.
const store = {
  get(key) {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch {
      // Nothing else depends on it.
    }
  },
};

/** The page's 32-byte key, made on the first join and kept, so a reload is the same member. */
function identity() {
  let hex = store.get(IDENTITY);
  if (!/^[0-9a-f]{64}$/.test(hex ?? '')) {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
    store.set(IDENTITY, hex);
  }
  return Uint8Array.from(hex.match(/../g), (h) => parseInt(h, 16));
}

/** The relays the guest may dial. A page served from this machine, for tests, may name one. */
function relays(defaults) {
  const local = LOCAL.includes(location.hostname) && new URLSearchParams(location.search).get('relay');
  return local ? [local] : defaults;
}

async function canDecode() {
  try {
    return (await AudioDecoder.isConfigSupported(OPUS)).supported;
  } catch {
    return false;
  }
}

/** One visit to the room, from the press of Join to `ended`. */
class Visit {
  constructor(context, onEnd) {
    this.context = context;
    this.onEnd = onEnd;
    this.node = null;
    this.listener = null;
    this.over = false;
    /** The stream keys on stage, and a decoder for each that has sent a frame. */
    this.stage = new Set();
    this.decoders = new Map();
    this.lastSeq = new Map();
  }

  async join(ticket, name) {
    const [{ default: init, Listener }] = await Promise.all([import('./mosh_listener.js'), this.startPlayer()]);
    await init();
    let listener;
    try {
      listener = await Listener.join(
        ticket,
        name,
        identity(),
        relays(Listener.default_relays()),
        (event) => this.event(event),
        (key, seq, payload) => this.audio(key, seq, payload),
      );
    } catch {
      // The guest said why with `ended` first.
      return;
    }
    this.listener = listener;
    this.sayDelay();
    $('leave').hidden = false;
  }

  async startPlayer() {
    await this.context.audioWorklet.addModule(new URL('player-worklet.js', import.meta.url));
    const response = await fetch(new URL('mosh_player.wasm', import.meta.url));
    if (!response.ok) throw new Error(`the player: HTTP ${response.status}`);
    const wasm = await response.arrayBuffer();
    this.node = new AudioWorkletNode(this.context, 'mosh-player', { numberOfInputs: 0, outputChannelCount: [2] });
    const ready = new Promise((resolve, reject) => {
      this.node.onprocessorerror = () => reject(new Error('the player failed'));
      this.node.port.onmessage = ({ data }) => (data.type === 'ready' ? resolve() : this.heard(data));
    });
    this.node.connect(this.context.destination);
    this.post({ type: 'init', wasm }, [wasm]);
    this.setVolume();
    await ready;
  }

  post(message, transfer) {
    this.node?.port.postMessage(message, transfer);
  }

  setVolume() {
    this.post({ type: 'volume', value: $('volume').value / 100 });
  }

  heard(message) {
    if (message.type === 'firstSound') {
      // From the context's clock to the page's, at the speaker.
      const at = this.context.getOutputTimestamp();
      counters.marks.firstSound ??= at.performanceTime + (message.contextTime - at.contextTime) * 1000;
    } else if (message.type === 'stats') {
      const { type, ...stats } = message;
      counters.player = stats;
      $('level').style.width = `${Math.min(100, Math.round(stats.peak * 100))}%`;
      this.sayDelay();
    }
  }

  /** The buffer and the way out, for the host's latency table. The output latency can change. */
  sayDelay() {
    const out = (this.context.baseLatency || 0) + (this.context.outputLatency || 0);
    this.listener?.set_own_delay(Math.round(BUFFER_MS + out * 1000));
  }

  event(event) {
    switch (event.type) {
      case 'knocking':
        say('Waiting for the host to let you in…');
        break;
      case 'joined':
        mark('welcome');
        break;
      case 'room':
        this.room(event);
        break;
      case 'searching':
        say('The host left. Looking for the room…');
        // The next host numbers its frames afresh.
        this.post({ type: 'reset' });
        this.closeDecoders();
        break;
      case 'ended':
        this.end(ENDED[event.reason] ?? sentence(event.detail), AGAIN.includes(event.reason));
        break;
    }
  }

  room({ host, members, stage }) {
    // The player needs the stage before a stream's frames.
    this.post({ type: 'stage', seats: stage.map(({ key, level }) => ({ key, level })) });
    this.stage = new Set(stage.map((seat) => seat.key));
    for (const key of this.decoders.keys()) if (!this.stage.has(key)) this.closeDecoder(key);
    say('You are in the room.');
    // Every name came from a peer: it goes in as text.
    const hosting = members.find((m) => m.idx === host)?.name ?? '';
    const playing = [...new Set(stage.map((seat) => seat.name))];
    $('host').textContent = `${hosting} is hosting.`;
    $('stage').textContent = playing.length ? `On stage: ${playing.join(', ')}.` : 'Nobody is on stage.';
    $('room').hidden = false;
  }

  audio(key, seq, payload) {
    mark('firstPacket');
    counters.frames++;
    const last = this.lastSeq.get(key);
    if (last !== undefined && seq > last + 1) counters.gaps += seq - last - 1;
    if (last === undefined || seq > last) this.lastSeq.set(key, seq);
    if (!this.stage.has(key)) return;
    const decoder = this.decoders.get(key) ?? this.decoder(key);
    decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: seq * FRAME_US, data: payload }));
  }

  decoder(key) {
    const decoder = new AudioDecoder({
      output: (data) => this.decoded(key, data),
      // A failed decoder is closed. The stream's next frame makes another.
      error: () => {
        counters.decodeErrors++;
        this.decoders.delete(key);
      },
    });
    decoder.configure(OPUS);
    this.decoders.set(key, decoder);
    return decoder;
  }

  decoded(key, data) {
    const seq = Math.round(data.timestamp / FRAME_US);
    const frames = data.numberOfFrames;
    const pcm = new Float32Array(2 * frames);
    const plane = new Float32Array(frames);
    for (let channel = 0; channel < 2; channel++) {
      data.copyTo(plane, { planeIndex: Math.min(channel, data.numberOfChannels - 1), format: 'f32-planar' });
      for (let i = 0; i < frames; i++) pcm[2 * i + channel] = plane[i];
    }
    data.close();
    counters.decoded++;
    this.post({ type: 'frame', key, seq, pcm }, [pcm.buffer]);
  }

  closeDecoder(key) {
    const decoder = this.decoders.get(key);
    if (decoder && decoder.state !== 'closed') decoder.close();
    this.decoders.delete(key);
  }

  closeDecoders() {
    for (const key of this.decoders.keys()) this.closeDecoder(key);
    this.lastSeq.clear();
  }

  leave() {
    this.listener?.leave();
  }

  end(sentence, again) {
    if (this.over) return;
    this.over = true;
    this.listener = null;
    this.closeDecoders();
    this.node = null;
    this.context.close();
    $('room').hidden = true;
    $('leave').hidden = true;
    say(sentence);
    this.onEnd(again);
  }
}

/** Shows the panel. Nothing else loads until the friend presses Join. */
export async function open(ticket) {
  $('listen').hidden = true;
  $('player').hidden = false;
  if (!(await canDecode())) {
    say(NO_OPUS);
    return;
  }
  let visit = null;
  const join = () => {
    const name = $('name').value.trim();
    if (!name) {
      $('name').focus();
      return;
    }
    // Inside the click, which is what lets a browser start audio.
    const context = new AudioContext({ sampleRate: 48000 });
    context.resume();
    restart();
    store.set(NAME, name);
    $('join').hidden = true;
    say('Connecting…');
    visit = new Visit(context, (again) => {
      $('join').hidden = !again;
    });
    const mine = visit;
    mine.join(ticket, name).catch(() => mine.end(NOT_LOADED, false));
  };
  $('join-button').addEventListener('click', join);
  $('name').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') join();
  });
  $('volume').addEventListener('input', () => visit?.setVolume());
  $('leave').addEventListener('click', () => visit?.leave());
  // Else the host would keep the member as away. `free` would not leave.
  window.addEventListener('pagehide', () => visit?.leave());
  $('name').value = store.get(NAME) ?? '';
  $('join').hidden = false;
  $('name').focus();
}

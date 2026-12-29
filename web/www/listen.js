const NAME = 'audiomosh.web.name';
const OPUS = { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 };
const FRAME_US = 20000;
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

// signin.js, which the invite page loads first, keeps the page's key and its Discord pass, and
// offers the sign-in.
const page = window.moshPage;
const { store, identity, passBytes } = page;

// This file is fetched at the press, so it can be newer than the page's HTML and signin.js. Unless
// both have their half of the sign-in, there is no offer, and listening works as it always has.
function offersSignIn() {
  return (
    ['account', 'signIn', 'cancel'].every((name) => typeof page[name] === 'function') &&
    'onChange' in page &&
    ['account', 'knock-signin', 'knock-signin-button', 'knock-wait', 'knock-wait-text', 'knock-cancel'].every($)
  );
}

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

/** The player's one line about the sign-in. `verified` is the host's word that it checked the pass
 * this visit showed, and null outside a room. */
function accountLine(name, verified, sentPass) {
  if (name && verified === false) {
    // A visit that showed no pass can be made again with one. A pass the host left unchecked would
    // be no different the next time.
    const next = sentPass ? '' : ' Discord friends can leave and join again to use it.';
    return `Signed in as ${name}. This host has not checked it.${next}`;
  }
  if (name) return `Signed in as ${name}.`;
  return verified ? 'Signed out of Discord. This host shows you as signed in until you leave.' : 'Not signed in with Discord.';
}

export class Visit {
  constructor(context, onEnd, onChange = () => {}) {
    this.context = context;
    this.onEnd = onEnd;
    this.onChange = onChange;
    this.knocking = false;
    this.sentPass = false;
    this.verified = null;
    this.node = null;
    this.listener = null;
    this.over = false;
    this.bufferMs = 0;
    this.abort = new AbortController();
    this.cancelled = new Promise((resolve) => this.abort.signal.addEventListener('abort', resolve, { once: true }));
    this.stage = new Set();
    this.decoders = new Map();
    this.lastSeq = new Map();
  }

  /** Waiting to be let in: the host asked, and neither Leave nor the end of the visit has come.
   * The connection takes seconds to close, so Leave counts from the press. */
  get waiting() {
    return this.knocking && !this.over && !this.abort.signal.aborted;
  }

  /** `after` settles once the visit before this one has closed its connection. */
  async join(ticket, name, after) {
    $('leave').hidden = false;
    await after;
    const [{ default: init, Listener }] = await Promise.all([import('./mosh_listener.js'), this.startPlayer()]);
    await init();
    this.sentPass = passBytes().length > 0;
    let listener;
    try {
      listener = await Listener.join(
        ticket,
        name,
        identity(),
        passBytes(),
        relays(Listener.default_relays()),
        (event) => this.event(event),
        (key, seq, payload) => this.audio(key, seq, payload),
        this.cancelled,
      );
    } catch {
      return;
    }
    this.listener = listener;
    // Leave was pressed as the host's welcome arrived.
    if (this.abort.signal.aborted) listener.leave();
    this.sayDelay();
  }

  async startPlayer() {
    await this.context.audioWorklet.addModule(new URL('player-worklet.js', import.meta.url));
    const response = await fetch(new URL('mosh_player.wasm', import.meta.url));
    if (!response.ok) throw new Error(`the player: HTTP ${response.status}`);
    const wasm = await response.arrayBuffer();
    this.node = new AudioWorkletNode(this.context, 'mosh-player', { numberOfInputs: 0, outputChannelCount: [2] });
    const ready = new Promise((resolve, reject) => {
      this.node.onprocessorerror = () => reject(new Error('the player failed'));
      this.node.port.onmessage = ({ data }) => {
        if (data.type !== 'ready') return this.heard(data);
        this.bufferMs = data.bufferMs;
        resolve();
      };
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
      const at = this.context.getOutputTimestamp();
      counters.marks.firstSound ??= at.performanceTime + (message.contextTime - at.contextTime) * 1000;
    } else if (message.type === 'stats') {
      const { type, ...stats } = message;
      counters.player = stats;
      $('level').style.width = `${Math.min(100, Math.round(stats.peak * 100))}%`;
      this.sayDelay();
    }
  }

  sayDelay() {
    const out = (this.context.baseLatency || 0) + (this.context.outputLatency || 0);
    this.listener?.set_own_delay(Math.round(this.bufferMs + out * 1000));
  }

  event(event) {
    if (this.over) return;
    switch (event.type) {
      case 'knocking':
        this.knocking = true;
        say('Waiting for the host to let you in…');
        this.onChange();
        break;
      case 'joined':
        mark('welcome');
        break;
      case 'room':
        this.room(event);
        break;
      case 'searching':
        say('The host left. Looking for the room…');
        this.post({ type: 'reset' });
        this.closeDecoders();
        break;
      case 'ended':
        this.end(ENDED[event.reason] ?? event.detail, event.again);
        break;
    }
  }

  room({ host, me, members, stage }) {
    this.post({ type: 'stage', seats: stage.map(({ key, level }) => ({ key, level })) });
    this.stage = new Set(stage.map((seat) => seat.key));
    for (const key of this.decoders.keys()) if (!this.stage.has(key)) this.closeDecoder(key);
    say('You are in the room.');
    const hosting = members.find((m) => m.idx === host)?.name ?? '';
    const playing = [...new Set(stage.map((seat) => seat.name))];
    // The host's word that it checked the page's pass.
    const verified = members.find((m) => m.idx === me)?.verified;
    $('host').textContent = `${hosting} is hosting.${verified ? ' Signed in with Discord.' : ''}`;
    $('stage').textContent = playing.length ? `On stage: ${playing.join(', ')}.` : 'Nobody is on stage.';
    $('room').hidden = false;
    this.knocking = false;
    this.verified = verified === true;
    this.onChange();
  }

  audio(key, seq, payload) {
    if (this.over) return;
    mark('firstPacket');
    counters.frames++;
    const last = this.lastSeq.get(key);
    if (last !== undefined && seq > last + 1) counters.gaps += seq - last - 1;
    if (last === undefined || seq > last) this.lastSeq.set(key, seq);
    if (!this.stage.has(key)) return;
    const { decoder, seqs } = this.decoders.get(key) ?? this.decoder(key);
    seqs.push(seq);
    decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: seq * FRAME_US, data: payload }));
  }

  decoder(key) {
    // Chromium numbers its outputs' timestamps on from the first one, so a lost frame would shift
    // every later one. Opus gives one output for each input, in order.
    const seqs = [];
    const decoder = new AudioDecoder({
      output: (data) => this.decoded(key, seqs.shift(), data),
      // WebCodecs has closed the decoder by the time it calls error.
      error: () => {
        counters.decodeErrors++;
        this.decoders.delete(key);
      },
    });
    decoder.configure(OPUS);
    const entry = { decoder, seqs };
    this.decoders.set(key, entry);
    return entry;
  }

  decoded(key, seq, data) {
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
    const decoder = this.decoders.get(key)?.decoder;
    if (decoder && decoder.state !== 'closed') decoder.close();
    this.decoders.delete(key);
  }

  closeDecoders() {
    for (const key of this.decoders.keys()) this.closeDecoder(key);
    this.lastSeq.clear();
  }

  leave() {
    this.abort.abort();
    this.listener?.leave();
    if (!this.over) this.onChange();
  }

  /** Leaves without a word, so that another visit can go on in the same AudioContext. */
  drop() {
    this.over = true;
    this.leave();
    this.closeDecoders();
    if (this.node) this.node.port.onmessage = null;
    this.node?.disconnect();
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
    this.verified = null;
    this.onEnd(again);
    this.onChange();
  }
}

export async function open(ticket) {
  $('listen').hidden = true;
  $('player').hidden = false;
  let visit = null;
  const start = (context, name, after) => {
    restart();
    const mine = new Visit(context, (again) => { $('join').hidden = !again; }, changed);
    visit = mine;
    mine.name = name;
    mine.done = mine.join(ticket, name, after).catch(() => mine.end(NOT_LOADED, false));
  };
  const offered = offersSignIn();
  // The sign-in line and the waiting screen's offer, after every change of the visit or the sign-in.
  const changed = () => {
    if (!offered) return;
    const account = page.account();
    // A knock that showed no pass is made again once the page has one. The AudioContext from the
    // first press still runs, so the second visit needs no press of its own.
    if (account?.name && visit?.waiting && !visit.sentPass) {
      const old = visit;
      old.drop();
      say('Signed in. Joining again…');
      start(old.context, old.name, old.done);
    }
    $('account').hidden = !account;
    if (account) $('account').textContent = accountLine(account.name, visit?.verified, visit?.sentPass);
    $('knock-signin').hidden = !(account && !account.name && visit?.waiting && !visit.sentPass);
    // While a sign-in is under way the waiting screen shows it, as the row above does.
    const busy = account?.busy;
    $('knock-signin-button').hidden = Boolean(busy);
    $('knock-wait').hidden = !busy;
    $('knock-wait-text').textContent = busy?.line ?? '';
    $('knock-cancel').hidden = busy?.kind !== 'waiting';
  };
  if (offered) {
    page.onChange = changed;
    $('knock-signin-button').addEventListener('click', () => page.signIn());
    $('knock-cancel').addEventListener('click', () => page.cancel());
  }
  changed();
  if (!(await canDecode())) {
    say(NO_OPUS);
    return;
  }
  const join = () => {
    const name = $('name').value.trim();
    if (!name) {
      $('name').focus();
      return;
    }
    // Inside the press: a browser starts audio only within a user activation.
    const context = new AudioContext({ sampleRate: 48000 });
    context.resume();
    store.set(NAME, name);
    $('join').hidden = true;
    say('Connecting…');
    start(context, name);
  };
  $('join-button').addEventListener('click', join);
  $('name').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') join();
  });
  $('volume').addEventListener('input', () => visit?.setVolume());
  $('leave').addEventListener('click', () => visit?.leave());
  window.addEventListener('pagehide', () => visit?.leave());
  $('name').value = store.get(NAME) ?? '';
  $('join').hidden = false;
  $('name').focus();
}

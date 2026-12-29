const NAME = 'audiomosh.web.name';
const OPUS = { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 };
const FRAME_US = 20000;
const LOCAL = ['localhost', '127.0.0.1'];
// MAX_NAME_CHARS in crates/mosh-core/src/wire.rs, and what valid_name there refuses: controls,
// direction marks and the characters breaks_text lists. It also refuses a name of nothing but
// white space and characters that render as nothing.
const MAX_NAME_CHARS = 32;
const REFUSED = /[\p{Cc}\u061c\u200e\u200f\u2028\u2029\u202a-\u202e\u2066-\u2069\ufff9-\ufffb]/gu;
const UNSEEN = /[\p{White_Space}\p{Default_Ignorable_Code_Point}]/gu;
// A relay hands the page key's packets to its newest connection alone, so a tab that asks while
// another listens would cut the room off. A tab holds this lock and speaks on a channel of the
// same name while it listens, and ASKING while it asks.
const LISTENING = 'audiomosh.web.listening';
const ASKING = 'audiomosh.web.asking';
const TAB = Math.random().toString(36).slice(2);

const NO_OPUS = "This browser cannot play the room's audio, because it cannot decode Opus. Use a current Chrome, Edge, Firefox or Safari, or get AudioMosh.";
const NOT_LOADED = 'The listener could not load. Open the invite link again.';
const FRIEND_NOT_LOADED = 'The listener could not load. Reload this page.';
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

let built = null;

/** The built listener, set up once: a second set-up beside the first would take its memory. */
function load() {
  if (!built) {
    built = import('./mosh_listener.js').then(async (module) => {
      await module.default();
      return module;
    });
    built.catch(() => {
      built = null;
    });
  }
  return built;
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
    this.finished = new Promise((resolve) => {
      this.finish = resolve;
    });
  }

  /** Tells the browser's other tabs that this one listens, until the visit is over. A browser
   * too old for either cannot sign in, so it has no list to ask from another tab. */
  hold() {
    globalThis.navigator?.locks?.request(LISTENING, { mode: 'shared' }, () => this.finished);
    if (typeof BroadcastChannel !== 'function') return;
    const channel = new BroadcastChannel(LISTENING);
    channel.postMessage(TAB);
    channel.close();
  }

  /** Waiting to be let in: the host asked, and neither Leave nor the end of the visit has come.
   * The connection takes seconds to close, so Leave counts from the press. */
  get waiting() {
    return this.knocking && !this.over && !this.abort.signal.aborted;
  }

  /** `where` is the invite's `ticket`, or a friend's `host` key. `after` settles once the visit
   * before this one has closed its connection. */
  async join(where, name, after) {
    $('leave').hidden = false;
    await after;
    const [{ Listener }] = await Promise.all([load(), this.startPlayer()]);
    this.sentPass = passBytes().length > 0;
    let listener;
    try {
      listener = await Listener[where.ticket ? 'join' : 'join_friend'](
        where.ticket ?? where.host,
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
    this.finish();
    this.leave();
    this.closeDecoders();
    if (this.node) this.node.port.onmessage = null;
    this.node?.disconnect();
  }

  end(sentence, again) {
    if (this.over) return;
    this.over = true;
    this.finish();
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

let visit = null;
// What Join joins: the invite's ticket, or a friend's host key.
let target = null;
// The visit left for another one, while it closes.
let closing;
let presses = 0;
let changed = null;
let lobby = null;

function start(context, name, after) {
  restart();
  const mine = new Visit(context, (again) => { $('join').hidden = !again; }, changed);
  visit = mine;
  mine.name = name;
  mine.hold();
  const failed = target.ticket ? NOT_LOADED : FRIEND_NOT_LOADED;
  mine.done = mine.join(target, name, after).catch(() => mine.end(failed, false));
}

/** Leaves the visit under way for another room, without a word of its own. */
function moveOn() {
  if (!visit) return;
  closing = visit.done;
  visit.drop();
  // One that had ended has closed it.
  visit.context.close()?.catch(() => {});
  visit = null;
  $('room').hidden = true;
  $('leave').hidden = true;
  changed();
}

/** Wires the player's part of the page, once. */
function setUp() {
  if (changed) return;
  const offered = offersSignIn();
  // The sign-in line and the waiting screen's offer, after every change of the visit or the sign-in.
  changed = () => {
    if (!offered) return;
    const account = page.account();
    // A knock that showed no pass is made again once the page has one. The AudioContext from the
    // first press still runs, so the second visit needs no press of its own.
    if (account?.name && visit?.waiting && !visit.sentPass) {
      const old = visit;
      old.drop();
      say('Signed in. Joining again\u2026');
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
}

/** Listen in the browser, on an invite: asks for a name, then joins the room in `ticket`. */
export async function open(ticket) {
  $('listen').hidden = true;
  $('player').hidden = false;
  setUp();
  const press = ++presses;
  moveOn();
  target = { ticket };
  changed();
  if (!(await canDecode())) {
    say(NO_OPUS);
    return;
  }
  // A friend's Listen came while this one waited.
  if (press !== presses) return;
  say('');
  $('name').value = store.get(NAME) ?? '';
  $('join').hidden = false;
  $('name').focus();
}

/** `name` as a room takes it, or "Listener" when nothing of it can be seen. */
function roomName(name) {
  const plain = name.replace(REFUSED, '').trim();
  const cut = [...plain].slice(0, MAX_NAME_CHARS).join('').trim();
  return cut.replace(UNSEEN, '') ? cut : 'Listener';
}

/** Listen, on the friends list: joins the room that the friend's device `host` is hosting, under
 * the name of the last visit or else `name`, the Discord name. signin.js makes `context` in the
 * press that called, since a browser starts audio only there. */
export async function openFriend({ host, name, context }) {
  setUp();
  const invite = $('invite');
  // The invite's own room stays one press away.
  if (invite && !invite.hidden) {
    $('listen').hidden = false;
    $('listen').disabled = false;
  }
  const press = ++presses;
  moveOn();
  context ??= new AudioContext({ sampleRate: 48000 });
  context.resume();
  $('player').hidden = false;
  $('join').hidden = true;
  say('Connecting…');
  $('player').scrollIntoView?.({ block: 'nearest' });
  if (!(await canDecode())) {
    context.close();
    say(NO_OPUS);
    return;
  }
  // Another press came while this one waited.
  if (press !== presses) {
    context.close();
    return;
  }
  target = { host };
  const chosen = roomName(store.get(NAME) || name);
  $('name').value = chosen;
  start(context, chosen, closing);
}

/** One round of the friends list's asks: whether the owner of each of `devices` is in a room.
 * `onView` gets what has been heard after each one. Resolves `{ busy: true }` when another tab
 * listens, which asking would cut off. */
export async function askFriends(devices, friends, onView) {
  const locks = globalThis.navigator?.locks;
  const round = async () => {
    // Open before the first await, so that a tab which starts to listen during one is heard. The
    // lock query below tells of one that started before.
    let busy = false;
    const channel = new BroadcastChannel(LISTENING);
    // A tab that starts to listen now takes the round's place.
    const cancelled = new Promise((resolve) => {
      channel.onmessage = ({ data }) => {
        if (data === TAB) return;
        busy = true;
        resolve();
      };
    });
    try {
      // This tab's own visit shares its connection with the asks.
      const here = visit && !visit.over;
      if (!here && locks && (await locks.query()).held.some((lock) => lock.name === LISTENING)) return { busy: true };
      const { Listener, Lobby } = await load();
      // lobby.ask connects before it looks at `cancelled`.
      if (!busy) {
        lobby ??= new Lobby();
        await lobby.ask(identity(), passBytes(), devices, friends, relays(Listener.default_relays()), onView, cancelled);
      }
    } finally {
      channel.close();
    }
    return { busy };
  };
  return locks ? locks.request(ASKING, round) : round();
}

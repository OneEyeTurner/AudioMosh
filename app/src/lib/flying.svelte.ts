import type { MemberView } from "./api";
import { beat } from "./beat.svelte";
import { store } from "./store.svelte";
import { heardAt } from "./progress";
import { makeRoll, type Roll } from "./roll";
import { freshPose, ease, bump, type Pose } from "./pose";
import {
  BeatClock, IDLE_PLAN, SLOT_MS, Schedule, armsFor, beatKey, crashCries, crowdCry, cryFor, dance, patternFor, planFor, roomSeed,
  scheduleKey, sectionAt, seedFor, slotAt, songMood, timed, type Dancer, type Plan, type PlayRef, type Timed,
} from "./dance";
import {
  PATTERNS, advance, covers, newCraft, newWorld, openBox, openRound, openSky, park, patternById, scaleFor, sizeWorld, stow, inRect,
  type Craft, type Mood, type Rect, type Sides, type SkyMotion, type World,
} from "./flight";
import { beamAt, kindOf, react, trailAt } from "./reactions";
import { beatsFor, moveById } from "./moves";
import { REACTION_MS, type Pop } from "./bubbles";

/** A saucer's art, in viewport px. */
export interface Box { x: number; y: number; w: number; h: number }

const boxes = new Map<number, Box>();
/** The latest box of `member`'s saucer in viewport px, or null when it is not in the sky. Not reactive. */
export const saucerBox = (member: number): Box | null => boxes.get(member) ?? null;

class SkyState {
  /** The performer and crew of the showpiece playing now. */
  showing = $state<ReadonlySet<number>>(new Set());
  pattern = $state(PATTERNS[0].id);
  /** The end-to-end script's view of a build before the saucer look: every saucer draws from bytes 1 to 5 alone (`mosh-e2e:old-saucers`). */
  old = $state(false);
  plays = (member: number): boolean => this.showing.has(member);
}
export const sky = new SkyState();

/** What the sky draws into: the markup `Sky.svelte` renders, by member. */
export interface Handle {
  apply(P: Pose, k: number, bank: number, rest: number, flip: boolean): void;
}
export interface Refs {
  layer: HTMLElement;
  craft: Record<number, HTMLElement | null | undefined>;
  ship: Record<number, Handle | null | undefined>;
  tag: Record<number, HTMLElement | null | undefined>;
  cry: Record<number, HTMLElement | null | undefined>;
  anchor: Record<number, HTMLElement | null | undefined>;
  badge: Record<number, HTMLElement | null | undefined>;
}

/** What a saucer fades over and parks clear of. */
const PANELS = ".pane, .card, .header, .status";
/** Kept off the controls, what the saucers keep clear of: the panels and the link bar. */
const KEPT = `${PANELS}, .qwrap`;
const KEEP = '[data-keepout]:not([hidden]), [role="menu"], [role="listbox"], [role="toolbar"]';
const TARGETS = "button, input, a, select, textarea, summary, [tabindex]:not([tabindex='-1'])";
/** The slow tick under reduced motion. */
const STILL_MS = 120;
/** How long after a slot starts its showpiece may still be called, on the first beat this app hears. A page that joins later skips it. */
const CALL_MS = 2000;
const CRY_MS = 1100;
const CROWD_MS = 1300;
const CRASH_CRY_MS = 900;
const FLYBY_MS = 1100;
const CRASH_MS = 700;

interface Rig {
  c: Craft;
  view: MemberView;
  el: HTMLElement;
  ship: Handle;
  tag: HTMLElement;
  cryEl: HTMLElement;
  plan: Plan;
  cry: { text: string; until: number } | null;
  shown: string;
  show: Timed | null;
  prevDock: Craft | null;
  /** The motion reaction acted out now. */
  act: { name: string; until: number } | null;
  react: { name: string; until: number } | null;
  beamUntil: number;
  trailUntil: number;
  flipAt: number;
  dir: number;
  data: Record<string, string | null>;
  classes: Record<string, boolean>;
  /** The `clip-path` on its element now. */
  cut: string;
}

export class Flight {
  readonly refs: Refs;
  #rigs = new Map<number, Rig>();
  #crafts: Craft[] = [];
  #world: World;
  #roll: Roll = makeRoll("");
  #schedule = new Schedule(this.#roll, []);
  #key = "";
  #seed = "";
  #startedAt = 0;
  #viewSeen: unknown = null;
  #titleSeen = "";
  #active: Timed[] = [];
  #calledSlot = -1;
  #clock = new BeatClock();
  #lastBeat = -1;
  #lastSlot = -1;
  #lastDrop = -Infinity;
  #dirty = true;
  #mood: Mood = "quiet";
  #forced: string | null = null;
  #seenPops = new Set<number>();
  #pops: { board: unknown; by: Map<number, Pop[]> } = { board: null, by: new Map() };
  #playing = new Set<number>();
  #hover: Element | null = null;
  #keepAt = -Infinity;
  #raf = 0;
  #slow = 0;
  #last = 0;
  #motion: SkyMotion = "fly";
  #running = false;
  #off: (() => void)[] = [];
  #sized = "";

  constructor(refs: Refs) {
    this.refs = refs;
    this.#world = newWorld(this.#roll, { x: 0, y: 0, w: 1, h: 1 });
  }

  attach(): void {
    const room = this.#room();
    const move = (e: PointerEvent) => {
      this.#hover = e.target instanceof Element ? e.target.closest(TARGETS) : null;
      this.#keepAt = -Infinity;
    };
    const leave = () => (this.#hover = null);
    const focus = () => (this.#keepAt = -Infinity);
    window.addEventListener("pointermove", move, { passive: true });
    document.addEventListener("pointerleave", leave);
    document.addEventListener("focusin", focus);
    document.addEventListener("focusout", focus);
    // A scroll fires many times a frame, and each measure reads every name tag's width: one a frame.
    let queued = 0;
    const remeasure = () => {
      queued ||= requestAnimationFrame(() => {
        queued = 0;
        this.measure();
      });
    };
    const resize = new ResizeObserver(remeasure);
    resize.observe(this.refs.layer);
    room?.addEventListener("scroll", remeasure, { passive: true, capture: true });
    window.addEventListener("resize", remeasure);
    this.#off.push(() => {
      window.removeEventListener("pointermove", move);
      document.removeEventListener("pointerleave", leave);
      document.removeEventListener("focusin", focus);
      document.removeEventListener("focusout", focus);
      resize.disconnect();
      room?.removeEventListener("scroll", remeasure, { capture: true });
      window.removeEventListener("resize", remeasure);
      cancelAnimationFrame(queued);
    });
    if (store.appInfo?.e2e) {
      const swarm = (e: Event) => {
        const id = (e as CustomEvent<string | null>).detail;
        if (id === null) this.#forced = null;
        else if (typeof id === "string" && patternById(id)) this.#forced = id;
        else return;
        this.#dirty = true;
      };
      const play = (e: Event) => {
        const d = (e as CustomEvent<{ member: number; move: string }>).detail;
        if (d && typeof d.member === "number" && typeof d.move === "string") this.playNow(d.member, d.move);
      };
      const old = (e: Event) => {
        sky.old = (e as CustomEvent<unknown>).detail === true;
      };
      window.addEventListener("mosh-e2e:swarm", swarm);
      window.addEventListener("mosh-e2e:move", play);
      window.addEventListener("mosh-e2e:old-saucers", old);
      this.#off.push(() => {
        window.removeEventListener("mosh-e2e:swarm", swarm);
        window.removeEventListener("mosh-e2e:move", play);
        window.removeEventListener("mosh-e2e:old-saucers", old);
      });
    }
  }

  dispose(): void {
    this.stop();
    for (const f of this.#off) f();
    this.#off = [];
    for (const idx of this.#rigs.keys()) boxes.delete(idx);
    sky.showing = new Set();
    sky.old = false;
  }

  #room(): HTMLElement | null {
    return this.refs.layer.parentElement;
  }

  /** Plays `move` on `member`'s saucer from this beat, unless motion is reduced. A parked saucer shows the move's still pose. The end-to-end script's way in. */
  playNow(member: number, move: string): void {
    const mv = moveById(move), rig = this.#rigs.get(member);
    if (!mv || !rig || this.#motion === "still" || rig.c.away) return;
    const bt = this.#clock.at(performance.now(), beat.groove.beats(performance.now()), beat.groove.period);
    const start = Math.floor(bt), others = this.#crafts.filter((o) => o !== rig.c && !o.away && !o.role).sort((p, q) => Math.hypot(p.x - rig.c.x, p.y - rig.c.y) - Math.hypot(q.x - rig.c.x, q.y - rig.c.y));
    const crew = mv.crew ? (others[0]?.idx ?? null) : null;
    this.#active = this.#active.filter((s) => s.who !== member && s.crew !== member);
    this.#active.push({ slot: -1, who: member, crew, move: mv, cue: "watch!", call: start - 2, start, end: start + beatsFor(mv, beat.groove.period) });
  }

  /** Takes the members from the store: new saucers, gone ones, names and looks that changed. Call it after the markup has caught up. */
  sync(): void {
    const v = store.view;
    if (!v) return;
    const old = this.#rigs, next = new Map<number, Rig>();
    for (const m of v.members) {
      const el = this.refs.craft[m.idx], ship = this.refs.ship[m.idx], tag = this.refs.tag[m.idx], cryEl = this.refs.cry[m.idx];
      if (!el || !ship || !tag || !cryEl) continue;
      const prev = old.get(m.idx);
      const c = prev?.c ?? newCraft(m.idx, this.#world.swarm.x + (Math.random() - 0.5) * 200, -40);
      c.away = m.away;
      next.set(m.idx, prev
        ? Object.assign(prev, { view: m, el, ship, tag, cryEl })
        : { c, view: m, el, ship, tag, cryEl, plan: IDLE_PLAN, cry: null, shown: "", show: null, prevDock: null, act: null, react: null, beamUntil: 0, trailUntil: 0, flipAt: 0, dir: 1, data: {}, classes: {}, cut: "" });
    }
    for (const idx of old.keys()) if (!next.has(idx)) boxes.delete(idx);
    this.#rigs = next;
    this.#crafts = [...next.values()].map((r) => r.c);
    this.#dirty = true;
    this.measure();
    if (!this.#running) this.#still();
  }

  measure(): void {
    const layer = this.refs.layer, r = layer.getBoundingClientRect(), w = this.#world;
    if (!r.width || !r.height) return;
    const bounds = { x: 0, y: 0, w: r.width, h: r.height };
    const rel = (el: Element): Rect => {
      const b = el.getBoundingClientRect();
      return { x: b.left - r.left, y: b.top - r.top, w: b.width, h: b.height };
    };
    const room = this.#room(), off = store.settings.aliensOffControls;
    const panels = room ? [...room.querySelectorAll(off ? KEPT : PANELS)].map(rel).filter((p) => p.w > 0 && p.y < r.height && p.y + p.h > 0) : [];
    w.bounds = bounds;
    w.panels = panels;
    // The room's own body, not the first `.body` in it: every alien drawn in the room (a member at
    // work in a menu, a laser's tag) has one, and parking in that would stack the saucers.
    const body = room?.querySelector(":scope > .body");
    w.body = body ? rel(body) : bounds;
    this.#origin = { x: r.left, y: r.top };
    sizeWorld(w, this.#crafts, (c) => this.#rigOf(c)?.tag.offsetWidth ?? 0);
    w.sky = openSky(bounds, panels, 50 * scaleFor(this.#crafts.length));
    w.offControls = off;
    w.open = off ? openBox(bounds, panels, w.gx, w.gy) : null;
    const open = w.open && [w.open.x, w.open.y, w.open.w, w.open.h].map(Math.round).join();
    if (off) layer.dataset.open = open || "none";
    else delete layer.dataset.open;
    if (!w.swarm.until) Object.assign(w.swarm, { x: r.width / 2, y: r.height / 2, tx: r.width / 2, ty: r.height / 2 });
    // A new size, crowd or open space picks a new target; panels that only scrolled keep it, so the
    // swarm does not wander while a list scrolls.
    const sized = `${r.width}x${r.height}x${this.#crafts.length}` + (off ? `x${open}` : "");
    if (sized !== this.#sized) w.swarm.until = 0;
    this.#sized = sized;
    this.#place();
  }

  /** Parked or still, every saucer goes to its parking spot; flying, kept off the controls, the
   * saucers the open space has no room for hide. */
  #place(): void {
    if (this.#motion !== "fly") park(this.#crafts, this.#world);
    else stow(this.#crafts, this.#world);
  }
  #origin = { x: 0, y: 0 };

  #rigOf(c: Craft): Rig | undefined {
    return this.#rigs.get(c.idx);
  }

  /** Runs the loop for the motion and visibility the page has now. Reduced motion ticks slowly and draws still poses; parked saucers dance where they park; a hidden window runs nothing. */
  run(motion: SkyMotion, visible: boolean): void {
    this.stop();
    this.#motion = motion;
    if (!visible) return;
    this.#running = true;
    this.#place();
    if (motion === "still") {
      this.#still();
      this.#slow = window.setInterval(() => this.#still(), STILL_MS);
      return;
    }
    this.#last = performance.now();
    this.#raf = requestAnimationFrame((t) => this.#frame(t));
  }

  stop(): void {
    cancelAnimationFrame(this.#raf);
    clearInterval(this.#slow);
    this.#raf = this.#slow = 0;
    this.#running = false;
  }

  #still(): void {
    const now = performance.now();
    this.#draw(now, this.#tick(now), false);
  }

  #frame(now: number): void {
    const dt = (now - this.#last) / 1000;
    this.#last = now;
    const bt = this.#tick(now);
    for (const [a, c] of advance(this.#crafts, dt, now, this.#world, this.#motion)) {
      const [bonk, oof] = crashCries(a.idx, c.idx, beatKey(this.#clockMs(now)), this.#roll);
      const ra = this.#rigOf(a), rc = this.#rigOf(c);
      if (ra) ra.cry = { text: bonk, until: now + CRASH_CRY_MS };
      if (rc) rc.cry = { text: oof, until: now + CRASH_CRY_MS };
    }
    this.#draw(now, bt, true);
    this.#raf = requestAnimationFrame((t) => this.#frame(t));
  }

  #clockMs(now: number): number {
    return this.#position(now) ?? now;
  }

  /** The song's position, from the room's shared one, or from the play's start as this app saw it when the song has no timeline. Null when nothing plays. */
  #position(now: number): number | null {
    const np = store.view?.nowPlaying;
    if (!beat.sounding || !np) return null;
    const h = store.progressFor(np.key);
    return h ? heardAt(h, now) : Math.max(0, now - this.#startedAt);
  }

  /** The room's seed and the play's, the schedule built on them, and who dances. Rebuilt only when one of them changes. */
  #follow(now: number): void {
    const v = store.view;
    if (!v) return;
    const np = v.nowPlaying, title = np ? (store.songFor(np.key)?.title ?? "") : "";
    if (v === this.#viewSeen && title === this.#titleSeen && !this.#dirty) return;
    this.#viewSeen = v;
    this.#titleSeen = title;
    const play: PlayRef | null = np ? { kind: np.kind, entry: np.entry, play: np.play, member: np.key.member, source: np.key.source, song: title } : null;
    const room = roomSeed(v.members), seed = play ? seedFor(room, play) : room;
    const dancers = v.members.map((m) => ({ idx: m.idx, loves: m.lovesCurrent, away: m.away }));
    const key = scheduleKey(seed, dancers);
    if (key === this.#key) return;
    this.#key = key;
    if (seed !== this.#seed) {
      this.#seed = seed;
      this.#startedAt = now;
    }
    this.#roll = makeRoll(seed);
    this.#world.roll = this.#roll;
    this.#schedule = new Schedule(this.#roll, dancers);
    this.#calledSlot = -1;
    this.#dirty = true;
  }

  #tick(now: number): number {
    this.#follow(now);
    const g = beat.groove, music = beat.sounding, period = g.period;
    const bt = this.#clock.at(now, music ? g.beats(now) : null, period), pos = this.#position(now);
    const slot = pos === null ? -1 : slotAt(pos);
    Object.assign(this.#world.form, { bt, bar: Math.floor(bt / 4), energy: music ? g.energy : 0, kick: Math.max(0, 1 - (bt % 1) * 4), beatMs: period });
    const dropped = beat.dropAt !== this.#lastDrop;
    if (slot !== this.#lastSlot || dropped || this.#dirty) {
      this.#lastSlot = slot;
      this.#dirty = false;
      this.#replan(now, pos, music);
    }
    if (dropped) {
      this.#lastDrop = beat.dropAt;
      if (music && this.#motion !== "still") [...this.#rigs.values()].forEach((r, i) => { if (r.plan.dancing) r.flipAt = now + i * 70; });
    }
    const n = Math.floor(bt);
    if (n !== this.#lastBeat) {
      this.#lastBeat = n;
      this.#onBeat(n, now, pos, music);
    }
    this.#roles(bt);
    this.#keepOut(now);
    this.#reactions(now);
    return bt;
  }

  /** Each slot, drop and change of members: the mood from what the app hears, each member's plan, and the room's swarm pattern. */
  #replan(now: number, pos: number | null, music: boolean): void {
    const g = beat.groove, w = this.#world;
    this.#mood = songMood(music ? g.energy : 0, now - beat.dropAt, g.period);
    const window = pos === null ? 0 : slotAt(pos), section = pos === null ? 0 : sectionAt(pos);
    const lovers = new Set<number>();
    for (const r of this.#rigs.values()) {
      const d: Dancer = { idx: r.c.idx, loves: r.view.lovesCurrent, away: r.view.away };
      r.plan = music ? planFor(d, window, this.#mood, this.#roll) : IDLE_PLAN;
      if (d.loves && !d.away) lovers.add(d.idx);
    }
    const love = lovers.size / Math.max(1, this.#rigs.size);
    const forced = this.#forced ? patternById(this.#forced) : undefined;
    const pattern = forced ?? (music ? patternFor(section, this.#mood, love, this.#roll) : PATTERNS[0]);
    Object.assign(w.form, { section, lovers, pattern });
    if (sky.pattern !== pattern.id) sky.pattern = pattern.id;
  }

  /** Each beat: cries, the showpiece of the slot, the crowd's "ooo" when one starts, and the pattern's own beat action. */
  #onBeat(n: number, now: number, pos: number | null, music: boolean): void {
    const key = pos === null ? n : beatKey(pos);
    if (music) {
      for (const r of this.#rigs.values()) {
        const word = cryFor({ idx: r.c.idx, loves: r.view.lovesCurrent, away: r.view.away }, key, r.plan, this.#roll);
        if (word) r.cry = { text: word, until: now + CRY_MS };
      }
      if (pos !== null) {
        const slot = slotAt(pos);
        if (slot > this.#calledSlot) {
          this.#calledSlot = slot;
          const show = pos - slot * SLOT_MS <= CALL_MS ? this.#schedule.at(slot) : null;
          if (show && this.#rigs.has(show.who)) this.#active.push(timed(show, n, beat.groove.period));
        }
      }
    }
    for (const sh of this.#active) {
      if (sh.start !== n) continue;
      for (const r of this.#rigs.values()) {
        if (r.c.idx === sh.who || r.c.idx === sh.crew) continue;
        const word = crowdCry({ idx: r.c.idx, loves: r.view.lovesCurrent, away: r.view.away }, sh.slot, r.plan, this.#roll);
        if (word) r.cry = { text: word, until: now + CROWD_MS };
      }
    }
    if (music && this.#motion === "fly") this.#world.form.pattern.beat?.({ n, key, now, crafts: this.#crafts, mood: this.#mood, roll: this.#roll });
  }

  /** Who performs or crews now, and who just left a dock. */
  #roles(bt: number): void {
    this.#active = this.#active.filter((s) => bt < s.end);
    const k = scaleFor(this.#crafts.length);
    for (const r of this.#rigs.values()) {
      r.prevDock = r.c.dockTo;
      r.c.role = null;
      r.show = null;
      r.c.dockTo = null;
      r.c.docked = false;
    }
    for (const sh of this.#active) {
      if (bt < sh.call) continue;
      const p = this.#rigs.get(sh.who), q = sh.crew === null ? undefined : this.#rigs.get(sh.crew);
      if (!p) continue;
      p.c.role = "perform";
      p.show = sh;
      if (q) {
        q.c.role = "crew";
        q.show = sh;
        if (this.#motion === "fly" && !p.c.hid && !q.c.hid) {
          const on = ease(bt - sh.start) * (1 - ease(bt - (sh.end - 1)));
          q.c.dockTo = p.c;
          q.c.docked = bt >= sh.start;
          q.c.dockDy = 30 * k * (1 + 0.35 * on);
        }
      }
    }
    const playing = new Set<number>();
    for (const r of this.#rigs.values()) {
      if (r.prevDock && !r.c.dockTo) {
        r.c.vy = 90;
        r.c.vx = r.c.x < r.prevDock.x ? -80 : 80;
      }
      if (r.show && bt >= r.show.start) playing.add(r.c.idx);
    }
    if (playing.size !== this.#playing.size || [...playing].some((i) => !this.#playing.has(i))) {
      this.#playing = playing;
      sky.showing = playing;
    }
  }

  /** What a saucer must not sit on, read every 80 ms: the focused control, the one under the pointer, open popups, and the panels as the page moves them. */
  #keepOut(now: number): void {
    if (now - this.#keepAt < 80) return;
    this.#keepAt = now;
    const room = this.#room(), r = this.refs.layer.getBoundingClientRect();
    if (!room) return;
    const out: Element[] = [], f = document.activeElement;
    if (f && f !== document.body && room.contains(f)) out.push(f);
    if (this.#hover && room.contains(this.#hover)) out.push(this.#hover);
    for (const p of room.querySelectorAll(KEEP)) out.push(p);
    this.#world.keep = out.map((el) => {
      const b = el.getBoundingClientRect();
      return { x: b.left - r.left - 8, y: b.top - r.top - 8, w: b.width + 16, h: b.height + 16 };
    });
    this.#followPanels(room);
  }

  /** Kept off the controls, the saucers keep to the open space between the panels, so a panel the page
   * moved (a new row, a folded list, a card that opens) measures the room again, as does the setting. */
  #followPanels(room: Element): void {
    const at = store.settings.aliensOffControls ? [...room.querySelectorAll(KEPT)].map((el) => {
      const b = el.getBoundingClientRect();
      return `${b.x},${b.y},${b.width},${b.height}`;
    }).join(" ") : "off";
    if (at === this.#panelsAt) return;
    this.#panelsAt = at;
    this.measure();
  }
  #panelsAt = "off";

  /** A reaction on the board that this loop has not seen yet starts acting on its sender's saucer. */
  #reactions(now: number): void {
    const pops = store.board.pops;
    for (const id of this.#seenPops) if (!pops.some((p) => p.id === id)) this.#seenPops.delete(id);
    for (const p of pops) {
      if (this.#seenPops.has(p.id)) continue;
      this.#seenPops.add(p.id);
      const rig = this.#rigs.get(p.from);
      if (!rig) continue;
      rig.react = { name: p.reaction, until: p.until };
      const kind = kindOf(p.reaction);
      if (kind === "beam") rig.beamUntil = p.until;
      else if (kind === "flyby") {
        rig.trailUntil = p.until - 400;
        if (this.#motion === "fly") rig.c.dash = { dir: rig.c.x < this.#world.bounds.w / 2 ? 1 : -1, until: now + FLYBY_MS };
      } else rig.act = { name: p.reaction, until: p.until };
    }
  }

  /** The motion reactions on the board by member, in the order the markup lists their badges. */
  #badges(): Map<number, Pop[]> {
    const board = store.board.pops;
    if (this.#pops.board !== board) {
      const by = new Map<number, Pop[]>();
      for (const p of board) if (kindOf(p.reaction) === "motion") by.set(p.from, [...(by.get(p.from) ?? []), p]);
      this.#pops = { board, by };
    }
    return this.#pops.by;
  }

  #data(r: Rig, key: string, v: string | null): void {
    if (r.data[key] === v) return;
    r.data[key] = v;
    if (v === null) delete r.el.dataset[key];
    else r.el.dataset[key] = v;
  }

  #flag(r: Rig, key: string, on: boolean): void {
    if (r.classes[key] === on) return;
    r.classes[key] = on;
    r.el.classList.toggle(key, on);
  }

  /** Kept off the controls, a saucer draws only in `open`: its 120 x 100 px box sits at `x`, `y`. */
  #cut(r: Rig, open: Sides | null, x: number, y: number): void {
    const cut = open
      ? `inset(${Math.ceil(open.top - y)}px ${Math.ceil(x + 120 - open.right)}px ${Math.ceil(y + 100 - open.bottom)}px ${Math.ceil(open.left - x)}px)`
      : "";
    if (cut === r.cut) return;
    r.cut = cut;
    r.el.style.clipPath = cut;
  }

  /** Draws every saucer for this frame: its pose from the dance, the showpiece, the rush or crash and the reaction, then where its words and badges float. */
  #draw(now: number, bt: number, moving: boolean): void {
    const w = this.#world, k = scaleFor(this.#crafts.length), energy = w.form.energy, bass = this.#bass();
    const badges = this.#badges();
    const scene = this.#origin, off = w.offControls;
    for (const r of this.#rigs.values()) {
      const c = r.c, P = freshPose(), sh = r.show, playing = !!sh && bt >= sh.start;
      r.dir = c.x < w.bounds.w / 2 ? 1 : -1;
      if (moving) P.dy = Math.sin(now / 900 + c.idx * 1.3) * 4;
      if (sh && playing) {
        const ctx = { dir: r.dir, role: c.role === "perform" ? "perform" : "crew" } as const;
        if (moving && this.#motion === "fly") sh.move.pose(P, bt - sh.start, sh.end - sh.start, ctx);
        else sh.move.still(P, ctx);
      } else if (sh) P.glow = 0.75;
      else if (moving && r.plan.dancing) {
        dance(P, r.plan.kind, bt);
        P.arms = armsFor(energy, bt, c.idx);
      }
      if (moving && r.flipAt && now > r.flipAt && now < r.flipAt + 800) {
        const q = (now - r.flipAt) / 800;
        P.rot += ease(q) * 360;
        P.dy -= bump(q) * 24;
      }
      if (moving && c.rush) { P.trail = 1; P.arms = [160, 160]; }
      const sinceCrash = now - c.crashAt;
      if (moving && sinceCrash < CRASH_MS) {
        const q = sinceCrash / CRASH_MS;
        P.rot += Math.sin(q * 22) * 26 * (1 - q);
        P.dy -= bump(q) * 8;
        P.spark = 1 - q;
        P.rr = Math.sin(q * 30) * 14 * (1 - q);
        P.arms = [120 + 50 * q, 60];
      }
      if (r.act && r.act.until > now && !playing) react(P, r.act.name, 1 - (r.act.until - now) / REACTION_MS, bt, moving);
      if (r.beamUntil > now) P.beam = Math.max(P.beam, beamAt(r.beamUntil - now, moving));
      if (r.trailUntil > now) P.trail = trailAt(r.trailUntil - now, moving);
      const bank = moving && !sh ? Math.max(-12, Math.min(12, c.vx * 0.15)) : 0;
      r.el.style.transform = `translate3d(${(c.x - 60).toFixed(1)}px, ${(c.y - 70 + 20 * k).toFixed(1)}px, 0)`;
      r.tag.style.top = `${70 + 30 * k + 2}px`;
      r.ship.apply(P, k, bank, moving && r.plan.dancing ? 0.25 + bass * 0.65 : 0.3, (c.rush ? Math.sign(c.vx) : c.dash?.dir ?? r.dir) <= 0);
      const over = w.panels.some((p) => inRect(c.x, c.y, p, 0, 0));
      const clear = w.keep.some((q) => covers(c, q));
      this.#flag(r, "over", over && !sh);
      this.#flag(r, "show", !!sh);
      this.#flag(r, "perf", playing);
      this.#flag(r, "clear", clear);
      const open = off ? openRound(c, w.panels) : null;
      this.#flag(r, "behind", off && (c.hid || !open));
      this.#cut(r, open, c.x - 60, c.y - 70 + 20 * k);
      this.#data(r, "move", playing && sh ? sh.move.id : null);
      this.#data(r, "react", r.react && r.react.until > now ? r.react.name : null);
      this.#data(r, "dancing", moving && r.plan.dancing && !sh ? "true" : null);
      this.#data(r, "rush", c.rush && now < c.rush.until ? "true" : null);
      this.#data(r, "crash", sinceCrash < CRASH_MS ? "true" : null);
      this.#cry(r, now, bt, k, P.dy);
      const anchor = this.refs.anchor[c.idx];
      if (anchor) this.#bubble(anchor, c, k, P.dy);
      const mine = badges.get(c.idx);
      mine?.forEach((p, i) => {
        const el = this.refs.badge[p.id];
        if (el) el.style.transform = `translate3d(${(c.x + 24 * k + i * 22).toFixed(1)}px, ${(c.y - 64 * k + P.dy).toFixed(1)}px, 0)`;
      });
      boxes.set(c.idx, { x: scene.x + c.x - 60 * k, y: scene.y + c.y + c.foot.top, w: 120 * k, h: c.foot.bottom - c.foot.top });
    }
  }

  #bass(): number {
    const l = beat.levels;
    return l ? ((l[0] ?? 0) + (l[1] ?? 0)) / 510 : 0;
  }

  /** The cue before a showpiece, the emote of a still one, or a cry. Off while a chat bubble shows. */
  #cry(r: Rig, now: number, bt: number, k: number, dy: number): void {
    const sh = r.show, c = r.c;
    let text = "", kind = "";
    if (sh && c.role === "perform" && bt < sh.start) [text, kind] = [sh.cue, "cue"];
    else if (sh && this.#motion !== "fly" && bt >= sh.start) [text, kind] = [`${sh.move.emote} ${sh.move.name}`, "emote"];
    else if (r.cry && r.cry.until > now && !this.refs.anchor[c.idx]) text = r.cry.text;
    if (r.shown !== text + kind) {
      r.shown = text + kind;
      r.cryEl.hidden = !text;
      r.cryEl.textContent = text;
      r.cryEl.dataset.kind = kind;
    }
    if (!text) return;
    const left = c.x + 140 > this.#world.bounds.w;
    r.cryEl.classList.toggle("left", left);
    r.cryEl.style.transform = `translate3d(${(c.x + (left ? -30 : 30) * k).toFixed(1)}px, ${Math.max(28, c.y - 48 * k + dy).toFixed(1)}px, 0)`;
  }

  /** A chat bubble above its saucer when it fits under the sky's top, else beside it. */
  #bubble(anchor: HTMLElement, c: Craft, k: number, dy: number): void {
    const b = this.#world.bounds, top = c.y - 50 * k + dy;
    let place = "above", x = Math.max(b.x + 100, Math.min(b.x + b.w - 100, c.x)), y = top;
    if (top - 46 < b.y) {
      place = c.x + 50 * k + 200 < b.x + b.w ? "right" : "left";
      x = place === "right" ? c.x + 46 * k : c.x - 46 * k;
      y = Math.max(b.y + 4, c.y - 30 * k + dy);
    }
    anchor.style.transform = `translate3d(${x.toFixed(1)}px, ${y.toFixed(1)}px, 0)`;
    if (anchor.dataset.place !== place) anchor.dataset.place = place;
  }
}

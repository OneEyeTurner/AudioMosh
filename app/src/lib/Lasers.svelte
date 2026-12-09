<script lang="ts">
  // The room's laser overlay. When a member's click changes the room, the host sends `room://shot`
  // with the member and the `data-aim` of what changed. This window finds its own copy of that
  // target (or the nearest container that shows it, see `chain`), and draws the shooter's laser from
  // their alien to it, which leaves an impact mark. One fixed SVG over the room: nothing in the
  // layout moves, and the pointer goes through it. With reduced motion the target gets a dashed
  // outline with the shooter's alien and name instead. A polite live region says who changed what.
  import { onMount } from "svelte";
  import { decode, type Look } from "./look";
  import { store } from "./store.svelte";
  import { findMember, keyOf } from "./util";
  import { vars } from "./actions";
  import { relive } from "./bubbles";
  import { playMs } from "./effects";
  import { onShot } from "./api";
  import { motion } from "./motion.svelte";
  import {
    AIM, GHOST_MS, MARK_MS, MAX_BEAMS, MAX_MARKS, OUTLINE_MS, QUIET, WAIT_MS, FADE_MS, aimId, chain, flightMs, hear, innermost,
    laserLookOf, parseShot, seekedPlay, shotLine, speak, speakAt, toldSeat, type Aim, type LaserLook, type Pt,
  } from "./lasers";
  import { aimed, alienAt, center, firstShown, pointOn, visibleBox, type Box } from "./screen";
  import Avatar from "./Avatar.svelte";
  import LaserShot from "./LaserShot.svelte";
  import LaserMark from "./LaserMark.svelte";

  interface Waiting { from: number; aim: Aim; at: number }
  interface Flying { id: number; look: LaserLook; from: Pt; to: Pt; edge: boolean; seed: number; at: number; flight: number; marked: boolean }
  interface Mark { id: number; impact: LaserLook["impact"]; at: Pt; seed: number; t0: number }
  interface Outline { id: number; box: Box; name: string; look: Look | null; seed: number; t0: number }

  let waiting: Waiting[] = [];
  let shots = $state<Flying[]>([]);
  let marks = $state<Mark[]>([]);
  let outlines = $state<Outline[]>([]);
  let now = $state(performance.now());
  let ids = 0;

  // ---- Where the target is ----

  let before = new Map<string, Box>();
  const ghosts = new Map<string, { box: Box; at: number }>();
  const GHOSTLY = '[data-aim^="queue-row:"], [data-aim^="member:"], [data-aim^="source:"], [data-aim^="seat:"]';
  // This component comes first in the room, so this runs before the room redraws for the new state.
  $effect.pre(() => {
    void store.view;
    before = new Map();
    for (const el of document.querySelectorAll<HTMLElement>(GHOSTLY)) {
      const box = visibleBox(el);
      if (box) before.set(el.dataset.aim!, box);
    }
  });
  $effect(() => {
    void store.view;
    const t = performance.now();
    for (const [id, box] of before) if (!aimed(id).length) ghosts.set(id, { box, at: t });
    for (const [id, g] of ghosts) if (t - g.at > GHOST_MS) ghosts.delete(id);
  });

  /** Where `id` is on this screen: the point, the visible box, and whether it is off the window. */
  function place(id: string, a: Aim, t: number): { point: Pt; box: Box; edge: boolean } | null {
    const el = firstShown(aimed(id));
    const at = (b: Box) => (a.kind === "seek" && innermost(id) === AIM.seek ? { x: b.l + (a.permille / 1000) * (b.r - b.l), y: (b.t + b.b) / 2 } : center(b));
    if (el) return pointOn(el, at);
    const g = ghosts.get(id);
    return g && t - g.at <= GHOST_MS ? { point: center(g.box), box: g.box, edge: false } : null;
  }

  /** The target, or null to wait: a state that adds the target may come a moment after the shot. */
  function target(w: Waiting, t: number) {
    const v = store.view!;
    const late = t - w.at >= WAIT_MS;
    for (const [i, id] of chain(w.aim, w.from, v).entries()) {
      if (i === 1 && !late) return null;
      const hit = place(id, w.aim, t);
      if (hit) return hit;
    }
    return late ? { point: { x: innerWidth / 2, y: 8 }, box: { l: innerWidth / 2 - 14, r: innerWidth / 2 + 14, t: 2, b: 14 }, edge: true } : null;
  }

  // ---- Firing ----

  function launch(w: Waiting, hit: { point: Pt; box: Box; edge: boolean }, t: number) {
    const v = store.view!;
    const m = findMember(v, w.from);
    announce(w);
    const seed = (ids * 7.31) % 97;
    if (motion.reduce) {
      outlines = [...outlines.slice(-(MAX_BEAMS - 1)), { id: ++ids, box: hit.box, name: m?.name ?? names.get(w.from) ?? "Someone", look: m ? decode(m.look, m.avatar) : null, seed: w.from, t0: t }];
      return;
    }
    const look = laserLookOf(m ?? { idx: w.from }, v.me, store.settings);
    const from = alienAt(w.from) ?? { x: hit.point.x, y: 0 };
    const flight = flightMs(Math.hypot(hit.point.x - from.x, hit.point.y - from.y));
    shots = [...shots.slice(-(MAX_BEAMS - 1)), { id: ++ids, look, from, to: hit.point, edge: hit.edge, seed, at: t, flight, marked: false }];
  }

  let frame = 0;
  function wake() {
    if (!frame) frame = requestAnimationFrame(step);
  }
  function step(t: number) {
    frame = 0;
    now = t;
    if (store.view) {
      waiting = waiting.filter((w) => {
        const hit = target(w, t);
        if (hit) launch(w, hit, t);
        return !hit;
      });
    } else waiting = [];
    let added: Mark[] = [];
    for (const s of shots) {
      if (s.marked || t - s.at < s.flight) continue;
      s.marked = true;
      // A shot that ends at the window's edge leaves no mark: its target is off screen.
      if (!s.edge) added.push({ id: ++ids, impact: s.look.impact, at: s.to, seed: s.seed, t0: s.at + s.flight });
    }
    if (added.length) marks = [...marks, ...added].slice(-MAX_MARKS);
    const flying = (s: (typeof shots)[number]) => t - s.at <= s.flight + Math.max(FADE_MS, 260);
    const fresh = (since: number, ms: number) => t - since <= ms;
    if (!shots.every(flying)) shots = shots.filter(flying);
    if (!marks.every((m) => fresh(m.t0, MARK_MS))) marks = marks.filter((m) => fresh(m.t0, MARK_MS));
    if (!outlines.every((o) => fresh(o.t0, OUTLINE_MS))) outlines = outlines.filter((o) => fresh(o.t0, OUTLINE_MS));
    if (waiting.length || shots.length || marks.length || outlines.length) wake();
  }

  onMount(() => {
    const off = onShot((raw) => {
      const s = parseShot(raw);
      if (!s || store.phase !== "room") return;
      waiting.push({ ...s, at: performance.now() });
      wake();
    });
    return () => {
      void off.then((f) => f());
      cancelAnimationFrame(frame);
      clearTimeout(sayTimer);
    };
  });

  // ---- Screen readers ----

  const names = new Map<number, string>();
  const titles = new Map<number, string>();
  const joined = new Map<number, number>();
  const queuedAt = new Map<number, number>();
  let seats = new Set<string>();
  const seated = new Map<string, number>();
  let playing = new Map<number, string>();
  let offStage: { title: string; at: number } | null = null;
  const toldRows = new Map<number, number>();
  let firstRow = -1;
  let seenRoom = false;
  $effect(() => {
    const v = store.view;
    if (!v) return;
    const t = performance.now();
    for (const m of v.members) {
      if (seenRoom && !names.has(m.idx)) joined.set(m.idx, t);
      names.set(m.idx, m.name);
    }
    for (const q of v.queue) {
      if (seenRoom && !titles.has(q.id)) queuedAt.set(q.id, t);
      titles.set(q.id, q.title);
    }
    const shown = new Set(v.seats.map((s) => keyOf(s.key.member, s.key.source)));
    for (const k of shown) if (seenRoom && !seats.has(k)) seated.set(k, t);
    seats = shown;
    const plays = new Map<number, string>();
    for (const p of [v.nowPlaying, ...v.seats]) if (p?.entry != null) plays.set(p.entry, p.title);
    for (const [id, title] of playing) if (!plays.has(id)) offStage = { title, at: t };
    playing = plays;
    if (!seenRoom) firstRow = Math.max(-1, ...v.queue.map((q) => q.id));
    seenRoom = true;
  });

  let herald = QUIET;
  let said = $state("");
  let sayTimer: ReturnType<typeof setTimeout> | undefined;
  function announce(w: Waiting) {
    const v = store.view!;
    const np = seekedPlay(v, w.from);
    const prog = np ? store.progress[keyOf(np.key.member, np.key.source)] : undefined;
    const t = performance.now();
    const newRows = new Set([...queuedAt].filter(([, at]) => t - at < 5000).map(([id]) => id));
    const line = shotLine(w.from, w.aim, v, {
      names,
      titles,
      newcomers: new Set([...joined].filter(([, at]) => t - at < 5000).map(([m]) => m)),
      newSeats: new Set([...seated].filter(([, at]) => t - at < 5000).map(([k]) => k)),
      newRows,
      skipped: offStage && t - offStage.at < 5000 ? offStage.title : null,
      toldRow: toldRows.get(w.from) ?? firstRow,
      spotlight: store.toasts.some((x) => x.kind === "spotlight"),
      stageMs: prog?.lengthMs ?? (np?.durationMs ? playMs(np.durationMs, np.effects) : null),
    });
    const a = w.aim;
    const told = toldRows.get(w.from) ?? firstRow;
    if (a.kind === "queue-row" && newRows.has(a.id) && v.queue.find((e) => e.id === a.id)?.owner === w.from) {
      toldRows.set(w.from, Math.max(told, a.id));
      for (const e of v.queue) if (e.owner === w.from && e.id > told && e.id <= a.id) queuedAt.delete(e.id);
    }
    const seat = toldSeat(w.from, a);
    if (seat) seated.delete(seat);
    if (!line) return;
    herald = hear(herald, line);
    arm();
  }
  function arm() {
    clearTimeout(sayTimer);
    const at = speakAt(herald);
    if (at === null) return;
    sayTimer = setTimeout(() => {
      const out = speak(herald, performance.now());
      if (out) {
        herald = out.herald;
        said = relive(said, out.text);
      }
      arm();
    }, Math.max(0, at - performance.now()));
  }

  const box = (o: Outline) => ({
    "--x": `${o.box.l - 4}px`,
    "--y": `${o.box.t - 4}px`,
    "--w": `${o.box.r - o.box.l + 8}px`,
    "--h": `${o.box.b - o.box.t + 8}px`,
  });
</script>

<div class="lasers" aria-hidden="true" data-testid="lasers">
  <svg class="sky" width="100%" height="100%">
    {#each marks as m (m.id)}<LaserMark impact={m.impact} at={m.at} age={now - m.t0} seed={m.seed} />{/each}
    {#each shots as s (s.id)}<LaserShot type={s.look.type} from={s.from} to={s.to} seed={s.seed} t={now - s.at} flight={s.flight} />{/each}
  </svg>
  {#each outlines as o (o.id)}
    <div class="outline" use:vars={box(o)}>
      <span class="who">{#if o.look}<Avatar look={o.look} size={16} seed={o.seed} />{/if}<bdi>{o.name}</bdi></span>
    </div>
  {/each}
</div>
<!-- Who changed what, a line every 3 s at most. Your own changes are not read. -->
<p class="sr-only" aria-live="polite" data-testid="laser-said">{said}</p>

<style>
  .lasers { position: fixed; inset: 0; z-index: 45; pointer-events: none; overflow: hidden; }
  .sky { position: absolute; inset: 0; overflow: visible; }
  /* Reduced motion: a dashed outline round the target, with who changed it. */
  .outline {
    position: absolute; left: 0; top: 0; width: var(--w); height: var(--h); transform: translate(var(--x), var(--y));
    border: 2.5px dashed var(--laser-edge); border-radius: 9px;
  }
  .who {
    position: absolute; left: -10px; top: -13px; display: inline-flex; align-items: center; gap: 5px; max-width: 180px;
    height: 22px; padding: 0 8px 0 3px; border: 1.5px solid var(--laser-edge); border-radius: 999px;
    background: var(--surface); color: var(--text); font-size: 11.5px; font-weight: 650; white-space: nowrap;
  }
  .who bdi { overflow: hidden; text-overflow: ellipsis; }
</style>

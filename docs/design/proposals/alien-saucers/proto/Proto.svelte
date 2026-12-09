<script lang="ts">
  // The prototype page: the app's real Room.svelte on a stand-in backend, the proposed sky over it,
  // the chat bar docked in the real status bar, and the maker. A drawer switches the airspace, the
  // room size, the music, motion, theme and a hidden window. Its state lives in the URL hash, so a
  // link (and shots.cjs) opens the same view.
  import { mount, onMount, unmount, untrack } from "svelte";
  import { store } from "../../../../../app/src/lib/store.svelte";
  import { album } from "../../../../../app/src/lib/album.svelte";
  import { albumTokens } from "../../../../../app/src/lib/theme";
  import Room from "../../../../../app/src/lib/Room.svelte";
  import AvatarMaker from "../../../../../app/src/lib/AvatarMaker.svelte";
  import Toasts from "../../../../../app/src/lib/Toasts.svelte";
  import Sky from "./Sky.svelte";
  import ChatBar from "./ChatBar.svelte";
  import SaucerMaker from "./SaucerMaker.svelte";
  import { BeatMachine, backend, bubble, nextBubbleId, room } from "./mock";
  import { LINES, MAX_SEATS, saucers } from "./room";
  import type { Airspace } from "./flight";
  import type { Saucer } from "./saucer";
  import type { ReactionName } from "../../../../../app/src/lib/bubbles";

  const AIRSPACES: { id: Airspace; label: string; note: string }[] = [
    { id: "behind", label: "B · Behind the panels", note: "Saucers fly under the panels and steer to the open sky between them. Nothing covers a control or a word; bubbles float on top, click-through." },
    { id: "overlay", label: "A · Over everything", note: "Saucers fly anywhere, click-through, and fade to 40% over a panel. Always visible, but they cross text." },
    { id: "band", label: "C · Sky band", note: "A 128 px strip under the header is the saucers' own sky; the panels move down to make room." },
  ];

  function read() {
    const p = new URLSearchParams(location.hash.slice(1));
    return {
      air: (p.get("air") as Airspace) ?? "behind",
      n: Number(p.get("n") ?? 8),
      music: p.get("music") !== "0",
      motion: p.get("motion") ?? "full",
      theme: p.get("theme") ?? "dark",
      hidden: p.get("hidden") === "1",
      maker: p.get("maker") === "1",
      ui: p.get("ui") !== "0",
      sky: p.get("sky") !== "0",
    };
  }
  const s = $state(read());
  $effect(() => {
    const p = new URLSearchParams({ air: s.air, n: String(s.n), music: s.music ? "1" : "0", motion: s.motion, theme: s.theme, hidden: s.hidden ? "1" : "0", maker: s.maker ? "1" : "0", ui: s.ui ? "1" : "0", sky: s.sky ? "1" : "0" });
    history.replaceState(null, "", `#${p}`);
  });

  // What App.svelte does for the room's look: theme, motion, and the album's colours.
  let albumSet: string[] = [];
  $effect(() => {
    const root = document.documentElement;
    root.dataset.theme = s.theme;
    root.dataset.motion = s.motion === "reduce" ? "reduce" : "full";
    root.dataset.accent = "violet";
    const tokens = album.palette ? albumTokens(album.palette, s.theme as "dark" | "light") : {};
    for (const k of albumSet) if (!(k in tokens)) root.style.removeProperty(k);
    for (const [k, v] of Object.entries(tokens)) root.style.setProperty(k, v);
    albumSet = Object.keys(tokens);
    if (albumSet.length) root.dataset.mood = "album";
    else delete root.dataset.mood;
  });

  // Each member's own saucer; yours follows the maker.
  const own = $state<(Saucer | null)[]>(saucers());
  const saucerOf = (idx: number) => own[idx] ?? null;

  let ready = $state(false);
  const beats = new BeatMachine();
  onMount(() => {
    void (async () => {
      await store.init();
      store.phase = "room";
      await room(s.n);
      // The stand-in backend has no updater or tools: drop what their missing answers toasted.
      store.toasts = [];
      ready = true;
    })();
    return () => beats.stop();
  });
  // The room's handler reads the view it replaces: keep that read out of this effect.
  $effect(() => {
    if (!ready) return;
    const n = s.n;
    untrack(() => void room(n));
  });
  $effect(() => {
    if (!ready) return;
    store.outPps = s.music ? 50 : 0;
    if (s.music) beats.start();
    else beats.stop();
  });

  // The chat bar docks in the real status bar, as its last item.
  $effect(() => {
    if (!ready) return;
    const footer = document.querySelector<HTMLElement>("footer.status");
    if (!footer) return;
    const bar = mount(ChatBar, { target: footer });
    return () => void unmount(bar);
  });

  let stats = $state({ fps: 0, loopMs: 0, sky: 0 });
  let turn = 1;
  function talk() {
    const n = store.view?.members.length ?? 1;
    const from = n > 1 ? 1 + (turn++ % (n - 1)) : 0;
    void bubble({ id: nextBubbleId(), from, auto: false, kind: "words", text: LINES[turn % LINES.length] });
  }
  const REACTS: ReactionName[] = ["ufo", "tractorBeam", "planet", "flyby", "galaxy"];
  let r = 0;
  function react() {
    const n = store.view?.members.length ?? 1;
    void bubble({ id: nextBubbleId(), from: n > 2 ? 2 + (r % (n - 2)) : 0, auto: false, kind: "react", reaction: REACTS[r++ % REACTS.length] });
  }
  function love() {
    const v = store.view;
    if (!v) return;
    v.members = v.members.map((m) => (m.idx % 3 === 1 ? { ...m, lovesCurrent: !m.lovesCurrent } : m));
  }
  void backend;
</script>

<div class="shell">
  <div class="view">{#if ready && store.view}<Room />{/if}</div>
</div>
{#if ready}
  {#if s.sky}<Sky airspace={s.air} {saucerOf} hidden={s.hidden} onstats={(x) => (stats = x)} />{/if}
  <Toasts />
{/if}

{#if s.maker && ready}
  <div class="sheet card" role="dialog" aria-label="Your alien (proposed)">
    <div class="sheet-head"><h2 class="card-title">Your alien</h2><button class="icon-btn" aria-label="Close" onclick={() => (s.maker = false)}>✕</button></div>
    <AvatarMaker />
    <h3 class="card-title sub">Your saucer</h3>
    <SaucerMaker avatar={store.settings.avatar} saucer={own[0] ?? saucers()[0]!} onchange={(x) => (own[0] = x)} />
  </div>
{/if}

{#if s.ui}
  <details class="drawer card" open>
    <summary>Prototype · aliens in saucers</summary>
    <div class="controls">
      <div class="group" role="group" aria-label="Airspace">
        {#each AIRSPACES as a (a.id)}<button class="opt" aria-pressed={s.air === a.id} onclick={() => (s.air = a.id)}>{a.label}</button>{/each}
      </div>
      <p class="note">{AIRSPACES.find((a) => a.id === s.air)?.note}</p>
      <div class="row">
        <span>Members</span>
        {#each [1, 4, 8, MAX_SEATS] as n (n)}<button class="opt" aria-pressed={s.n === n} onclick={() => (s.n = n)}>{n}</button>{/each}
      </div>
      <div class="row">
        <button class="opt" aria-pressed={s.music} onclick={() => (s.music = !s.music)}>Music</button>
        <button class="opt" aria-pressed={s.motion === "reduce"} onclick={() => (s.motion = s.motion === "reduce" ? "full" : "reduce")}>Reduced motion</button>
        <button class="opt" aria-pressed={s.theme === "light"} onclick={() => (s.theme = s.theme === "light" ? "dark" : "light")}>Light</button>
        <button class="opt" aria-pressed={s.hidden} onclick={() => (s.hidden = !s.hidden)} title="Stands in for a hidden or minimized window">Hidden</button>
      </div>
      <div class="row">
        <button class="opt" data-act="talk" onclick={talk}>Someone talks</button>
        <button class="opt" data-act="react" onclick={react}>Someone reacts</button>
        <button class="opt" data-act="love" onclick={love}>Love the song</button>
        <button class="opt" data-act="maker" aria-pressed={s.maker} onclick={() => (s.maker = !s.maker)}>Saucer maker</button>
      </div>
      <p class="stats num" data-fps={stats.fps}>{stats.fps} fps · loop {stats.loopMs.toFixed(2)} ms a frame · open sky {Math.round(stats.sky * 100)}%</p>
    </div>
  </details>
{/if}

<style>
  .shell { height: 100%; display: flex; flex-direction: column; }
  /* What leaves the member card once the aliens fly: their bubbles and reactions (now over the
     saucers) and your say box (now in the status bar). Members.svelte itself is not touched. */
  :global(.members [data-testid^="bubble-"]), :global(.members [data-testid^="pop-"]),
  :global(.members [data-testid="say-box"]) { display: none !important; }
  .view { flex: 1; min-height: 0; }
  .drawer { position: fixed; right: 12px; top: 64px; z-index: 70; width: 330px; padding: 8px 10px; font-size: 12.5px; box-shadow: var(--shadow); }
  .drawer summary { cursor: pointer; font-weight: 600; color: var(--muted); }
  .controls { display: flex; flex-direction: column; gap: 8px; margin-top: 8px; }
  .group, .row { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
  .row > span { color: var(--muted); margin-right: 2px; }
  .opt { min-height: 26px; padding: 0 8px; border-radius: 7px; border: 1px solid var(--border); background: var(--surface-2); font-size: 12px; }
  .opt[aria-pressed="true"] { background: var(--accent-strong); color: #fff; border-color: transparent; }
  .note { color: var(--muted); font-size: 12px; }
  .stats { color: var(--muted); font-size: 11.5px; }
  .sheet { position: fixed; left: 50%; top: 56px; bottom: 44px; z-index: 65; width: min(460px, calc(100vw - 24px)); transform: translateX(-50%); padding: 16px 18px; overflow: auto; box-shadow: var(--shadow); display: flex; flex-direction: column; gap: 14px; }
  .sheet-head { display: flex; align-items: center; justify-content: space-between; }
  .sub { margin-top: 6px; }
</style>

<script lang="ts">
  // The maker in Settings: a live preview, three saved looks, then a tab for what you make, the
  // alien or its saucer, and for each a tab for every part (`PartsPanel`). A part has tiles for its
  // shapes (each tile is your own alien or saucer wearing that option), a lock that keeps it when you
  // Randomize, and, for a part with a color, a hue and a tone slider with the part's classics and the
  // greys beside them. Every change saves at once through the settings, which also tells the room,
  // and is said once to screen readers.
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import Avatar from "./Avatar.svelte";
  import PartsPanel from "./PartsPanel.svelte";
  import SavedLooks from "./SavedLooks.svelte";
  import SaucerPic from "./SaucerPic.svelte";
  import type { Mood } from "./avatar";
  import { badges } from "./legibility";
  import {
    ALIEN_SIDE, PARTS, decode, describe, encode, fromOld, nearestOld, randomize, tileLook,
    type ColorSlot, type Look, type PartKey,
  } from "./look";
  import {
    SAUCER_PARTS, SAUCER_SIDE, decode as decodeSaucer, describeSaucer, encode as encodeSaucer, fromOld as saucerFromOld, nearestOldSaucer,
    randomize as randomizeSaucer, safeSaucer, saucerRole, tileLook as saucerTile, type SaucerColorSlot, type SaucerLook, type SaucerPartKey,
  } from "./saucer";

  const uid = $props.id();
  const look = $derived(decode(store.settings.look, store.settings.avatar));
  /** The saucer you fly: your own look, else the one your alien draws (`fromAlien`), as everyone sees it. */
  const saucer = $derived(decodeSaucer(store.settings.saucerLook, safeSaucer(store.settings.saucer, store.settings.avatar)));
  /** The same saucer with no trail, for a picture that has no room for one. */
  const bare = $derived<SaucerLook>({ ...saucer, trail: "none" });

  type SideId = "alien" | "saucer";
  const SIDES: readonly { id: SideId; label: string }[] = [{ id: "alien", label: "Alien" }, { id: "saucer", label: "Saucer" }];
  let sideId = $state<SideId>("alien");
  let alienPart = $state<PartKey>("head");
  let saucerPart = $state<SaucerPartKey>("hull");
  /** The parts Randomize leaves alone, on each side. */
  let kept = $state<Record<SideId, string[]>>({ alien: [], saucer: [] });
  let dancing = $state(false);
  let cheering = $state(false);
  let cheerTimer: ReturnType<typeof setTimeout> | undefined;
  const mood: Mood = $derived(dancing ? "dance" : cheering ? "cheer" : "idle");
  let sideTabs: HTMLButtonElement[] = [];

  /** What changed, said once by screen readers. A tile or a swatch keeps quiet itself, so
   * Randomize does not read out every part. */
  let said = $state("");

  /** Saves `next` as both the 0.4.0 alien and the look, then says `what` once it saved. A failed
   * save puts the old look back and shows a toast, so nothing is said for it. */
  async function saveAlien(next: Look, what?: string) {
    if ((await store.saveSettings({ avatar: nearestOld(next), look: encode(next) })) === null && what) said = what;
  }

  /** Saves `next` as both the nearest saucer an older build draws and the saucer look. */
  async function saveSaucer(next: SaucerLook, what?: string) {
    if ((await store.saveSettings({ saucer: nearestOldSaucer(next), saucerLook: encodeSaucer(next) })) === null && what) said = what;
  }

  function cheer() {
    cheering = true;
    clearTimeout(cheerTimer);
    cheerTimer = setTimeout(() => (cheering = false), 1400);
  }
  $effect(() => () => clearTimeout(cheerTimer));

  /** Randomize changes what the open tab makes: the alien or the saucer. */
  function shuffle() {
    const locked = new Set(kept[sideId]);
    if (locked.size === (sideId === "alien" ? PARTS : SAUCER_PARTS).length) {
      said = "Every part is kept. Unlock one to change it.";
      return;
    }
    if (sideId === "alien") {
      const next = randomize(look, locked, Math.random);
      void saveAlien(next, `New alien: ${describe(next)}`);
    } else {
      const next = randomizeSaucer(saucer, locked, Math.random);
      void saveSaucer(next, `New saucer: ${describeSaucer(next)}`);
    }
    cheer();
  }

  function toggleLock(part: { key: string; label: string }) {
    const on = kept[sideId].includes(part.key);
    kept[sideId] = on ? kept[sideId].filter((k) => k !== part.key) : [...kept[sideId], part.key];
    said = `${part.label} ${on ? "no longer kept" : "kept"} on Randomize`;
  }

  /** Arrow keys, Home and End move between the two tabs, as they do between any tabs. */
  async function onSideKeys(e: KeyboardEvent, i: number) {
    const last = SIDES.length - 1;
    const to = e.key === "Home" ? 0 : e.key === "End" ? last : e.key === "ArrowRight" ? (i + 1) % (last + 1) : e.key === "ArrowLeft" ? (i + last) % (last + 1) : -1;
    if (to < 0) return;
    e.preventDefault();
    sideId = SIDES[to].id;
    await tick();
    sideTabs[to]?.focus();
  }

  const sideTabId = (id: SideId) => `${uid}-side-${id}`;
  /** What a hue or a tone of this color reads against: see `legibility.ts`. */
  const alienBadges = (slot: ColorSlot, byte: number) => badges(slot, byte, look);
  const saucerBadges = (slot: SaucerColorSlot, byte: number) => badges(saucerRole(slot), byte, look);
</script>

<div class="maker" data-testid="avatar-maker">
  <div class="top">
    <div>
      <div class="preview" data-testid="avatar-preview" data-look={encode(look).join(",")} data-saucer-look={encodeSaucer(saucer).join(",")}>
        {#if sideId === "alien"}
          <Avatar {look} size={112} {mood} label="Your alien" />
        {:else}
          <!-- The trail leaves the saucer on the left, so the saucer sits right of centre. -->
          <div class="fly" role="img" aria-label="Your saucer: {describeSaucer(saucer)}"><SaucerPic {look} {saucer} width={84} seed={3} {mood} /></div>
        {/if}
      </div>
      <div class="sizes" aria-hidden="true">
        <figure><Avatar {look} size={24} /><figcaption>24 px</figcaption></figure>
        <figure><Avatar {look} size={40} /><figcaption>40 px</figcaption></figure>
        <figure data-testid="avatar-sky"><SaucerPic {look} saucer={bare} width={64} seed={3} /><figcaption>in the sky</figcaption></figure>
      </div>
    </div>
    <div class="side">
      <div class="actions">
        <button type="button" class="btn btn-primary" data-testid="avatar-randomize" onclick={shuffle}>Randomize {sideId}</button>
        <!-- Hidden when motion is reduced, where the alien holds still. -->
        <button type="button" class="btn dance" data-testid="avatar-dance" aria-pressed={dancing} onclick={() => (dancing = !dancing)}>Dance</button>
        {#if kept[sideId].length}
          <button type="button" class="btn btn-sm" data-testid="look-unlock" onclick={() => { kept[sideId] = []; said = `Every ${sideId} part changes on Randomize again`; }}>Unlock all ({kept[sideId].length})</button>
        {/if}
      </div>
      <div class="old">
        {#if sideId === "alien"}
          <Avatar look={fromOld(nearestOld(look))} size={28} />
          <span>A friend still on 0.4.0 sees this alien: the nearest one 0.4.0 can draw.</span>
        {:else}
          <SaucerPic look={fromOld(nearestOld(look))} saucer={saucerFromOld(nearestOldSaucer(saucer))} width={40} />
          <span>A friend on an older AudioMosh sees this saucer: the nearest one it can draw.</span>
        {/if}
      </div>
    </div>
  </div>

  <div class="saved">
    <div class="group-label">Saved looks <span class="light">· up to 3, kept on this computer</span></div>
    <SavedLooks say={(text) => (said = text)} onwear={cheer} />
  </div>

  <div class="sides" role="tablist" aria-label="What to make">
    {#each SIDES as t, i (t.id)}
      {@const on = t.id === sideId}
      <button
        type="button" role="tab" bind:this={sideTabs[i]} id={sideTabId(t.id)} data-testid="maker-tab-{t.id}"
        aria-selected={on} aria-controls="{uid}-side" tabindex={on ? 0 : -1}
        onclick={() => (sideId = t.id)} onkeydown={(e) => onSideKeys(e, i)}
      >{t.label}</button>
    {/each}
  </div>

  <div class="side-panel" role="tabpanel" id="{uid}-side" aria-labelledby={sideTabId(sideId)}>
    {#if sideId === "alien"}
      <PartsPanel
        side={ALIEN_SIDE} {look} bind:partKey={alienPart} locked={kept.alien} prefix="look"
        badgesFor={alienBadges} onpick={(next, what) => void saveAlien(next, what)} onlock={toggleLock}
      >
        {#snippet pic(slot, id)}<Avatar look={tileLook(look, slot, id)} size={52} seed={99} />{/snippet}
      </PartsPanel>
    {:else}
      <PartsPanel
        side={SAUCER_SIDE} look={saucer} bind:partKey={saucerPart} locked={kept.saucer} prefix="saucer" wide
        badgesFor={saucerBadges} onpick={(next, what) => void saveSaucer(next, what)} onlock={toggleLock}
      >
        {#snippet pic(slot, id)}
          <!-- Only the trail's own tile has one, so it takes a smaller saucer to leave room for it. -->
          {#if slot === "trail"}
            <span class="trail-pic"><SaucerPic {look} saucer={saucerTile(saucer, slot, id)} width={38} seed={99} /></span>
          {:else}
            <SaucerPic {look} saucer={saucerTile(bare, slot, id)} width={66} seed={99} />
          {/if}
        {/snippet}
      </PartsPanel>
    {/if}
  </div>

  <p class="help">Friends in your room see your alien beside your name and flying your saucer, within a few seconds of each change. Only its choices travel, never a picture: 32 bytes. A room hosted on an older AudioMosh shows the nearest alien and saucer that version can draw.</p>
  <p class="sr-only" aria-live="polite" data-testid="avatar-said">{said}</p>
</div>

<style>
  .maker { display: flex; flex-direction: column; gap: 12px; font-size: 13px; }
  .top { display: grid; grid-template-columns: 132px minmax(0, 1fr); gap: 14px; align-items: start; }
  .preview {
    position: relative; display: grid; place-items: center; width: 132px; height: 132px;
    border-radius: 50%; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--border); overflow: hidden;
  }
  .fly { position: absolute; left: 40px; top: 36px; }
  .sizes { display: flex; align-items: end; gap: 10px; margin-top: 8px; color: var(--muted); font-size: 11px; }
  .sizes figure { margin: 0; display: grid; justify-items: center; gap: 2px; white-space: nowrap; }
  .side { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .actions { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  :global(:root[data-motion="reduce"]) .dance { display: none; }
  .old { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 11.5px; }

  .group-label { font-size: 12px; font-weight: 600; margin-bottom: 4px; }
  .light { font-weight: 400; color: var(--muted); }

  .sides { display: flex; gap: 2px; border-bottom: 1px solid var(--border); }
  .sides button {
    padding: 7px 14px; background: none; color: var(--muted); font-weight: 650;
    border: 0; border-bottom: 2px solid transparent; border-radius: 0;
  }
  .sides button:hover { color: var(--text); }
  .sides button[aria-selected="true"] { color: var(--text); border-bottom-color: var(--accent); }
  .sides button:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; }
  .side-panel { display: flex; flex-direction: column; gap: 12px; }
  /* The trail's tile puts its saucer to the right of the tile, where the trail has room. */
  .trail-pic { display: block; margin-left: 27px; }
</style>

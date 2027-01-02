<script lang="ts">
  import type { ComponentProps } from "svelte";
  import Icon from "../../../src/lib/Icon.svelte";

  type Name = ComponentProps<typeof Icon>["name"];
  // A record, so svelte-check fails when `Icon` gains a name this sheet lacks.
  const all: Record<Name, true> = {
    apps: true, system: true, device: true, file: true, headphones: true, stage: true, check: true, ballot: true, list: true, heart: true,
    kick: true, copy: true, leave: true, upload: true, download: true, refresh: true, stop: true, close: true, skip: true, previous: true,
    playPause: true, play: true, pause: true, trash: true, warning: true, speaker: true, network: true, plus: true, minus: true, sliders: true, repeat: true,
    chevron: true, link: true, crown: true, external: true, library: true, search: true, favorites: true, queue: true, bookmark: true,
    gear: true, user: true, users: true, palette: true, chat: true, grip: true, info: true, lock: true,
  };
  let { size = 24, filled = false }: { size?: number; filled?: boolean } = $props();
</script>

<ul>
  {#each Object.keys(all) as name (name)}
    <li><Icon name={name as Name} {size} {filled} /><span class="muted">{name}</span></li>
  {/each}
</ul>

<style>
  ul { display: grid; grid-template-columns: repeat(auto-fill, minmax(96px, 1fr)); gap: 16px; margin: 0; padding: 0; list-style: none; width: min(720px, 90vw); }
  li { display: flex; flex-direction: column; align-items: center; gap: 6px; font-size: 12px; }
</style>

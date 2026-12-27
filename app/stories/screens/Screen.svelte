<script lang="ts">
  // The whole app on the mock backend. The stores are module singletons, so a second screen in one
  // frame would start from what the first one left. It reloads the frame instead.
  import { onDestroy, untrack } from "svelte";
  import App from "../../src/App.svelte";
  import { accentPatch, type AccentChoice } from "../../src/lib/settings";
  import { store } from "../../src/lib/store.svelte";
  import { reset } from "../tauri/backend";
  import { defaultWorld, type World } from "../fixtures/world";
  import type { Shade } from "../looks";

  let { world = defaultWorld, theme, accent }: { world?: () => World; theme: Shade; accent: AccentChoice } = $props();

  const frame = window as { screenMounted?: boolean };
  const stale = !!frame.screenMounted;
  frame.screenMounted = true;

  const looks = () => ({ theme, ...accentPatch(accent) });
  if (stale) {
    location.reload();
  } else {
    untrack(() => {
      const next = world();
      next.settings = { ...next.settings, ...looks() };
      reset(next);
    });
  }

  // A toolbar change saves as a pick in Settings does.
  let shown = untrack(() => JSON.stringify(looks()));
  $effect(() => {
    const patch = looks();
    if (JSON.stringify(patch) === shown) return;
    shown = JSON.stringify(patch);
    untrack(() => void store.saveSettings(patch));
  });

  // `App` leaves the album's colors on the root.
  onDestroy(() => {
    document.documentElement.removeAttribute("style");
    delete document.documentElement.dataset.mood;
  });
</script>

{#if !stale}<div class="screen"><App /></div>{/if}

<style>
  .screen { height: 100vh; }
</style>

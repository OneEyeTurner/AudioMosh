<script lang="ts">
  import { store } from "./store.svelte";
  import { LOOK_LABEL, isVisual, lookOf, lookPatch, nextLook } from "./visuals.ts";

  // The stage look's button: one press picks the next look. It shows the style's own icon, and a
  // visual's as the sun.
  const look = $derived(lookOf(store.settings));
  const style = $derived(isVisual(look) ? null : look);
  const label = $derived(`Stage visual: ${LOOK_LABEL[look]}`);
</script>

<button type="button" class="icon-btn style-btn" aria-label={label} title="{label}. Press for the next one." data-testid="stage-bars-style" onclick={() => void store.saveSettings(lookPatch(nextLook(look)))}>
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
    {#if style === "bars"}<path d="M3 13V8 M8 13V3 M13 13V6" />
    {:else if style === "mirror"}<path d="M3 10V6 M8 13V3 M13 11V5" />
    {:else if style === "peaks"}<path d="M3 13V9 M8 13V6 M13 13V10 M2 6h2 M7 3h2 M12 7h2" stroke-width="1.6" />
    {:else if style === "wave"}<path d="M1.5 9c2-5 3.5-5 5.5 0s3.5 5 5.5 0" />
    {:else}<circle cx="8" cy="8" r="2.5" stroke-width="1.8" /><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4" stroke-width="1.8" />{/if}
  </svg>
</button>

<style>
  .style-btn { flex: none; width: 26px; height: 22px; }
  .style-btn:focus-visible { outline-offset: 0; }
</style>

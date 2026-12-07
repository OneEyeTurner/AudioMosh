<script lang="ts">
  import { store } from "./store.svelte";
  import { installFor } from "./youtube";

  /** The per-OS commands for installing yt-dlp and Deno without AudioMosh. Nothing is run for the
   * user. */
  let { summary, open = $bindable(false) }: { summary: string; open?: boolean } = $props();
  const install = $derived(installFor(store.os));
</script>

<details class="hint" data-testid="queue-link-ytdlp" bind:open>
  <summary>{summary}</summary>
  <p>{install.lead}</p>
  {#each install.commands as c (c)}<code>{c}</code>{/each}
  <p>Then add the link again. Direct links to MP3, M4A, FLAC, Ogg Vorbis and WAV files work without it.</p>
</details>

<style>
  .hint { font-size: 12px; color: var(--muted); }
  .hint summary { cursor: pointer; width: fit-content; }
  .hint p { margin-top: 4px; }
  .hint code { font-family: var(--mono); display: block; width: fit-content; margin-top: 4px; padding: 2px 8px; border-radius: 6px; background: var(--bg); border: 1px solid var(--border); color: var(--text); user-select: all; }
</style>

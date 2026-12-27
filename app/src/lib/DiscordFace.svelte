<script lang="ts">
  // A Discord profile picture. Rust hands it over as image data, since the page may load no remote
  // image. Without one, the first letter of the name stands in, or a plain silhouette when there
  // is no name. The name is always written beside it, so screen readers skip it.
  import { initial } from "./account";

  let { picture, name = "", size = 32 }: { picture: string | null; name?: string; size?: number } = $props();

  /** Only image data: an `img` here never gets a remote URL, whatever the view holds. */
  const src = $derived(picture?.startsWith("data:image/") ? picture : null);
  /** A picture that does not draw. It is one picture's, so the next one gets its own try. */
  let broken = $state<string | null>(null);
  const letter = $derived(name.trim() ? initial(name) : "");
</script>

{#if src && src !== broken}
  <img class="face" {src} width={size} height={size} alt="" onerror={() => (broken = src)} />
{:else if letter}
  <span class="face none" style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.42}px" aria-hidden="true">{letter}</span>
{:else}
  <svg class="face none" width={size} height={size} viewBox="0 0 64 64" aria-hidden="true">
    <circle cx="32" cy="25" r="11" />
    <path d="M12 56c0-12 9-18 20-18s20 6 20 18z" />
  </svg>
{/if}

<style>
  .face { flex: none; display: block; border-radius: 50%; object-fit: cover; }
  .none { display: grid; place-items: center; background: var(--control); color: var(--text); fill: var(--muted); font-weight: 600; line-height: 1; }
</style>

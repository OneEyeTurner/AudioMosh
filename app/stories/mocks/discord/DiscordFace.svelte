<script lang="ts">
  // Stands in for a Discord profile picture: a disc with the name's first letter.
  let { name, size = 32 }: { name: string; size?: number } = $props();
  const hue = $derived([...name].reduce((sum, ch) => sum + ch.charCodeAt(0), 0) % 360);
</script>

<span class="face" style:--hue={hue} style:width="{size}px" style:height="{size}px" style:font-size="{Math.round(size * 0.42)}px" aria-hidden="true">{name.slice(0, 1)}</span>

<style>
  .face { flex: none; display: grid; place-items: center; border-radius: 50%; font-weight: 700; color: #fff; background: hsl(var(--hue) 45% 42%); }
</style>

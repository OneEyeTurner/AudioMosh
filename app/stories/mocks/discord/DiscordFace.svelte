<script lang="ts">
  // A Discord profile picture. The real one would come from Discord through Rust as image data,
  // since the page may load no remote image.
  import { PICTURES, type Pictured } from "./pictures";

  let { name, size = 32 }: { name: Pictured; size?: number } = $props();
</script>

<img class="face" src={PICTURES[name]} width={size} height={size} alt="" />

<style>
  .face { flex: none; display: block; border-radius: 50%; object-fit: cover; }
</style>

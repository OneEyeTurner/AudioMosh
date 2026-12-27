<script lang="ts">
  import Avatar from "../../../src/lib/Avatar.svelte";
  import { decode } from "../../../src/lib/look";
  import { avatar, look } from "../../fixtures/room";

  let { count = 24, size = 64 }: { count?: number; size?: number } = $props();
</script>

<div>
  {#each { length: count }, i}<Avatar look={decode(look(i), avatar(i))} {size} seed={i} />{/each}
</div>

<style>
  div { display: grid; grid-template-columns: repeat(6, auto); gap: 16px; }
</style>

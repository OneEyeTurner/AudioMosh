<script lang="ts">
  import Avatar from "../../../src/lib/Avatar.svelte";
  import PartsPanel from "../../../src/lib/PartsPanel.svelte";
  import { ALIEN_SIDE, decode, type Look } from "../../../src/lib/look";
  import { avatar, look as alien } from "../../fixtures/room";

  let look = $state<Look>(decode(alien(3), avatar(3)));
  let partKey = $state(ALIEN_SIDE.parts[0].key);
  let locked = $state<string[]>([]);
</script>

<div>
  <PartsPanel
    side={ALIEN_SIDE}
    {look}
    bind:partKey
    {locked}
    prefix="look"
    badgesFor={() => []}
    onpick={(next) => (look = next)}
    onlock={(part) => (locked = locked.includes(part.key) ? locked.filter((k) => k !== part.key) : [...locked, part.key])}
  >
    {#snippet pic(slot, id)}<Avatar look={{ ...look, [slot]: id }} size={44} />{/snippet}
  </PartsPanel>
</div>

<style>
  div { width: min(560px, 90vw); }
</style>

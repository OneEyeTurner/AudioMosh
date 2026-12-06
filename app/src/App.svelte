<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./lib/store.svelte";
  import Lobby from "./lib/Lobby.svelte";
  import Room from "./lib/Room.svelte";
  import Toasts from "./lib/Toasts.svelte";

  onMount(() => {
    const off = store.init();
    return () => void off.then((f) => f());
  });
</script>

{#if store.phase === "room" && store.view}<Room />{:else}<Lobby />{/if}
<Toasts />

<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember } from "./util";

  const v = $derived(store.view!);
  const kind = $derived(store.listen.kind);
  const soloKey = $derived(store.listen.kind === "solo" ? store.listen : store.soloPick);
  const soloSource = $derived(soloKey ? findMember(v, soloKey.member)?.sources.find((s) => s.id === soloKey.source) : undefined);
</script>

<div class="seg" role="group" aria-label="Listen mode">
  <button data-testid="listen-stage" aria-pressed={kind === "stage"} onclick={() => void store.chooseListen({ kind: "stage" })}>Stage</button>
  <button
    data-testid="listen-solo"
    aria-pressed={kind === "solo"}
    disabled={!soloSource}
    onclick={() => soloKey && void store.chooseListen({ kind: "solo", member: soloKey.member, source: soloKey.source })}
  >
    Solo
  </button>
  <button data-testid="listen-mix" aria-pressed={kind === "mix"} onclick={() => void store.chooseListen({ kind: "mix" })}>Mix</button>
</div>

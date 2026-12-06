<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import VolumeSlider from "./VolumeSlider.svelte";

  const v = $derived(store.view!);
  const kind = $derived(store.listen.kind);
  const soloKey = $derived(store.listen.kind === "solo" ? store.listen : store.soloPick);
  const soloOwner = $derived(soloKey ? findMember(v, soloKey.member) : undefined);
  const soloSource = $derived(soloOwner?.sources.find((s) => s.id === soloKey?.source));
  const others = $derived(v.members.filter((m) => m.idx !== v.me).flatMap((m) => m.sources.map((s) => ({ m, s }))));
</script>

<section class="card listen">
  <div class="top">
    <h2 class="card-title">Listen</h2>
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
  </div>
  {#if kind === "mix"}
    {#if others.length}
      <ul class="mixer">
        {#each others as { m, s } (`${m.idx}:${s.id}`)}
          <li><span class="who trunc"><bdi>{m.name}</bdi> <span class="muted">/ <bdi>{s.label}</bdi></span></span><VolumeSlider member={m.idx} source={s.id} label={`${m.name} ${s.label}`} /></li>
        {/each}
      </ul>
    {:else}<p class="muted">Nobody else is sharing yet.</p>{/if}
  {:else if kind === "stage"}
    <p class="muted">You hear what is on stage.</p>
  {:else}
    <p class="muted">You hear only {#if soloOwner && soloSource}<b class="solo-name"><bdi>{soloOwner.name}</bdi> / <bdi>{soloSource.label}</bdi></b>{:else}the solo source{/if}. Pick Stage to hear the room again.</p>
  {/if}
</section>

<style>
  .listen { padding: 14px 18px; display: flex; flex-direction: column; gap: 10px; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  .solo-name { color: var(--text); font-weight: 600; }
  .mixer { display: flex; flex-direction: column; gap: 6px; }
  .mixer li { display: grid; grid-template-columns: minmax(100px, 40%) 1fr; align-items: center; gap: 12px; }
</style>

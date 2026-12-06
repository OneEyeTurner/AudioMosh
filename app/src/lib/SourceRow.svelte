<script lang="ts">
  import type { MemberView, SourceView } from "./api";
  import { store } from "./store.svelte";
  import { sameKey } from "./util";
  import Icon from "./Icon.svelte";
  import VolumeSlider from "./VolumeSlider.svelte";

  let { member, source }: { member: MemberView; source: SourceView } = $props();

  const view = $derived(store.view!);
  const mine = $derived(member.idx === view.me);
  const onStage = $derived(sameKey(view.stage, member.idx, source.id));
  const myVote = $derived(view.members.find((m) => m.idx === view.me)?.vote);
  const voted = $derived(sameKey(myVote, member.idx, source.id));
  const solo = $derived(store.listen.kind === "solo" && store.listen.member === member.idx && store.listen.source === source.id);
  const mode = $derived(view.mode.kind);
  const showVolume = $derived(store.listen.kind !== "mix" && store.heard(member.idx, source.id));
</script>

<li class="source" class:stage={onStage} data-testid={`source-${member.idx}-${source.id}`}>
  <div class="line">
    <span class="kind" title={source.kind}><Icon name={source.kind} /></span>
    <span class="label trunc"><bdi>{source.label}</bdi></span>
    {#if onStage}<span class="sr-only">On stage</span>{/if}
    <span class="actions">
      {#if mode === "open"}
        <button class="icon-btn" data-testid={`stage-${member.idx}-${source.id}`} aria-label={`Put ${source.label} on stage`} title="Put on stage" disabled={onStage} onclick={() => void store.takeStage(member.idx, source.id)}><Icon name="stage" /></button>
      {:else if mode === "elected"}
        <button class="icon-btn" data-testid={`vote-${member.idx}-${source.id}`} aria-label={`Vote for ${source.label}`} title={voted ? "Remove vote" : "Vote"} aria-pressed={voted} onclick={() => void store.vote(member.idx, source.id)}><Icon name="check" /></button>
      {/if}
      {#if !mine}
        <button class="icon-btn" data-testid={`solo-${member.idx}-${source.id}`} aria-label={`Listen solo to ${source.label}`} title="Listen solo" aria-pressed={solo} onclick={() => void store.toggleSolo(member.idx, source.id)}><Icon name="solo" /></button>
      {/if}
    </span>
  </div>
  {#if showVolume}<div class="volline"><VolumeSlider member={member.idx} source={source.id} label={source.label} /></div>{/if}
</li>

<style>
  .source { padding: 4px 6px; border-radius: 8px; position: relative; }
  .source.stage { background: var(--live-soft); }
  .source.stage::before { content: ""; position: absolute; left: 0; top: 6px; bottom: 6px; width: 3px; border-radius: 2px; background: var(--live); }
  .line { display: flex; align-items: center; gap: 8px; min-height: 30px; }
  .kind { color: var(--muted); display: inline-grid; flex: none; }
  .stage .kind { color: var(--accent-text); }
  .label { flex: 1; font-size: 13px; }
  .actions { display: inline-flex; gap: 2px; flex: none; }
  .volline { display: flex; padding: 0 0 4px 24px; }
</style>

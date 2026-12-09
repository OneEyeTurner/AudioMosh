<script lang="ts">
  import type { MemberView, SourceView } from "./api";
  import { store } from "./store.svelte";
  import { QUEUE_SOURCE, sameKey } from "./util";
  import Icon from "./Icon.svelte";
  import VolumeSlider from "./VolumeSlider.svelte";

  let { member, source, next }: { member: MemberView; source: SourceView; next?: string } = $props();

  const view = $derived(store.view!);
  const mine = $derived(member.idx === view.me);
  const published = $derived(member.sources.some((s) => s.id === source.id));
  const onStage = $derived(sameKey(view.stage, member.idx, source.id));
  const queue = $derived(source.id === QUEUE_SOURCE);
  // Nobody can start a queue whose owner is away, so the host refuses it.
  const awayQueue = $derived(queue && member.away);
  const stageName = $derived(!queue ? `Put ${source.label} on stage` : mine ? "Put your queue on stage" : `Put ${member.name}'s queue on stage`);
  const voteName = $derived(!queue ? `Vote for ${source.label}` : mine ? "Vote for your queue" : `Vote for ${member.name}'s queue`);
  const awayTitle = $derived(`${member.name} is away`);
  const myVote = $derived(view.members.find((m) => m.idx === view.me)?.vote);
  const voted = $derived(sameKey(myVote, member.idx, source.id));
  const solo = $derived(store.listen.kind === "solo" && store.listen.member === member.idx && store.listen.source === source.id);
  const mode = $derived(view.mode.kind);
  const votes = $derived(view.members.filter((m) => sameKey(m.vote, member.idx, source.id)).length);
  // A source you hear has its volume here, so Mix shows one on every row.
  const showVolume = $derived(published && store.heard(member.idx, source.id));
  // What the share's player plays or holds paused, if its owner shows it.
  const song = $derived(store.songFor({ member: member.idx, source: source.id }));
</script>

<li class="source" class:stage={onStage} data-testid={`source-${member.idx}-${source.id}`}>
  <div class="line">
    <span class="kind" title={source.kind}><Icon name={source.kind} /></span>
    <span class="label trunc"><bdi>{source.label}</bdi></span>
    {#if onStage}<span class="sr-only">On stage</span>{/if}
    <span class="actions">
      {#if mode === "open"}
        <button class="icon-btn" data-testid={`stage-${member.idx}-${source.id}`} aria-label={stageName} title={awayQueue ? awayTitle : "Put on stage"} disabled={onStage || awayQueue} onclick={() => void store.takeStage(member.idx, source.id)}><Icon name="stage" /></button>
      {:else if mode === "elected"}
        <span class="votes num" class:none={!votes} data-testid={`tally-${member.idx}-${source.id}`}>{votes}<span class="sr-only">{votes === 1 ? " vote" : " votes"}</span></span>
        <button class="icon-btn" data-testid={`vote-${member.idx}-${source.id}`} aria-label={voteName} title={awayQueue ? awayTitle : voted ? "Remove vote" : "Vote"} aria-pressed={voted} disabled={awayQueue && !voted} onclick={() => void store.vote(member.idx, source.id)}><Icon name="check" /></button>
      {/if}
      {#if !mine && published}
        <button class="icon-btn" data-testid={`solo-${member.idx}-${source.id}`} aria-label={`Listen solo to ${source.label}`} title="Listen solo" aria-pressed={solo} onclick={() => void store.toggleSolo(member.idx, source.id)}><Icon name="solo" /></button>
      {/if}
    </span>
  </div>
  {#if song}
    <div class="songline" data-testid={`source-song-${member.idx}-${source.id}`}>
      {#if song.art}<img class="art" class:art-paused={song.paused} src={song.art} alt="" width="28" height="28" />{/if}
      <span class="song trunc" class:muted={song.paused}><bdi>{song.title}</bdi>{#if song.artist}{" · "}<bdi>{song.artist}</bdi>{/if}</span>
      {#if song.paused}<span class="chip chip-paused" data-testid={`source-paused-${member.idx}-${source.id}`}>Paused</span>{/if}
    </div>
  {/if}
  {#if next}
    <div class="songline" data-testid={`source-next-${member.idx}-${source.id}`}><span class="song trunc muted">Next: <bdi>{next}</bdi></span></div>
  {/if}
  {#if showVolume}<div class="volline"><VolumeSlider member={member.idx} source={source.id} label={`${member.name} ${source.label}`} /></div>{/if}
</li>

<style>
  .source { padding: 4px 6px; border-radius: 8px; position: relative; }
  .source.stage { background: var(--live-soft); }
  .source.stage::before { content: ""; position: absolute; left: 0; top: 6px; bottom: 6px; width: 3px; border-radius: 2px; background: var(--live); }
  .line { display: flex; align-items: center; gap: 8px; min-height: 30px; }
  .kind { color: var(--muted); display: inline-grid; flex: none; }
  .stage .kind { color: var(--accent-text); }
  .label { flex: 1; font-size: 13px; }
  .actions { display: inline-flex; align-items: center; gap: 2px; flex: none; }
  .votes { min-width: 2ch; padding-right: 4px; text-align: right; font-size: 13px; font-weight: 600; }
  .votes.none { color: var(--muted); font-weight: 400; }
  .volline { display: flex; padding: 0 0 4px 24px; }
  .songline { display: flex; align-items: center; gap: 8px; padding: 0 0 4px 24px; min-width: 0; }
  .songline .art { width: 28px; height: 28px; flex: none; border-radius: 4px; object-fit: cover; background: var(--surface-2); }
  .song { flex: 1; min-width: 0; font-size: 12px; }
  .songline .chip { flex: none; }
</style>

<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember, fmtDuration, fmtTurn, sameKey } from "./util";
  import { vars } from "./actions";
  import Icon from "./Icon.svelte";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  const streams = $derived(v.members.flatMap((m) => m.sources.map((s) => ({ m, s, key: { member: m.idx, source: s.id } }))));
  const tallies = $derived(
    streams
      .map((x) => ({ ...x, votes: v.members.filter((o) => sameKey(o.vote, x.m.idx, x.s.id)).length }))
      .sort((a, b) => b.votes - a.votes),
  );
  const maxVotes = $derived(Math.max(1, ...tallies.map((t) => t.votes)));
  const publishers = $derived(v.members.filter((m) => m.sources.length));
</script>

<section class="card panel" data-testid="mode-panel" data-mode={mode.kind}>
  {#if mode.kind === "open"}
    <h2 class="card-title">Open</h2>
    <p>Anyone can take the stage. Press <Icon name="stage" size={13} /> on any source.</p>
  {:else if mode.kind === "elected"}
    <h2 class="card-title">Elected</h2>
    <p class="muted">Each member has one vote. The most voted source takes the stage.</p>
    {#if tallies.length}
      <ul class="tallies">
        {#each tallies as t (`${t.m.idx}:${t.s.id}`)}
          <li class:lead={t.votes > 0 && sameKey(v.stage, t.m.idx, t.s.id)}>
            <span class="who trunc"><bdi>{t.m.name}</bdi> <span class="muted">/ <bdi>{t.s.label}</bdi></span></span>
            <span class="bar"><i class="fill" use:vars={{ "--w": `${(t.votes / maxVotes) * 100}%` }}></i></span>
            <b class="num" data-testid={`tally-${t.m.idx}-${t.s.id}`}>{t.votes}</b>
          </li>
        {/each}
      </ul>
    {:else}<p class="muted">Nothing to vote on yet.</p>{/if}
  {:else if mode.kind === "roundRobin"}
    <h2 class="card-title">Round robin</h2>
    <p>The stage moves to the next member every <b class="num">{fmtTurn(mode.turnMs)}</b>.</p>
    {#if publishers.length}
      <ol class="order">
        {#each publishers as m, i (m.idx)}
          <li class:current={v.stage?.member === m.idx}>
            <span class="n num">{i + 1}</span>
            <span class="trunc"><bdi>{m.name}</bdi></span>
            {#if v.stage?.member === m.idx}<span class="chip chip-you">On stage</span>{/if}
          </li>
        {/each}
      </ol>
    {:else}<p class="muted">Nobody is sharing yet.</p>{/if}
  {:else}
    <div class="qhead">
      <h2 class="card-title">Queue</h2>
      <button class="btn btn-sm" data-testid="queue-skip" disabled={!v.queue.length} onclick={() => void store.intent({ kind: "skip" })}><Icon name="skip" size={14} />Skip</button>
    </div>
    {#if v.queue.length}
      <ol class="queue">
        {#each v.queue as q, i (q.id)}
          <li class:current={i === 0}>
            <span class="n num">{i + 1}</span>
            <span class="title trunc"><bdi>{q.title}</bdi></span>
            <span class="muted trunc owner"><bdi>{findMember(v, q.owner)?.name ?? "?"}</bdi></span>
            <span class="num muted dur">{fmtDuration(q.durationMs)}</span>
            {#if q.owner === v.me}
              <button class="icon-btn" data-testid={`queue-remove-${q.id}`} aria-label={`Remove ${q.title} from the queue`} title="Remove" onclick={() => void store.intent({ kind: "removeQueued", id: q.id })}><Icon name="trash" /></button>
            {/if}
          </li>
        {/each}
      </ol>
    {:else}<p class="muted">The queue is empty.</p>{/if}
  {/if}
</section>

<style>
  .panel { padding: 14px 18px; display: flex; flex-direction: column; gap: 10px; }
  .panel p :global(svg) { vertical-align: -2px; }
  .tallies, .order, .queue { display: flex; flex-direction: column; gap: 4px; }
  .tallies li { display: grid; grid-template-columns: minmax(0, 1fr) 90px 2ch; align-items: center; gap: 12px; padding: 4px 8px; border-radius: 8px; }
  .tallies li.lead, .order li.current, .queue li.current { background: var(--live-soft); }
  .bar { height: 6px; background: var(--border); border-radius: 3px; overflow: hidden; }
  .fill { display: block; width: var(--w, 0); height: 100%; background: var(--live); border-radius: 3px; }
  .order li, .queue li { display: flex; align-items: center; gap: 10px; padding: 4px 8px; border-radius: 8px; }
  .n { color: var(--muted); width: 2ch; text-align: right; flex: none; }
  .title { flex: 1; font-weight: 500; }
  .owner { max-width: 28%; font-size: 13px; }
  .dur { font-size: 13px; }
  .qhead { display: flex; align-items: center; justify-content: space-between; }
</style>

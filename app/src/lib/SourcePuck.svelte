<script lang="ts">
  import type { Row } from "./ready";
  import { store } from "./store.svelte";
  import { puckMark, puckName } from "./puck";
  import { decode } from "./look";
  import { AIM } from "./lasers";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";
  import RowPlay from "./RowPlay.svelte";

  // A source folded to a puck: its cover, its alien, a name, the mode's mark and its one button. The puck itself
  // unfolds the list and marks its row.
  let { row, show, won = false }: { row: Row; show: () => void; won?: boolean } = $props();

  const view = $derived(store.view!);
  const member = $derived(view.members.find((m) => m.idx === row.member)!);
  const share = $derived(member.sources.find((s) => s.id === row.source));
  const mine = $derived(member.idx === view.me);
  const kind = $derived(share?.kind ?? "file");
  const label = $derived(share?.label ?? "");
  const song = $derived(row.queue ? undefined : store.songFor({ member: row.member, source: row.source }));
  const mark = $derived(puckMark(row));
  const name = $derived(puckName(member.name, mine, row.queue, label));
  const markId = $derived(`puck-mark-${row.member}-${row.source}`);
  const tip = $derived(
    row.queue ? `${member.name}: ${row.tracks.length} queued` : song ? `${member.name}: ${song.title} on ${label}` : `${member.name}: ${label}`,
  );
</script>

<li class="puck" class:won class:stage={row.state === "stage"} class:next={row.state === "next"} class:mine data-aim={AIM.source(row.member, row.source)}>
  <button class="face" data-testid={`puck-${row.member}-${row.source}`} aria-label={name} aria-describedby={mark ? markId : undefined} title={tip} onclick={show}>
    <span class="pa">
      {#if song?.art}
        <img class="cover" class:art-paused={song.paused} src={song.art} alt="" width="30" height="30" />
      {:else}
        <span class="cover tile" class:qtile={row.queue}><Icon name={row.queue ? "file" : kind} size={14} /></span>
      {/if}
      <span class="alien"><Avatar look={decode(member.look, member.avatar)} size={16} seed={member.idx} /></span>
    </span>
    <span class="pn trunc" aria-hidden="true"><bdi>{member.name}</bdi></span>
    {#if mark}
      <span class="pm" class:hot={row.state === "stage" || row.state === "next" || row.starting} id={markId}>
        {#if row.state === "stage" && !row.starting}<span class="eq" aria-hidden="true"><i></i><i></i><i></i></span>{:else}<span aria-hidden="true" class="num">{mark.text}</span>{/if}
        <span class="sr-only">{mark.sr}</span>
      </span>
    {/if}
  </button>
  <span class="act"><RowPlay {row} size={13} /></span>
</li>

<style>
  .puck {
    display: inline-flex; align-items: center; gap: 2px; flex: none; min-height: 40px; padding: 4px 6px 4px 5px; border-radius: 999px;
    background: var(--surface-2); border: 1px solid transparent; scroll-snap-align: start;
  }
  .puck:hover { border-color: var(--hairline); }
  .puck.mine { background: color-mix(in srgb, var(--surface-2) 88%, var(--accent)); }
  .puck.stage { background: linear-gradient(var(--surface-2), var(--surface-2)) padding-box, var(--live) border-box; }
  .puck.next { border-color: color-mix(in srgb, var(--accent) 55%, transparent); border-style: dashed; }
  .puck.won { animation: won 1.1s ease-out; }
  @keyframes won { from { box-shadow: 0 0 0 0 color-mix(in srgb, var(--accent) 70%, transparent); } to { box-shadow: 0 0 0 12px transparent; } }
  :global(:root[data-motion="reduce"]) .puck.won { outline: 2px solid var(--accent); outline-offset: 2px; }
  .face { display: inline-flex; align-items: center; gap: 7px; min-width: 0; padding: 0; border: 0; border-radius: 999px; background: transparent; color: var(--text); text-align: left; cursor: pointer; }
  .pa { position: relative; width: 30px; height: 30px; flex: none; }
  .cover { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 8px; object-fit: cover; background: var(--surface); }
  .tile { color: var(--muted); border: 1px solid var(--hairline); box-sizing: border-box; }
  .qtile { color: var(--accent-text); border-color: color-mix(in srgb, var(--accent) 45%, transparent); background: color-mix(in srgb, var(--accent) 22%, var(--surface)); }
  .alien { position: absolute; right: -6px; bottom: -5px; display: inline-grid; border-radius: 50%; box-shadow: 0 0 0 2px var(--surface-2); }
  .pn { font-size: 12.5px; font-weight: 600; max-width: 9ch; margin-left: 2px; }
  .pm { font-size: 11.5px; color: var(--muted); display: inline-flex; align-items: center; }
  .pm.hot { color: var(--accent-text); font-weight: 600; }
  .eq { display: inline-flex; align-items: flex-end; gap: 1.5px; height: 9px; }
  .eq i { width: 2px; background: currentColor; border-radius: 1px; height: 4px; animation: eq 0.9s ease-in-out infinite alternate; }
  .eq i:nth-child(2) { animation-delay: -0.3s; }
  .eq i:nth-child(3) { animation-delay: -0.6s; }
  @keyframes eq { from { height: 2px; } to { height: 9px; } }
  .act { display: inline-flex; align-items: center; margin-left: 4px; }
  .act :global(.icon-btn) { width: 28px; height: 28px; }
</style>

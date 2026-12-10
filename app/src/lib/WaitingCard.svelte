<script lang="ts">
  import type { Row } from "./ready";
  import { store } from "./store.svelte";
  import { decode } from "./look";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";

  // What the mode cannot play now: one dashed card at the list's end, in place of a row each.
  let { rows, title }: { rows: Row[]; title: string } = $props();
  const SHOWN = 4;
  const view = $derived(store.view!);
  const items = $derived(
    rows.slice(0, SHOWN).map((r) => {
      const m = view.members.find((x) => x.idx === r.member)!;
      const share = m.sources.find((s) => s.id === r.source);
      return { key: `${r.member}:${r.source}`, m, kind: share?.kind ?? "file", label: share?.label ?? "" };
    }),
  );
</script>

<li class="waiting" data-testid="waiting-card">
  <h3>{title}</h3>
  <ul aria-label="Waiting sources">
    {#each items as it (it.key)}
      <li class="item" data-testid={`waiting-${it.key.replace(":", "-")}`}>
        <Avatar look={decode(it.m.look, it.m.avatar)} size={16} seed={it.m.idx} />
        <span class="name"><bdi>{it.m.name}</bdi>{it.m.idx === view.me ? " (you)" : ""}</span>
        <Icon name={it.kind} size={12} />
        <span class="trunc"><bdi>{it.label}</bdi></span>
      </li>
    {/each}
    {#if rows.length > SHOWN}<li class="item">+{rows.length - SHOWN} more</li>{/if}
  </ul>
</li>

<style>
  .waiting { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 16px; padding: 8px 12px; border-radius: 12px; border: 1px dashed var(--hairline); background: transparent; }
  h3 { font-size: 11.5px; font-weight: 600; color: var(--muted); }
  ul { display: flex; flex-wrap: wrap; gap: 6px 16px; min-width: 0; }
  .item { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); min-width: 0; }
  .item :global(svg) { flex: none; }
  .name { color: var(--text); font-weight: 600; }
</style>

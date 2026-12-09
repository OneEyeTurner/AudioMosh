<script lang="ts">
  // A row of slots, one `<li>` per slot in play order: the one place a round is drawn, for the round
  // bar and for the sequencer's lanes. 1 px gaps the card shows through, at every width.
  import type { Played } from "./api";
  import { store } from "./store.svelte";
  import { memberColor } from "./avatar";
  import { findMember } from "./util";
  import { MARK_PATH, letter, slotLabel, slotsOf } from "./turns";
  import { BAR_SLOTS } from "./sequencer";

  interface Props {
    /** The round's blocks in play order. */
    played: Played[];
    /** The block on stage: `turns.at` while a turn plays, null for a past round or an empty stage. */
    at: number | null;
    /** Names the list for screen readers. */
    label: string;
    /** `bar` is the thin round bar; `lane` the sequencer's taller lane, with each block's letter. */
    size: "bar" | "lane";
  }
  let { played, at, label, size }: Props = $props();

  const view = $derived(store.view);
  const slots = $derived(slotsOf(played, at));
  const order = $derived(view?.turns?.order ?? []);
  const name = (m: number) => findMember(view, m)?.name ?? "a member";
</script>

<ol class="slots {size}" aria-label={label} style:--n={slots.length} style:--cols={BAR_SLOTS} data-testid="turn-slots">
  {#each slots as s (s.place)}
    {@const text = slotLabel(s, slots.length, name)}
    <li class="slot {s.state}" style:--c={memberColor(view, s.member)} aria-label={text} title={text}>
      {#if s.mark || s.state === "now"}
        <span class="glyph g-{s.mark ?? 'now'}" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" focusable="false"><path d={MARK_PATH[s.mark ?? "now"]} /></svg>
        </span>
      {/if}
      {#if size === "lane" && s.first}<span class="letter" aria-hidden="true">{s.member === null ? "" : letter(s.member, order)}</span>{/if}
    </li>
  {/each}
</ol>

<style>
  .slots { display: grid; grid-template-columns: repeat(var(--n), minmax(0, 1fr)); gap: 1px; height: 26px; margin: 0; padding: 0; list-style: none; }
  /* A lane lines up with the sequencer's row: bars of 16 slots, one line each. */
  .slots.lane { grid-template-columns: repeat(var(--cols), minmax(0, 1fr)); grid-auto-rows: 44px; height: auto; }
  .slot { position: relative; display: grid; place-items: center; min-width: 0; color: var(--text); background: color-mix(in srgb, var(--c) 20%, var(--surface-2)); }
  .slot.done { background: color-mix(in srgb, var(--c) 62%, var(--surface-2)); }
  .slot.now { z-index: 2; background: var(--c); box-shadow: 0 0 0 2px var(--text), 0 0 12px color-mix(in srgb, var(--c) 80%, transparent); animation: now 1.6s ease-in-out infinite; }
  @keyframes now { 50% { box-shadow: 0 0 0 2px var(--text), 0 0 2px transparent; } }
  /* Under reduced motion the stage slot keeps its outline and stands still. */
  @media (prefers-reduced-motion: reduce) { .slot.now { animation: none; box-shadow: 0 0 0 2px var(--text); } }
  :global(:root[data-motion="reduce"]) .slot.now { animation: none; box-shadow: 0 0 0 2px var(--text); }
  .slots > :first-child { border-top-left-radius: 6px; border-bottom-left-radius: 6px; }
  .slots > :last-child { border-top-right-radius: 6px; border-bottom-right-radius: 6px; }

  .glyph { display: grid; place-items: center; width: min(14px, 86%); aspect-ratio: 1; border-radius: 50%; overflow: hidden; background: color-mix(in srgb, var(--surface) 82%, transparent); color: var(--mc, var(--text)); }
  .glyph svg { width: 72%; height: 72%; }
  .g-ended { --mc: var(--green-text); }
  .g-skipped, .g-paused, .g-dropped { --mc: var(--amber-text); }
  .g-absent { --mc: var(--muted); }
  .g-cut, .g-limit, .g-stopped, .g-left { --mc: var(--red-text); }
  .g-passed { --mc: var(--accent-text); }
  .g-now { --mc: #fff; background: none; }

  .letter { font-size: 12px; font-weight: 700; color: color-mix(in srgb, var(--c) 40%, var(--text)); }
  .lane .letter { position: absolute; top: 2px; left: 4px; line-height: 1; }
  .lane .glyph { width: min(16px, 86%); }
</style>

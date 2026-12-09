<script lang="ts">
  // Round robin's status line: a Round badge, who is on turn with how far it has run, who is next,
  // and a note while a saved sequence waits. One line at every width: a name past 8em ends in an
  // ellipsis, and the note, then Next's name, give way first.
  import type { TurnsView } from "./api";
  import { store } from "./store.svelte";
  import { SKIN_RGB, safe } from "./avatar";
  import { findMember } from "./util";
  import { IDLE_LINE, PENDING_LINE, pips, statusSentence, timeLeft, timePct, turnWords } from "./turns";
  import { turnClock } from "./turnclock.svelte";
  import Avatar from "./Avatar.svelte";

  let { turns }: { turns: TurnsView } = $props();

  const timed = $derived(turns.rule.slot.kind === "time");
  const clock = turnClock(() => timed && !turns.finishing && turns.onStage !== null);
  const left = $derived(timeLeft(turns, store.viewAt, clock.now));
  const now = $derived(turns.idle || turns.onStage === null ? undefined : findMember(store.view, turns.onStage));
  const next = $derived(turns.nextUp === null ? undefined : findMember(store.view, turns.nextUp));
  const colour = (m: { avatar: Parameters<typeof safe>[0] } | undefined) => (m ? SKIN_RGB[safe(m.avatar).skin] : "var(--muted)");
  const sentence = $derived(statusSentence(turns, now?.name ?? null, next?.name ?? null, left));
</script>

<p class="rstat" data-testid="rr-status">
  <span class="sr-only">{sentence}</span>
  <span class="badge num" aria-hidden="true">Round {turns.round}</span>
  {#if now}
    <span class="pill now" style:--c={colour(now)} aria-hidden="true">
      <small>Now</small>
      <Avatar avatar={now.avatar} size={20} seed={now.idx} />
      <b><span class="nm" title={now.name}><bdi>{now.name}</bdi></span>'s turn</b>
      <span class="words num" data-testid="rr-words">{turnWords(turns, left)}</span>
      {#if timed}
        <span class="tbar"><i style:width={`${timePct(turns, left)}%`}></i></span>
      {:else}
        <span class="pips">{#each pips(turns) as p, i (i)}<i class={p}></i>{/each}</span>
      {/if}
    </span>
    {#if next}
      <span class="pill next" style:--c={colour(next)} aria-hidden="true">
        <small>Next</small>
        <Avatar avatar={next.avatar} size={18} seed={next.idx} />
        <b><span class="nm" title={next.name}><bdi>{next.name}</bdi></span></b>
      </span>
    {/if}
    {#if turns.next}<span class="note" title={PENDING_LINE} aria-hidden="true">{PENDING_LINE}</span>{/if}
  {:else}
    <span class="idle" aria-hidden="true">{IDLE_LINE}</span>
  {/if}
</p>

<style>
  .rstat { display: flex; align-items: center; flex-wrap: nowrap; gap: 6px 10px; min-width: 0; margin: 0; font-size: 13px; color: var(--muted); }
  .rstat > * { flex: none; }
  .rstat > .next, .rstat > .idle { flex: 0 1 auto; min-width: 0; }
  .rstat > .idle { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* A zero basis: the note fills only the room left, so it gives way before Next's name shrinks. */
  .rstat > .note { flex: 1 1 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11.5px; color: var(--accent-text); }
  .badge {
    display: inline-flex; align-items: center; height: 22px; padding: 0 8px; border-radius: 999px; font-size: 11.5px; font-weight: 700;
    color: var(--accent-text); background: color-mix(in srgb, var(--accent) 16%, transparent); border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
  }
  .pill {
    display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 10px 0 4px; border-radius: 9px; white-space: nowrap;
    border: 1px solid color-mix(in srgb, var(--c) 45%, var(--border)); background: color-mix(in srgb, var(--c) 10%, var(--surface));
    color: color-mix(in srgb, var(--c) 60%, var(--text));
  }
  .pill small { font-size: 9.5px; font-weight: 800; letter-spacing: 0.08em; text-transform: uppercase; padding: 2px 5px; border-radius: 5px; background: color-mix(in srgb, var(--c) 30%, transparent); color: var(--text); }
  .pill :global(svg) { flex: none; border-radius: 50%; }
  .pill b { display: flex; min-width: 0; font-weight: 650; }
  .pill.next { opacity: 0.85; min-width: 0; }
  .nm { display: inline-block; max-width: 8em; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; vertical-align: bottom; }
  .pips { display: inline-flex; gap: 3px; }
  .pips i { width: 7px; height: 7px; border-radius: 50%; border: 1.5px solid currentColor; opacity: 0.7; }
  .pips i.on { background: currentColor; opacity: 1; }
  .pips i.cur { border-color: var(--text); opacity: 1; }
  .tbar { display: inline-block; width: 56px; height: 5px; border-radius: 3px; background: var(--surface-2); overflow: hidden; }
  .tbar i { display: block; height: 100%; background: currentColor; }
</style>

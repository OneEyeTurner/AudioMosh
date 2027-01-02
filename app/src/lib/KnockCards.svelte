<script lang="ts">
  import { untrack } from "svelte";
  import { store } from "./store.svelte";
  import { CROWDED_OUT_SAID, crowdedOutLine, linkName, type KnockUi } from "./invites";
  import { clock } from "./invite";

  let box = $state<HTMLElement>();
  // A screen reader hears each new knock once.
  let heard = new Set<number>();
  let said = $state("");
  $effect(() => {
    const fresh = store.gate.knocks.filter((k) => !heard.has(k.id));
    heard = new Set(store.gate.knocks.map((k) => k.id));
    // A trailing no-break space alternates, so the same words twice still count as a change.
    if (!fresh.length) return;
    const was = untrack(() => said);
    said = fresh.map((k) => `${k.name} wants to join.`).join(" ") + (was.endsWith("\u00a0") ? "" : "\u00a0");
  });
  const crowded = $derived(store.cards.length ? crowdedOutLine(store.gate.crowdedOut) : null);
  // A card that goes takes the focus with it, so the focus moves to the next card's Admit, or the
  // one before when it was the last. A card that left no place behind sends it to Copy invite.
  let focused: number | null = null;
  $effect.pre(() => {
    void store.cards;
    const card = document.activeElement?.closest<HTMLElement>("[data-card]");
    focused = card && box?.contains(card) ? Number(card.dataset.card) : null;
  });
  $effect(() => {
    const cards = store.cards;
    const at = document.activeElement;
    if (focused === null || (at && at !== document.body && !at.closest("[inert]"))) return;
    const i = cards.findIndex((c) => c.id === focused);
    const live = (c: (typeof cards)[number]) => c.knock !== null;
    const next = i < 0 ? undefined : (cards.slice(i + 1).find(live) ?? cards.slice(0, i).reverse().find(live));
    const button = next ? box?.querySelector<HTMLElement>(`[data-testid="knock-admit-${next.id}"]`) : null;
    (button ?? document.querySelector<HTMLElement>('[data-testid="copy-invite"]'))?.focus();
  });
</script>

<p class="sr-only" role="status" aria-live="polite" data-testid="knock-said">{said}</p>
<p class="sr-only" role="status" aria-live="polite" data-testid="knock-crowded-said">{crowded ? CROWDED_OUT_SAID : ""}</p>

{#snippet card(k: KnockUi, live: boolean)}
  <div class="knock card" data-card={k.id} class:gone={!live} role={live ? "group" : undefined} aria-label={live ? `${k.name} wants to join` : undefined} aria-hidden={live ? undefined : "true"} inert={!live} data-testid={live ? `knock-${k.id}` : undefined}>
    <p><b><bdi>{k.name}</bdi></b> wants to join · device <code class="mono" data-testid={live ? `knock-device-${k.id}` : undefined}>{k.device}</code> · <bdi data-testid={live ? `knock-via-${k.id}` : undefined}>{k.friend !== null ? `Discord friend ${k.friend}` : linkName(k.inviteLabel, k.inviteCreatedMs, clock)}</bdi></p>
    {#if k.kickedBefore || k.sameName}
      <p class="flags">
        {#if k.kickedBefore}<span class="chip warn" data-testid={live ? `knock-kicked-${k.id}` : undefined}>was kicked</span>{/if}
        {#if k.sameName}<span class="chip warn" data-testid={live ? `knock-same-${k.id}` : undefined}>same name as someone else</span>{/if}
      </p>
    {/if}
    <div class="row">
      <button class="btn btn-sm btn-primary" data-testid={live ? `knock-admit-${k.id}` : undefined} onclick={() => store.admitKnock(k.id)}>Admit</button>
      <button class="btn btn-sm" data-testid={live ? `knock-deny-${k.id}` : undefined} onclick={() => store.denyKnock(k.id)}>Deny</button>
      {#if k.invite !== null}
        {@const invite = k.invite}
        <button class="btn btn-sm btn-danger" data-testid={live ? `knock-off-${k.id}` : undefined} onclick={() => store.turnOffKnockLink(invite)}>Turn off this link</button>
      {/if}
    </div>
  </div>
{/snippet}

{#if store.cards.length}
  <section class="knocks" aria-label="People asking to join" data-testid="knock-cards">
    <div class="list" bind:this={box}>
      {#each store.cards as c (c.id)}
        {@const k = c.knock ?? c.was}
        {#if k}{@render card(k, c.knock !== null)}{/if}
      {/each}
    </div>
    {#if crowded}<p class="crowded" data-testid="knock-crowded">{crowded}</p>{/if}
  </section>
{/if}

<style>
  /* The window does not scroll, so a long list scrolls in about half of it and the room stays in view. At the
     window's default size the fifth card shows its edge, so the host sees that there are more. */
  .knocks { display: flex; flex-direction: column; max-height: 55%; border-bottom: 1px solid var(--border); background: var(--surface); }
  .list { display: flex; flex-direction: column; gap: 8px; min-height: 0; overflow-y: auto; padding: 10px 16px; }
  /* Below the list, so the cards stay where they are when it appears. */
  .crowded { flex: none; margin: 0; padding: 8px 16px; border-top: 1px solid var(--border); font-size: 12px; color: var(--muted); }
  .knock { display: flex; flex-direction: column; gap: 8px; padding: 10px 12px; border: 1px solid var(--accent); font-size: 13px; }
  .knock p { margin: 0; }
  .knock code { white-space: nowrap; }
  .gone { visibility: hidden; }
  .flags { display: flex; gap: 6px; flex-wrap: wrap; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .warn { color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
</style>

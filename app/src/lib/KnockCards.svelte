<script lang="ts">
  import { store } from "./store.svelte";
  import { linkName, type KnockUi } from "./invites";
  import { clock } from "./invite";

  let box = $state<HTMLElement>();
  // A screen reader hears each new knock once.
  let heard = new Set<number>();
  let said = $state("");
  $effect(() => {
    const fresh = store.gate.knocks.filter((k) => !heard.has(k.id));
    heard = new Set(store.gate.knocks.map((k) => k.id));
    if (fresh.length) said = fresh.map((k) => `${k.name} wants to join.`).join(" ");
  });
  // A card that goes takes the focus with it, so the focus moves to the next card's Admit.
  let hadFocus = false;
  $effect.pre(() => {
    void store.cards;
    hadFocus = !!box?.contains(document.activeElement);
  });
  $effect(() => {
    void store.cards;
    const at = document.activeElement;
    if (!hadFocus || (at && at !== document.body && !at.closest("[inert]"))) return;
    const next = box?.querySelector<HTMLElement>('[data-testid^="knock-admit-"]') ?? document.querySelector<HTMLElement>('[data-testid="copy-invite"]');
    next?.focus();
  });
</script>

<p class="sr-only" role="status" aria-live="polite" data-testid="knock-said">{said}</p>

{#snippet card(k: KnockUi, live: boolean)}
  <div class="knock card" class:gone={!live} role={live ? "group" : undefined} aria-label={live ? `${k.name} wants to join` : undefined} aria-hidden={live ? undefined : "true"} inert={!live} data-testid={live ? `knock-${k.id}` : undefined}>
    <p><b><bdi>{k.name}</bdi></b> wants to join · device <code class="mono" data-testid={live ? `knock-device-${k.id}` : undefined}>{k.device}</code> · <bdi>{linkName(k.inviteLabel, k.inviteCreatedMs, clock)}</bdi></p>
    {#if k.kickedBefore || k.sameName}
      <p class="flags">
        {#if k.kickedBefore}<span class="chip warn" data-testid={live ? `knock-kicked-${k.id}` : undefined}>was kicked</span>{/if}
        {#if k.sameName}<span class="chip warn" data-testid={live ? `knock-same-${k.id}` : undefined}>same name as someone else</span>{/if}
      </p>
    {/if}
    <div class="row">
      <button class="btn btn-sm btn-primary" data-testid={live ? `knock-admit-${k.id}` : undefined} onclick={() => store.admitKnock(k.id)}>Admit</button>
      <button class="btn btn-sm" data-testid={live ? `knock-deny-${k.id}` : undefined} onclick={() => store.denyKnock(k.id)}>Deny</button>
      <button class="btn btn-sm btn-danger" data-testid={live ? `knock-off-${k.id}` : undefined} onclick={() => store.turnOffKnockLink(k.invite)}>Turn off this link</button>
    </div>
  </div>
{/snippet}

{#if store.cards.length}
  <section class="knocks" aria-label="People asking to join" data-testid="knock-cards" bind:this={box}>
    {#each store.cards as c (c.id)}
      {@const k = c.knock ?? c.was}
      {#if k}{@render card(k, c.knock !== null)}{/if}
    {/each}
  </section>
{/if}

<style>
  .knocks { display: flex; flex-direction: column; gap: 8px; padding: 10px 16px; border-bottom: 1px solid var(--border); background: var(--surface); }
  .knock { display: flex; flex-direction: column; gap: 8px; padding: 10px 12px; border: 1px solid var(--accent); font-size: 13px; }
  .knock p { margin: 0; }
  .knock code { white-space: nowrap; }
  .gone { visibility: hidden; }
  .flags { display: flex; gap: 6px; flex-wrap: wrap; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .warn { color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
</style>

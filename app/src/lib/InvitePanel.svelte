<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { EXPIRY_OPTIONS, MAX_LABEL, linkLine, linkName, liveInvites } from "./invites";
  import { clock } from "./invite";
  import Icon from "./Icon.svelte";
  import InviteFriends from "./InviteFriends.svelte";
  import MyMenuAlien from "./MyMenuAlien.svelte";

  let { onclose }: { onclose: () => void } = $props();

  let dlg: HTMLDialogElement;
  // An expiry passes without a word from the gate, so the list looks at the clock.
  let now = $state(Date.now());
  const live = $derived(liveInvites(store.gate, now));
  const open = $derived(live.filter((i) => !i.approval));

  onMount(() => {
    dlg.showModal();
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });
</script>

<dialog bind:this={dlg} class="sheet card" data-testid="invite-panel" aria-labelledby="invite-title" onclose={onclose}>
  <div class="body">
    <header>
      <h2 id="invite-title">Invite links</h2>
      <button type="button" class="btn btn-icon" data-testid="invite-panel-close" aria-label="Close" onclick={() => dlg.close()}><Icon name="close" /></button>
    </header>

    {#if store.inviteFriends}<InviteFriends view={store.inviteFriends} />{/if}

    <section aria-labelledby="new-title">
      <h3 id="new-title">New links</h3>
      <label class="field">
        <span>Expires after</span>
        <select class="input" data-testid="invite-expiry" value={String(store.linkSettings.expiresMin)} onchange={(e) => (store.linkSettings.expiresMin = e.currentTarget.value === "null" ? null : Number(e.currentTarget.value))}>
          {#each EXPIRY_OPTIONS as o (o.label)}<option value={String(o.min)}>{o.label}</option>{/each}
        </select>
      </label>
      <label class="check"><input type="checkbox" data-testid="invite-approval" bind:checked={store.linkSettings.approval} />Ask me before letting people in</label>
      {#if !store.linkSettings.approval}<p class="inline-warning" role="note" data-testid="invite-approval-off"><Icon name="warning" size={14} /><span>Anyone who gets a new link can join without asking.</span></p>{/if}
      <label class="check"><input type="checkbox" data-testid="invite-one" bind:checked={store.linkSettings.onePerson} />One person only</label>
      <label class="field">
        <span>Label (optional)</span>
        <input class="input" data-testid="invite-label" maxlength={MAX_LABEL} placeholder="Ada's link" autocomplete="off" bind:value={store.linkSettings.label} />
      </label>
      <div class="row end">
        <button type="button" class="btn" data-testid="invite-copy-discord" onclick={() => void store.copyInvite(false, true)}>Copy for Discord</button>
        <button type="button" class="btn btn-primary" data-testid="invite-copy-new" onclick={() => void store.copyInvite()}><Icon name="copy" />Copy link</button>
      </div>
      <p class="muted small">The link goes to your clipboard. AudioMosh never shows it.</p>
    </section>

    <section aria-labelledby="live-title">
      <h3 id="live-title">Live links</h3>
      {#if open.length}
        <p class="inline-warning" role="note" data-testid="open-warning"><Icon name="warning" size={14} /><span>{open.length === 1 ? "This link lets" : "These links let"} anyone in without asking: <bdi>{open.map((i) => linkName(i.label, i.createdMs, clock)).join(", ")}</bdi>.</span></p>
      {/if}
      {#if live.length === 0}<p class="muted small" data-testid="no-links">No live links. Copy one to invite someone.</p>{/if}
      <ul class="links">
        {#each live as i (i.id)}
          <li class:open={!i.approval} data-testid={`invite-row-${i.id}`}>
            <span><bdi>{linkLine(i, clock)}</bdi></span>
            <div class="row">
              <button type="button" class="btn btn-sm" data-testid={`invite-copy-${i.id}`} onclick={() => void store.copyInviteAgain(i.id)}>Copy</button>
              <label class="check small"><input type="checkbox" data-testid={`invite-ask-${i.id}`} checked={i.approval} onchange={(e) => void store.setInviteApproval(i.id, e.currentTarget.checked)} />Ask me</label>
              <button type="button" class="btn btn-sm btn-danger" data-testid={`invite-off-${i.id}`} onclick={() => void store.revokeInvite(i.id)}>Turn off</button>
            </div>
          </li>
        {/each}
      </ul>
      {#if live.length}<button type="button" class="btn btn-danger" data-testid="invites-off-all" onclick={() => void store.revokeAllInvites()}>Turn off all links</button>{/if}
    </section>

    <section aria-labelledby="known-title">
      <h3 id="known-title">Known devices</h3>
      <p class="muted small" data-testid="known-count">
        {store.gate.known === 0 ? "None yet. A device you admit skips asking next time, through a live link." : `${store.gate.known} ${store.gate.known === 1 ? "device you admitted skips" : "devices you admitted skip"} asking, through a live link.`}
      </p>
      {#if store.gate.known}<button type="button" class="btn btn-sm" data-testid="known-forget" onclick={() => void store.forgetKnown()}>Forget all</button>{/if}
    </section>
  </div>
  <MyMenuAlien />
</dialog>

<style>
  .sheet {
    width: min(520px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 0; margin: auto;
    color: var(--text); box-shadow: var(--shadow); overflow: auto;
  }
  .sheet::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  .body { display: flex; flex-direction: column; gap: 16px; padding: 18px; }
  header, .row { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
  .end { justify-content: flex-end; }
  h2 { margin: 0; font-size: 17px; }
  h3 { margin: 0 0 8px; font-size: 14px; }
  section { display: flex; flex-direction: column; gap: 10px; }
  .field { display: flex; flex-direction: column; gap: 6px; font-weight: 500; font-size: 13px; }
  .check { display: flex; align-items: center; gap: 8px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; }
  .small { font-size: 12px; }
  .links { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .links li { display: flex; flex-direction: column; gap: 6px; padding: 8px 10px; border: 1px solid var(--border); border-radius: var(--radius-sm); font-size: 13px; }
  .links li.open { border-color: var(--amber); background: var(--amber-bg); }
</style>

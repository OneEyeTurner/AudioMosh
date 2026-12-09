<script lang="ts">
  import { store } from "./store.svelte";
  import { pop } from "./popovers.svelte";
  import Members from "./Members.svelte";
  import PopPanel from "./PopPanel.svelte";

  // Everyone here, folded to an alien and a count. It opens the member list. An amber dot means
  // someone is reconnecting.
  const members = $derived(store.view!.members);
  const away = $derived(members.filter((m) => m.away).length);
  const open = $derived(pop.open === "crew");
</script>

<span class="crew" use:pop.box={"crew"}>
  <button
    class="crewbtn"
    data-pop
    data-testid="crew-button"
    aria-expanded={open}
    aria-controls="crew-pop"
    aria-label={`Everyone here, ${members.length} ${members.length === 1 ? "member" : "members"}${away ? `, ${away} reconnecting` : ""}`}
    title="Everyone here"
    onclick={() => pop.toggle("crew")}
  >
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true" focusable="false"><path d="M8.6 6.4 6.8 3.2 M15.4 6.4l1.8-3.2" /><circle cx="6.6" cy="2.8" r="1.2" fill="currentColor" stroke="none" /><circle cx="17.4" cy="2.8" r="1.2" fill="currentColor" stroke="none" /><path d="M12 5.6c4.6 0 8 3 8 7.1 0 4.6-4 8.2-8 8.2s-8-3.6-8-8.2c0-4.1 3.4-7.1 8-7.1z" /><ellipse cx="8.9" cy="12.6" rx="1.7" ry="2.3" fill="currentColor" stroke="none" /><ellipse cx="15.1" cy="12.6" rx="1.7" ry="2.3" fill="currentColor" stroke="none" /><path d="M10.3 17.1q1.7 1 3.4 0" /></svg>
    <span class="num" aria-hidden="true">{members.length}</span>
    {#if away}<i class="away" data-testid="crew-away" aria-hidden="true"></i>{/if}
  </button>
  {#if open}<PopPanel id="crew-pop" label="Everyone here" align="right" width={340}><Members /></PopPanel>{/if}
</span>

<style>
  .crew { position: relative; flex: none; }
  .crewbtn {
    position: relative; display: inline-flex; align-items: center; gap: 5px; min-height: 32px; padding: 0 10px 0 7px; border-radius: 999px;
    border: 1px solid var(--hairline); background: var(--control); color: var(--text); font-size: 13px; font-weight: 700;
  }
  .crewbtn svg { color: var(--accent-text); }
  .crewbtn:hover { border-color: var(--muted); }
  .crewbtn[aria-expanded="true"] { border-color: var(--accent); background: var(--live-soft); }
  .away { position: absolute; top: 3px; left: 21px; width: 8px; height: 8px; border-radius: 50%; background: var(--amber); box-shadow: 0 0 0 2px var(--surface-2); }
</style>

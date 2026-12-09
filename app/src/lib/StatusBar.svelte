<script lang="ts">
  import { store } from "./store.svelte";
  import SayBox from "./SayBox.svelte";
  import Avatar from "./Avatar.svelte";
  import { decode } from "./look";

  const hosting = $derived(store.view?.me === store.view?.host);
  const d = $derived(store.drops);
  const detail = $derived(
    `malformed ${d.malformed}, unpublished ${d.unpublished}, rate limited ${d.rateLimited}, send failed ${d.sendFailed}, local queue full ${d.localFull}, intents rate limited ${d.intentsRateLimited}, bubbles hushed ${d.bubblesHushed}`,
  );
</script>

<footer class="status num" data-testid="status-bar">
  <span class="item" data-testid="connection-state" data-state="connected"><i class="dot live"></i>{hosting ? "Hosting" : "Connected"}</span>
  <span class="item">In <b data-testid="stat-in">{Math.round(store.inPps)}</b> pkt/s</span>
  <span class="item">Out <b data-testid="stat-out">{Math.round(store.outPps)}</b> pkt/s</span>
  <span class="item" class:warn={store.underruns > 0}>Underruns <b data-testid="stat-underruns">{store.underruns}</b></span>
  <span class="item" class:warn={store.dropsTotal > 0} title={detail}>Host drops <b data-testid="stat-drops">{store.dropsTotal}</b></span>
  <div class="say-slot"><SayBox /></div>
  <!-- At the right end, after the say box, clear of anything pinned to the bottom left. -->
  <button
    type="button"
    class="btn btn-sm temper"
    data-testid="temper-open"
    aria-haspopup="dialog"
    data-opens="temperament"
    aria-expanded={store.temperOpen}
    onclick={(e) => store.openTemper(e.currentTarget)}
  >
    <Avatar look={decode(store.settings.look, store.settings.avatar)} size={22} />
    <span class="label">Temperament</span>
  </button>
</footer>

<style>
  .status {
    display: flex; flex-wrap: wrap; align-items: center; gap: 4px 20px; padding: 6px 16px; font-size: 12px;
    color: var(--muted); background: var(--bar); border-top: 1px solid transparent;
  }
  .item { display: inline-flex; align-items: center; gap: 6px; }
  /* A small basis, so the bar stays one line while the say box fits; it grows to 480 px. */
  .say-slot { margin-left: auto; flex: 1 1 300px; max-width: 480px; min-width: min(240px, 100%); }
  .temper { padding: 0 11px 0 4px; color: var(--text); }
  .temper[aria-expanded="true"] { border-color: var(--accent); }
  /* In a narrow window only the face shows; the button keeps its name for screen readers. */
  @media (max-width: 560px) { .label { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; } .temper { padding: 0 4px; } }
  b { color: var(--text); font-weight: 600; min-width: 2ch; text-align: right; }
  .warn b { color: var(--amber-text); }
</style>

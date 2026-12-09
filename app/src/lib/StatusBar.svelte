<script lang="ts">
  import { store } from "./store.svelte";
  import SayBox from "./SayBox.svelte";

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
</footer>

<style>
  .status {
    display: flex; flex-wrap: wrap; align-items: center; gap: 4px 20px; padding: 6px 16px; font-size: 12px;
    color: var(--muted); background: var(--surface); border-top: 1px solid var(--border);
  }
  .item { display: inline-flex; align-items: center; gap: 6px; }
  .say-slot { margin-left: auto; flex: 0 1 400px; min-width: min(240px, 100%); }
  b { color: var(--text); font-weight: 600; min-width: 2ch; text-align: right; }
  .warn b { color: var(--amber-text); }
</style>

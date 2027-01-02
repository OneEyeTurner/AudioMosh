<script lang="ts">
  // Draws a `SilencingView` and reports each click, so a story can show every state.
  // docs/design/hear-with-room/hand-check-windows.md says what each result means.
  import type { AppEntry, AppPick } from "./api";
  import type { SilencingView } from "./silencing";
  import Icon from "./Icon.svelte";

  interface Props {
    view: SilencingView;
    apps: { list: AppEntry[]; loading: boolean; error: string };
    onexplain: () => void;
    onrefresh: () => void;
    onrun: (app: AppPick) => void;
    onstop: () => void;
    onclose: () => void;
  }
  let { view, apps, onexplain, onrefresh, onrun, onstop, onclose }: Props = $props();

  let picked = $state("");
  const player = $derived(apps.list.find((a) => a.name === picked));
</script>

<div class="test" role="group" aria-labelledby="silencing-title" data-testid="silencing-test" data-state={view.kind}>
  {#if view.kind === "idle"}
    <div class="actions"><button type="button" class="btn btn-sm" data-testid="silencing-open" aria-describedby="silencing-help" onclick={onexplain}><span id="silencing-title">Test silencing on this PC</span></button></div>
    <p class="help" id="silencing-help">Helps us find out whether Hear it with the room can work on Windows. It says what it does before it does anything.</p>
  {:else}
    <h5 id="silencing-title">Test silencing on this PC</h5>
  {/if}

  {#if view.kind === "explaining"}
    <p>AudioMosh turns one player down and up again a few times, for about 12 seconds. Twice it is almost silent for a moment. Then AudioMosh puts its volume back where it was. No other app is touched.</p>
    <ul>
      <li>Leave the room if you are in one.</li>
      <li>Stop any Discord screen share with audio, and any other one.</li>
      <li>Play a song with a steady beat, and keep it playing until the test is done.</li>
      <li>Close other apps that make sound, and leave the volume alone during the test.</li>
    </ul>
    <div class="row">
      <span class="setting-label" id="silencing-pick">Which app plays the music?</span>
      <button type="button" class="btn btn-sm" data-testid="silencing-refresh" disabled={apps.loading} onclick={onrefresh}><Icon name="refresh" size={14} />Refresh</button>
    </div>
    {#if apps.error}
      <p class="inline-error" data-testid="silencing-apps-error">{apps.error}</p>
    {:else if apps.loading && !apps.list.length}
      <p class="muted">Looking for apps...</p>
    {:else if !apps.list.length}
      <p class="muted">No app is playing audio. Start some music, then refresh.</p>
    {:else}
      <div class="apps" role="radiogroup" aria-labelledby="silencing-pick">
        {#each apps.list as a (a.name)}
          <label>
            <input type="radio" name="silencing-app" value={a.name} data-testid={`silencing-app-${a.name}`} bind:group={picked} />
            <span class="trunc"><bdi>{a.name}</bdi></span>
          </label>
        {/each}
      </div>
    {/if}
    <div class="actions">
      <button type="button" class="btn btn-sm btn-primary" data-testid="silencing-run" disabled={!player} onclick={() => player && onrun({ name: player.name, binary: player.binary })}>Turn it down and test</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-cancel" onclick={onclose}>Cancel</button>
    </div>
  {:else if view.kind === "running"}
    <p class="busy" role="status"><span class="spinner"></span><span>{#if view.stopping}Stopping and putting the volume back.{:else}Testing with <bdi>{view.app}</bdi>. Keep the music playing. This takes about 12 seconds.{/if}</span></p>
    <div class="actions"><button type="button" class="btn btn-sm" data-testid="silencing-stop" disabled={view.stopping} onclick={onstop}>Stop</button></div>
  {:else if view.kind === "done" || view.kind === "failed"}
    <p class="says" role="status" data-testid="silencing-says" data-verdict={view.kind === "done" ? view.verdict : "none"}>{view.says}</p>
    <p class="help">If you hear the player as before, its volume is back. Every number is in the log. Click Show log above and send us the file audiomosh.log.</p>
    <div class="actions">
      <button type="button" class="btn btn-sm" data-testid="silencing-again" onclick={onexplain}>Test again</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-close" onclick={onclose}>Close</button>
    </div>
  {/if}
</div>

<style>
  .test { display: flex; flex-direction: column; gap: 8px; font-size: 13px; }
  h5 { margin: 0; font-size: 13px; font-weight: 600; }
  p, ul { margin: 0; }
  ul { padding-left: 18px; list-style: disc; display: flex; flex-direction: column; gap: 2px; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .row { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .apps { display: flex; flex-direction: column; gap: 2px; max-height: 180px; overflow: auto; border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 4px; }
  .apps label { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: 8px; cursor: pointer; }
  .apps label:hover { background: var(--surface-2); }
  .apps input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .busy { display: flex; align-items: center; gap: 10px; }
  .busy .spinner { flex: none; }
  .says { font-weight: 500; }
</style>

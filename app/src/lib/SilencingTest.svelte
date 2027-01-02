<script lang="ts">
  // Draws a `SilencingView` and reports each click, so a story can show every state.
  // docs/design/hear-with-room/hand-check-windows.md and hand-check-macos.md
  // say what each result means.
  import type { AppEntry, AppPick } from "./api";
  import type { CameBack, Heard, SilencingKind, SilencingOffer, SilencingView } from "./silencing";
  import Icon from "./Icon.svelte";

  interface Props {
    offer: SilencingOffer;
    view: SilencingView;
    apps: { list: AppEntry[]; loading: boolean; error: string };
    onexplain: (test: SilencingKind) => void;
    onrefresh: () => void;
    onrun: (test: SilencingKind, app: AppPick) => void;
    onanswer: (heard: Heard) => void;
    oncameback: (back: CameBack) => void;
    onstop: () => void;
    onclose: () => void;
  }
  let { offer, view, apps, onexplain, onrefresh, onrun, onanswer, oncameback, onstop, onclose }: Props = $props();

  let picked = $state("");
  const player = $derived(apps.list.find((a) => a.name === picked));
  const mac = $derived(offer !== "windows");
  const crash = $derived("test" in view && view.test === "crash");
  const title = $derived(mac ? "Test silencing on this Mac" : "Test silencing on this PC");
</script>

<!-- Settings focuses the group when it opens at the question after a crash. -->
<div class="test" role="group" tabindex="-1" aria-labelledby="silencing-title" data-testid="silencing-test" data-state={view.kind}>
  {#if view.kind === "idle"}
    <div class="actions">
      <button type="button" class="btn btn-sm" data-testid="silencing-open" aria-describedby="silencing-help" disabled={offer === "macosTooOld"} onclick={() => onexplain("mute")}><span id="silencing-title">{title}</span></button>
      {#if offer === "macos"}
        <button type="button" class="btn btn-sm" data-testid="silencing-open-crash" aria-describedby="silencing-help" onclick={() => onexplain("crash")}>Test a crash while silenced</button>
      {/if}
    </div>
    <p class="help" id="silencing-help">{#if offer === "macosTooOld"}This test needs macOS 14.2 or later. Update macOS to run it.{:else}Helps us find out whether Hear it with the room can work on {mac ? "macOS" : "Windows"}. {mac ? "Each test" : "It"} says what it does before it does anything.{/if}</p>
  {:else}
    <h5 id="silencing-title">{crash || view.kind === "relaunched" || view.kind === "answered" ? "Test a crash while silenced" : title}</h5>
  {/if}

  {#if view.kind === "explaining"}
    {#if crash}
      <p>AudioMosh silences one player and then ends itself at once, as if it had crashed. The window disappears after about 7 seconds. The player should come back by itself. If it does not, pause it and play again, or quit it and open it again.</p>
    {:else if mac}
      {#if view.test === "muteSwitched"}<p>This time AudioMosh asks macOS for the silence in a second way.</p>{/if}
      <p>One player goes silent at your speakers for about 4 seconds and then comes back. The test takes about 10 seconds. Then AudioMosh asks you what you heard. No other app is touched.</p>
    {:else}
      <p>AudioMosh turns one player down and up again a few times, for about 12 seconds. Twice it is almost silent for a moment. Then AudioMosh puts its volume back where it was. No other app is touched.</p>
    {/if}
    {#if mac}
      <div class="risk" data-testid="silencing-risk">
        <p><strong>{view.test === "muteSwitched" ? "This way carries more risk than the first." : "This can stop your Mac's sound for a while."}</strong> {view.test === "muteSwitched" ? "On one test machine macOS's audio stopped answering for at least two minutes after this step." : "On one test machine macOS's audio stopped answering for at least two minutes after a similar step."} If that happens, sound in other apps may pause too.</p>
        {#if view.test === "muteSwitched"}<p>Nobody had allowed that machine to record audio, and you have, so we do not expect it here. We have not proven that. You can skip this test.</p>{/if}
        <p>To get the sound back, quit AudioMosh. If it does not come back within a few minutes, restart the Mac.</p>
      </div>
    {/if}
    <ul>
      {#if mac}<li>Do not run this during a call, or while you need your Mac's sound.</li>{/if}
      <li>Leave the room if you are in one.</li>
      <li>Stop any Discord screen share with audio, and any other one.</li>
      <li>Play a song with a steady beat, and keep it playing {crash ? "after AudioMosh is gone" : "until the test is done"}.</li>
      <li>Close other apps that make sound, and leave the volume alone during the test.</li>
      {#if crash}
        <li>When the window is gone, listen for 10 seconds. Remember whether the music came back. Then open AudioMosh again. It asks you.</li>
      {/if}
      {#if mac}
        <li>macOS may ask whether AudioMosh may record audio. Click Allow right away. Other apps may have no sound while the question is open.</li>
      {/if}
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
      <button type="button" class="btn btn-sm" class:btn-primary={!crash} class:btn-danger={crash} class:solid={crash} data-testid="silencing-run" disabled={!player} onclick={() => player && view.kind === "explaining" && onrun(view.test, { name: player.name, binary: player.binary })}>{crash ? "Silence it and end AudioMosh" : mac ? "Silence it and test" : "Turn it down and test"}</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-cancel" onclick={onclose}>Cancel</button>
    </div>
  {:else if view.kind === "running"}
    <p class="busy" role="status"><span class="spinner"></span><span>{#if view.stopping}{mac ? "Stopping and giving the player its sound back." : "Stopping and putting the volume back."}{:else if crash}Silencing <bdi>{view.app}</bdi>. AudioMosh ends itself in about 7 seconds. Then listen for 10 seconds and open it again.{:else}Testing with <bdi>{view.app}</bdi>. Keep the music playing. This takes about {mac ? 10 : 12} seconds.{/if}{#if mac && !view.stopping} If macOS asks whether AudioMosh may record audio, click Allow right away.{/if}</span></p>
    <div class="actions"><button type="button" class="btn btn-sm" data-testid="silencing-stop" disabled={view.stopping} onclick={onstop}>Stop</button></div>
  {:else if view.kind === "asking"}
    <p class="says" role="status">Did the music in <bdi>{view.app}</bdi> go silent for a few seconds?</p>
    <div class="actions">
      <button type="button" class="btn btn-sm" data-testid="silencing-heard-silence" onclick={() => onanswer("silence")}>Yes, and it is back</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-heard-music" onclick={() => onanswer("music")}>No, it played on</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-heard-nothing" onclick={() => onanswer("stillSilent")}>Yes, and it is still silent</button>
    </div>
  {:else if view.kind === "relaunched"}
    <p class="says" role="status">AudioMosh ended while <bdi>{view.app}</bdi> was silenced. Did the music come back by itself, before you opened AudioMosh again?</p>
    <div class="actions">
      <button type="button" class="btn btn-sm" data-testid="silencing-back-yes" onclick={() => oncameback("yes")}>Yes</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-back-no" onclick={() => oncameback("no")}>No</button>
      <button type="button" class="btn btn-sm" data-testid="silencing-back-unknown" onclick={() => oncameback("unknown")}>I don't know</button>
    </div>
  {:else if view.kind === "answered"}
    <p class="says" role="status" data-testid="silencing-says">{view.says}</p>
    <p class="help">Your answer is in the log. Click Show log above and send us the file audiomosh.log.</p>
    <div class="actions"><button type="button" class="btn btn-sm" data-testid="silencing-close" onclick={onclose}>Close</button></div>
  {:else if view.kind === "done" || view.kind === "failed"}
    <p class="says" role="status" data-testid="silencing-says" data-verdict={view.kind === "done" ? view.verdict : "none"}>{view.says}</p>
    <p class="help">{mac ? "If a player is silent now, quit AudioMosh. If that does not help, pause the player and play again, or quit it and open it again." : "If you hear the player as before, its volume is back."} Every number is in the log. Click Show log above and send us the file audiomosh.log.</p>
    {#if view.kind === "done" && view.secondWay}
      <p>macOS has a second way to silence a player. It carries more risk, so read what it says before you start it.</p>
    {/if}
    <div class="actions">
      {#if view.kind === "done" && view.secondWay}
        <button type="button" class="btn btn-sm" data-testid="silencing-second-way" onclick={() => onexplain("muteSwitched")}>Read about the second way</button>
      {/if}
      <button type="button" class="btn btn-sm" data-testid="silencing-again" onclick={() => onexplain("mute")}>Test again</button>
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
  .risk { display: flex; flex-direction: column; gap: 4px; padding: 8px 10px; border-radius: var(--radius-sm); background: var(--amber-bg); color: var(--amber-text); }
</style>

<script lang="ts">
  import { store } from "./store.svelte";
  import { otherSeat, ownNote, rowState } from "./join";
  import { pop } from "./popovers.svelte";
  import Icon from "./Icon.svelte";
  import PopPanel from "./PopPanel.svelte";
  import ShareSheet from "./ShareSheet.svelte";
  import HeldNote from "./HeldNote.svelte";
  import YourAudio from "./YourAudio.svelte";
  import JoinButton from "./JoinButton.svelte";
  import { AIM } from "./lasers";

  const live = $derived(store.shares.filter((s) => s.state === "live").sort((a, b) => a.id - b.id));
  const share = $derived(live[0]);
  const held = $derived(share ? store.handoff[share.id] : undefined);
  const seat = $derived(share && store.view ? rowState(store.view, store.view.me, share.id) : null);
  const onStage = $derived(!!seat?.onStage);
  const other = $derived(share && store.view ? otherSeat(store.view, share.id) : null);
  // In Multi the line says which seat the share holds, which seat my queue holds instead, or why it
  // waits; Join or Swap in sits beside Stop.
  const multiNote = $derived(
    share && store.view?.mode.kind === "multi"
      ? ownNote({ seat: seat?.seat ?? null, other, taken: store.view.seats.length, held: held?.held ?? "nothing", label: share.label, everything: share.kind === "system" })
      : null,
  );
  const song = $derived(share && store.view ? store.songFor({ member: store.view.me, source: share.id }) : undefined);
  const stopped = $derived(store.shares.find((s) => s.state !== "live"));
  const open = $derived(pop.open === "audio");

  $effect(() => {
    if (store.handoffExplain) pop.show("audio");
  });
</script>

{#if share}
  <div class="myaudio" use:pop.box={"audio"} data-testid="audio-bar">
    <div class="aubar" class:onstage={onStage}>
      <button class="aumain" data-pop data-testid="audio-toggle" data-opens="share" aria-expanded={open} aria-controls="audio-pop" onclick={() => pop.toggle("audio")}>
        <span class="k">
          {#if song?.art}<img class="cover" class:art-paused={song.paused} src={song.art} alt="" width="30" height="30" />{:else}<Icon name={share.kind} />{/if}
          <i class="dot live" aria-hidden="true"></i>
        </span>
        <span class="lines">
          <span class="l1 trunc"><span class="sr-only">Your audio: </span><bdi>{share.label}</bdi>{#if song}<span class="song">{" · "}<bdi>{song.title}</bdi></span>{/if}</span>
          <span class="l2 trunc" class:stage={onStage || !!other} class:held={!onStage && !other && !!held && held.held !== "nothing"} data-testid="audio-note">
            {#if multiNote}<bdi>{multiNote}</bdi>
            {:else if onStage}On stage · not played back to you
            {:else if held && held.held !== "nothing"}<HeldNote share={share} />
            {:else}Live{/if}
          </span>
        </span>
        {#if song?.paused}<span class="chip chip-paused">Paused</span>{/if}
        {#if live.length > 1}<span class="chip" title={`${live.length} shares are live`}>+{live.length - 1}</span>{/if}
        <span class="chev"><Icon name="chevron" size={14} /></span>
      </button>
      {#if seat?.action === "join" || seat?.action === "swap"}<span class="aujoin"><JoinButton member={store.view?.me ?? 0} source={share.id} label={share.label} testid="audio-join" /></span>{/if}
      <button class="icon-btn austop" data-testid="audio-stop" aria-label={`Stop sharing ${share.label}`} title="Stop sharing" onclick={() => void store.stopShare(share.id)}><Icon name="stop" size={13} /></button>
    </div>
    {#if open}<PopPanel id="audio-pop" label="Your audio" align="right" width={360}><YourAudio /></PopPanel>{/if}
  </div>
{:else}
  <div class="myaudio">
    <div class="aubar idle">
      <span class="t">{stopped ? `Stopped: ${stopped.reason || "ended"}` : "You're not sharing"}</span>
      <button class="btn btn-sm btn-primary" data-testid="share-button" data-opens="share" onclick={() => (store.shareSheet = true)}><Icon name="upload" size={14} />Share</button>
    </div>
  </div>
{/if}
{#if store.shareSheet}<ShareSheet onclose={() => (store.shareSheet = false)} />{/if}

<style>
  .myaudio { position: relative; display: flex; flex: 1 1 200px; max-width: 380px; min-width: 0; margin-left: auto; }
  .aubar {
    display: flex; align-items: center; gap: 2px; flex: 1; min-width: 0; min-height: 40px; padding: 2px;
    border-radius: 12px; border: 1px solid color-mix(in srgb, var(--accent) 35%, var(--hairline)); background: var(--live-soft);
  }
  .aubar.onstage { border-color: color-mix(in srgb, var(--accent) 70%, transparent); box-shadow: 0 0 16px -8px var(--accent); }
  .aubar.idle { padding-left: 12px; justify-content: space-between; gap: 8px; background: var(--row); border-color: var(--hairline); }
  .idle .t { font-size: 12.5px; color: var(--muted); }
  .aumain {
    flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 34px; padding: 2px 6px 2px 3px;
    border: 0; border-radius: 9px; background: transparent; text-align: left;
  }
  .aumain:hover { background: color-mix(in srgb, var(--bg) 35%, transparent); }
  .k { position: relative; width: 30px; height: 30px; flex: none; border-radius: 7px; display: inline-grid; place-items: center; background: var(--row); color: var(--muted); }
  .k .cover { width: 30px; height: 30px; border-radius: 7px; display: block; object-fit: cover; }
  .k .dot { position: absolute; right: -2px; bottom: -2px; box-shadow: 0 0 0 2px var(--surface-2); }
  .lines { flex: 1; min-width: 0; display: flex; flex-direction: column; line-height: 1.25; }
  .l1 { font-size: 13px; font-weight: 600; }
  .l1 .song { font-weight: 400; color: var(--muted); }
  .l2 { font-size: 11.5px; color: var(--green-text); }
  .l2.held { color: var(--amber-text); }
  .l2.stage { color: var(--accent-text); }
  .chev { flex: none; color: var(--muted); display: inline-grid; transition: transform 0.2s; }
  .aumain[aria-expanded="true"] .chev { transform: rotate(180deg); }
  .aujoin { flex: none; display: inline-flex; }
  .austop { color: var(--red-text); }
  @media (max-width: 719px) {
    .myaudio { flex: 1 1 100%; max-width: none; margin-left: 0; }
    .idle .t { display: none; }
    .idle { justify-content: flex-end; }
  }
</style>

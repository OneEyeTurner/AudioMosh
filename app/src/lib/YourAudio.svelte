<script lang="ts">
  import type { HandoffPolicy } from "./api";
  import { store } from "./store.svelte";
  import type { MyShare } from "./shares";
  import { QUEUE_SOURCE, findMember } from "./util";
  import { ownNote, rowState } from "./join";
  import Icon from "./Icon.svelte";
  import JoinButton from "./JoinButton.svelte";
  import ShareSheet from "./ShareSheet.svelte";

  const ordered = $derived([...store.shares].sort((a, b) => Number(b.state === "live") - Number(a.state === "live") || a.id - b.id));

  /** Who holds the stage, as the held note names it: a member's name, or the member's own queue. */
  const holder = $derived.by<{ name: string } | "queue" | null>(() => {
    const v = store.view;
    if (!v?.stage) return null;
    if (v.stage.member === v.me) return v.stage.source === QUEUE_SOURCE ? "queue" : null;
    const m = findMember(v, v.stage.member);
    return m ? { name: m.name } : null;
  });

  function options(s: MyShare): { value: HandoffPolicy; label: string; disabled: boolean }[] {
    const sup = store.handoffFor(s.kind);
    const everything = s.kind === "system";
    return [
      { value: "pause", label: everything ? "Pause my players" : "Pause my player", disabled: !sup?.pause },
      { value: "mute", label: everything ? "Mute (not for Everything)" : "Mute this app", disabled: !sup?.mute },
      { value: "off", label: "Do nothing", disabled: false },
    ];
  }

  function canSilence(s: MyShare): boolean {
    const sup = store.handoffFor(s.kind);
    return !!sup && (sup.pause || sup.mute) && !!store.handoff[s.id];
  }
</script>

<section class="pane audio">
  <div class="top">
    <h2 class="card-title">Your audio</h2>
    <button class="btn btn-primary btn-sm" data-testid="share-button" onclick={() => (store.shareSheet = true)}><Icon name="upload" size={14} />Share</button>
  </div>
  {#if store.handoffExplain}
    <div class="explain" role="note" data-testid="handoff-explain">
      <p><strong>No clashing with the stage</strong></p>
      <ul>
        <li>When a friend or your queued track is on stage, AudioMosh pauses your player or mutes the app.</li>
        <li>It comes back when your share is on stage again, when the stage is empty, or when you stop sharing or leave.</li>
        <li>With <strong>Pause</strong>, your player also starts when your app share takes the stage.</li>
      </ul>
      <p>Change this for each share below.</p>
      <button class="btn btn-sm" data-testid="handoff-explain-ok" onclick={() => store.dismissHandoffExplain()}>Got it</button>
    </div>
  {/if}
  {#if ordered.length}
    <ul class="shares">
      {#each ordered as s (s.id)}
        {@const h = store.handoff[s.id]}
        {@const song = s.state === "live" && store.view ? store.songFor({ member: store.view.me, source: s.id }) : undefined}
        {@const seat = s.state === "live" && store.view ? rowState(store.view, store.view.me, s.id) : null}
        {@const onStage = !!seat?.onStage}
        {@const multi = store.view?.mode.kind === "multi"}
        {@const note = multi && store.view ? ownNote({ seat: seat?.seat ?? null, taken: store.view.seats.length, held: h?.held ?? "nothing", label: s.label, everything: s.kind === "system" }) : null}
        <li class="share" class:stage={onStage} data-testid={`my-share-${s.id}`} data-state={s.state}>
          <div class="row">
            <span class="kind"><Icon name={s.kind} /></span>
            <div class="info">
              <span class="label trunc"><bdi>{s.label}</bdi></span>
              {#if s.state === "live"}
                <span class="state live"><i class="dot live"></i>Live{#if onStage}<span class="chip chip-you" data-testid={`my-stage-${s.id}`}>On stage</span>{/if}</span>
                {#if song}
                  <span class="songline">
                    <span class="song muted trunc" data-testid={`my-song-${s.id}`}><bdi>{song.title}</bdi>{#if song.artist}{" · "}<bdi>{song.artist}</bdi>{/if}</span>
                    {#if song.paused}<span class="chip chip-paused" data-testid={`my-paused-${s.id}`}>Paused</span>{/if}
                  </span>
                {/if}
                <!-- One line every live share keeps, so the row holds its height as the stage moves: on stage,
                     that you do not hear it; off stage, what the hand-off holds. A screen reader hears it change. -->
                <span class="self muted" role="status" data-testid={`my-stage-note-${s.id}`}>
                  {#if multi}<span data-testid={`seat-note-${s.id}`}><bdi>{note}</bdi></span>
                  {:else if onStage}Not played back to you
                  {:else if h && h.held !== "nothing"}
                    {@const verb = h.held === "paused" ? "paused" : "muted"}
                    <span class="held" data-testid={`handoff-note-${s.id}`}>{#if s.kind === "system"}{`Your players ${verb}`}{:else}<bdi>{s.label}</bdi>{` ${verb}`}{/if}{#if holder === "queue"}{" while your queued track plays"}{:else if holder}{" while "}<bdi>{holder.name}</bdi>{" is on stage"}{/if}</span>
                  {/if}
                </span>
              {:else}
                <span class="state muted"><i class="dot"></i>Stopped: {s.reason || "ended"}</span>
              {/if}
            </div>
            {#if s.state === "live"}
              {#if multi}<JoinButton member={store.view?.me ?? 0} source={s.id} label={s.label} testid={`join-share-${s.id}`} />{/if}
              <button class="btn btn-sm btn-danger" data-testid={`stop-share-${s.id}`} aria-label={`Stop sharing ${s.label}`} onclick={() => void store.stopShare(s.id)}><Icon name="stop" size={12} />Stop</button>
            {/if}
          </div>
          {#if s.state === "live" && s.id in store.showPlaying}
            <label class="showline">
              <input type="checkbox" data-testid={`show-playing-${s.id}`} checked={store.showPlaying[s.id]} onchange={(e) => void store.setShowPlaying(s.id, e.currentTarget.checked)} />
              <span>Show what's playing</span>
            </label>
          {/if}
          {#if s.state === "live" && h && canSilence(s)}
            <label class="handoff">
              <span>When someone else takes the stage</span>
              <select
                class="input"
                data-testid={`handoff-select-${s.id}`}
                value={h.policy}
                onchange={(e) => void store.setHandoff(s.id, e.currentTarget.value as HandoffPolicy)}
              >
                {#each options(s) as o (o.value)}<option value={o.value} disabled={o.disabled}>{o.label}</option>{/each}
              </select>
            </label>
          {/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="muted">You are not sharing anything. Share an app, your system audio or an input device.</p>
  {/if}
</section>

{#if store.shareSheet}<ShareSheet onclose={() => (store.shareSheet = false)} />{/if}

<style>
  .audio { padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .top { display: flex; align-items: center; justify-content: space-between; }
  .shares { display: flex; flex-direction: column; gap: 6px; }
  .share { position: relative; display: flex; flex-direction: column; gap: 6px; padding: 8px 10px; border-radius: var(--radius-sm); background: var(--row); }
  .share[data-state="live"] { background: var(--live-soft); }
  .share.stage::before { content: ""; position: absolute; left: 0; top: 8px; bottom: 8px; width: 3px; border-radius: 2px; background: var(--live); }
  .row { display: flex; align-items: center; gap: 10px; }
  .kind { color: var(--muted); flex: none; display: inline-grid; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .label { font-weight: 600; }
  /* As tall as the On stage chip, so the line keeps its height when the chip comes. */
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; overflow-wrap: anywhere; min-height: 20px; }
  .state.live { color: var(--green-text); }
  .songline { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .song { font-size: 12px; min-width: 0; }
  .songline .chip { flex: none; }
  .state .chip { margin-left: 2px; }
  .self { font-size: 12px; min-height: 1.45em; overflow-wrap: anywhere; }
  .showline { display: flex; align-items: center; gap: 8px; font-size: 12px; color: var(--muted); cursor: pointer; }
  .showline input { accent-color: var(--accent-strong); width: 14px; height: 14px; margin: 0; flex: none; }
  .handoff { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--muted); }
  .handoff select { min-height: 30px; font-size: 13px; color: var(--text); }
  /* Empty, it takes no room: the gap before it would show. */
  .held { color: var(--amber-text); }
  .explain {
    display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 10px 12px;
    border: 1px solid var(--accent); border-radius: var(--radius-sm); background: var(--live-soft); font-size: 13px;
  }
  .explain ul { display: flex; flex-direction: column; gap: 4px; padding-left: 18px; list-style: disc; }
</style>

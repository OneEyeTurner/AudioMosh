<script lang="ts">
  import { onDestroy, tick } from "svelte";
  import { TAG_WORD, noSong, seatWords, type Row } from "./ready";
  import { store } from "./store.svelte";
  import { fmtDuration } from "./util";
  import { effectsLabel, playMs } from "./effects";
  import { repeatLabel, repeatWords } from "./repeat";
  import Avatar from "./Avatar.svelte";
  import { decode } from "./look";
  import EffectsPanel from "./EffectsPanel.svelte";
  import Icon from "./Icon.svelte";
  import RowPlay from "./RowPlay.svelte";
  import TagDot from "./TagDot.svelte";
  import TalkingAlien from "./TalkingAlien.svelte";
  import VolumeSlider from "./VolumeSlider.svelte";
  import { AIM } from "./lasers";
  import { pop } from "./popovers.svelte";
  import { motion } from "./motion.svelte";
  import { Reorder } from "./reorder.svelte";
  import { MOVE_SINCE, pinned, targets as moveTargets } from "./reorder";

  let { row, first, heading, marked = false, won = false }: { row: Row; first: boolean; heading: HTMLElement | undefined; marked?: boolean; won?: boolean } = $props();

  const view = $derived(store.view!);
  const member = $derived(view.members.find((m) => m.idx === row.member)!);
  const share = $derived(member.sources.find((s) => s.id === row.source));
  const mine = $derived(member.idx === view.me);
  const onStage = $derived(row.state === "stage");
  const label = $derived(share?.label ?? "");
  const kind = $derived(share?.kind ?? "file");
  const what = $derived(row.queue ? (mine ? "your queue" : `${member.name}'s queue`) : label);
  // The share on stage shows my stage level here, outside Multi: a seat has only its seat level.
  const showVolume = $derived(!!share && store.heard(row.member, row.source));
  // What the share's player plays or holds paused, if its owner shows it.
  const song = $derived(row.queue ? undefined : store.songFor({ member: row.member, source: row.source }));

  const plain = $derived(noSong(kind, label, mine));

  const songs = $derived(
    row.tracks.flatMap((t) => {
      const entry = view.queue.find((e) => e.id === t.id);
      return entry ? [{ ...t, owner: entry.owner, entry, ms: entry.durationMs === null ? null : playMs(entry.durationMs, entry.effects) }] : [];
    }),
  );
  const lengths = $derived(songs.map((s) => s.ms));
  const total = $derived(lengths.includes(null) ? null : (lengths as number[]).reduce((a, b) => a + b, 0));
  const inRoom = $derived(view.mode.kind === "queue");
  const place = (n: number) => (inRoom ? `#${n}` : `${n}`);
  const then = $derived(songs.slice(1, 3));
  const foldable = $derived(songs.length > 1);

  let open = $state(false);
  let fxFor = $state<number | null>(null);
  const queueListOpen = $derived(pop.open === "queue");
  $effect(() => {
    if (!foldable || queueListOpen) open = false;
  });

  const pinnedIds = $derived(pinned(view));
  const canMove = $derived(view.hostSpeaks >= MOVE_SINCE && (mine || (view.me === view.host && view.mode.kind === "queue")));
  const reorder = new Reorder(() => ({
    list: songs,
    queue: view.queue,
    targets: (id) => moveTargets(songs, id, view.me, view.host, pinnedIds),
    refusals: store.refusals,
    title: (id) => view.queue.find((e) => e.id === id)?.title ?? "that song",
    send: (id, to) => void store.intent({ kind: "moveQueued", id, to }),
  }));
  const shown = $derived(reorder.order(songs));
  const helpId = $derived(`fold-help-${row.member}-${row.source}`);
  let listEl = $state<HTMLOListElement>();
  $effect(() => {
    if (fxFor !== null && !songs.some((s) => s.id === fxFor)) fxFor = null;
  });

  const votes = $derived(row.mark?.kind === "votes" ? row.mark : null);
  const voterKey = $derived(votes ? votes.voters.join(",") : "");
  const voterNames = $derived((votes?.voters ?? []).map((i) => view.members.find((m) => m.idx === i)?.name ?? "").filter(Boolean));
  let arrived = $state<number[]>([]);
  let plus = $state<{ n: number } | null>(null);
  let seen: number[] | null = null;
  let settle: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const now = voterKey ? voterKey.split(",").map(Number) : [];
    const fresh = seen ? now.filter((i) => !seen!.includes(i)) : [];
    seen = now;
    if (!fresh.length) return;
    arrived = fresh;
    plus = { n: fresh.length };
    clearTimeout(settle);
    settle = setTimeout(() => ((arrived = []), (plus = null)), 1000);
  });
  onDestroy(() => clearTimeout(settle));

  let rowEl: HTMLLIElement;
  async function remove(id: number) {
    const at = songs.findIndex((s) => s.id === id);
    const stays = songs.length - 1 >= 2;
    const neighbour = songs[at + 1] ?? songs[at - 1];
    void store.intent({ kind: "removeQueued", id });
    if (stays && neighbour) rowEl.querySelector<HTMLElement>(`[data-testid="fold-remove-${neighbour.id}"]`)?.focus();
    else {
      await tick();
      (rowEl.querySelector<HTMLElement>(".play button:not(:disabled)") ?? heading)?.focus();
    }
  }
</script>

<li
  class="source"
  class:stage={onStage}
  class:next={row.state === "next"}
  class:out={row.tag === "out"}
  class:mine
  class:picked={marked}
  class:won
  tabindex="-1"
  data-testid={`source-${row.member}-${row.source}`}
  data-aim={AIM.source(row.member, row.source)}
  bind:this={rowEl}
>
  <div class="who" data-aim={first ? AIM.member(row.member) : undefined}>
    {#if first}<TalkingAlien {member} size={26} />{:else}<Avatar look={decode(member.look, member.avatar)} size={26} seed={member.idx} />{/if}
    <span class="lines">
      <span class="name trunc"><TagDot look={member.look} avatar={member.avatar} /><bdi>{member.name}</bdi>{mine ? " (you)" : ""}{#if member.idx === view.host}<span class="crown" title="Host"><Icon name="crown" size={11} /></span><span class="sr-only">, host</span>{/if}</span>
      <span class="via trunc">
        <Icon name={row.queue ? "file" : kind} size={12} />
        {#if row.queue}{mine ? "Your queue" : "Queue"}{:else}<bdi>{label}</bdi>{/if}
      </span>
    </span>
  </div>

  <div class="cover" data-testid={song ? `source-song-${row.member}-${row.source}` : undefined}>
    {#if row.queue}
      <span class="art tile qstack" class:many={songs.length > 1}><Icon name="file" size={20} /></span>
      {#if songs[0]}
        <span class="text">
          <span class="title trunc" data-testid={`source-next-${row.member}-${row.source}`}><bdi>{songs[0].entry.title}</bdi></span>
          <span class="sub trunc">{onStage ? "Playing" : "Up first"} · <span class="num">{fmtDuration(songs[0].ms)}</span></span>
        </span>
      {/if}
    {:else}
      {#if song?.art}
        <img class="art" class:art-paused={song.paused} src={song.art} alt="" width="44" height="44" />
      {:else}
        <span class="art tile"><Icon name={kind} size={20} /></span>
      {/if}
      <span class="text song">
        {#if song}
          <span class="title trunc" class:muted={song.paused}><bdi>{song.title}</bdi></span>{#if song.artist}<span class="sr-only">{" · "}</span><span class="sub trunc"><bdi>{song.artist}</bdi></span>{/if}
        {:else}
          <span class="title trunc"><bdi>{plain.title}</bdi></span>
          <span class="sub trunc">{plain.sub}</span>
        {/if}
      </span>
    {/if}
  </div>

  <div class="more">
    {#if row.queue}
      <span class="count num">{songs.length === 1 ? "1 song" : `${songs.length} songs`}{total === null ? "" : ` · ${fmtDuration(total)}`}</span>
      {#if then.length && !open}
        <span class="then trunc">Then {#each then as s, i (s.id)}{#if i}{" · "}{/if}{#if inRoom}<span class="num">#{s.place}</span>{" "}{/if}<bdi>{s.entry.title}</bdi>{/each}</span>
      {/if}
    {/if}
  </div>

  <div class="flair">
    {#if row.mark?.kind === "votes"}
      <span class="count">
        <span class="votes num" class:none={!row.mark.n} data-testid={`tally-${row.member}-${row.source}`}>{row.mark.n}<span class="sr-only">{row.mark.n === 1 ? " vote" : " votes"}</span></span>
        {#if plus && !motion.reduce}{#key plus}<span class="plus1 num" aria-hidden="true">+{plus.n}</span>{/key}{/if}
      </span>
      <span class="voters" role="img" aria-label={voterNames.length ? `Voted by ${voterNames.join(", ")}` : "No votes yet"} data-testid={`voters-${row.member}-${row.source}`}>
        {#each row.mark.voters.slice(0, 3) as idx (idx)}
          {@const vm = view.members.find((m) => m.idx === idx)}
          {#if vm}<span class="voter" class:fresh={arrived.includes(idx)}><Avatar look={decode(vm.look, vm.avatar)} size={16} seed={vm.idx} /></span>{/if}
        {/each}
      </span>
      <span class="share" aria-hidden="true"><i style:width={`${row.mark.share * 100}%`}></i></span>
    {:else if row.mark?.kind === "turn"}
      <span class="turnno num" aria-hidden="true">{row.mark.turns[0]}</span><span class="fl" data-testid={`turns-${row.member}-${row.source}`}>{row.mark.turns.length > 1 ? `Turns ${row.mark.turns.join(", ")}` : `Turn ${row.mark.turns[0]}`}</span>
    {:else if row.mark?.kind === "seat"}
      <span class="turnno num" aria-hidden="true">{row.mark.n}</span><span class="fl">{seatWords(row.mark.n)}</span>
    {:else if row.mark?.kind === "place"}
      <span class="place num">#{row.mark.n}</span><span class="fl">{onStage ? "playing" : "in the queue"}</span>
    {/if}
  </div>

  <div class="state">
    {#if row.starting}
      <span class="chip chip-next" data-testid={`starting-${row.member}-${row.source}`} title={`Waiting for ${member.name}'s app to start it`}>Starting…<span class="sr-only">, waiting for {mine ? "your" : `${member.name}'s`} app to start the queue</span></span>
    {:else if row.state === "stage"}
      <span class="chip chip-stage"><span class="chip-eq" aria-hidden="true"><i></i><i></i><i></i></span>On stage</span>
      {#if row.note}<span class="note num" data-testid={`note-${row.member}-${row.source}`}>{row.note}</span>{/if}
    {:else if row.state === "next"}
      <span class="chip chip-next">Next</span>
      {#if row.note}<span class="note num" data-testid={`note-${row.member}-${row.source}`}>{row.note}</span>{/if}
    {:else if row.state === "live" && !song?.paused && !row.tag}
      <span class="chip chip-live"><i class="dot live"></i>Live</span>
    {/if}
    {#if votes?.tiesStage}<span class="hint" data-testid={`one-more-${row.member}-${row.source}`}>One more vote takes it</span>{/if}
    {#if row.tag}<span class="chip" class:chip-out={row.tag === "out" || row.tag === "nextRound"} class:chip-away={row.tag === "away"} data-tag={row.tag} data-testid={`note-${row.member}-${row.source}`}>{TAG_WORD[row.tag]}</span>{/if}
    {#if song?.paused}<span class="chip chip-paused" data-testid={`source-paused-${row.member}-${row.source}`}>Paused</span>{/if}
  </div>

  <div class="acts">
    <span class="play">
      <RowPlay {row} />
    </span>
    <span class="fold">
      {#if foldable}
        <button class="icon-btn chev" data-testid={`fold-${row.member}-${row.source}`} aria-expanded={open} aria-controls={`songs-${row.member}-${row.source}`} aria-label={`Every song in ${what}, ${songs.length}`} title={open ? "Hide the songs" : "Show every song"} onclick={() => (open = !open)}><Icon name="chevron" /></button>
      {/if}
    </span>
  </div>

  {#if showVolume}<div class="foot"><VolumeSlider member={row.member} source={row.source} label={`${member.name} ${label || "queue"}`} /></div>{/if}

  {#if open}
    <div class="foot songs">
      {#if canMove}
        <span class="sr-only" id={helpId}>Space picks it up, the arrow keys move it, Space puts it down, Escape puts it back</span>
        <div class="sr-only" aria-live="assertive" aria-atomic="true" data-testid={`fold-said-${row.member}-${row.source}`}>{reorder.said}</div>
      {/if}
      <ol id={`songs-${row.member}-${row.source}`} aria-label={`${what[0].toUpperCase()}${what.slice(1)}, ${songs.length} songs`} bind:this={listEl}>
        {#each shown as s, i (s.id)}
          {@const playing = i === 0 && onStage}
          {@const fx = effectsLabel(s.entry.effects)}
          {@const grip = canMove && moveTargets(songs, s.id, view.me, view.host, pinnedIds).length > 1}
          <li class="fsong" class:current={playing} class:lifted={reorder.lifted === s.id} data-entry={s.id} data-aim={AIM.row(s.id)}>
            {#if grip}
              <button
                class="icon-btn grip"
                data-testid={`fold-grip-${s.id}`}
                aria-label={`Move ${s.entry.title}`}
                aria-pressed={reorder.lifted === s.id}
                aria-describedby={helpId}
                title="Move"
                onkeydown={(e) => reorder.keydown(e, s.id)}
                onpointerdown={(e) => reorder.pointerdown(e, s.id, () => [...(listEl?.querySelectorAll<HTMLElement>("[data-entry]") ?? [])])}
                onblur={(e) => reorder.blur(e.currentTarget, s.id)}
              ><Icon name="grip" size={14} /></button>
            {:else if canMove}
              <span class="grip gap" aria-hidden="true"></span>
            {/if}
            <span class="pos num">{place(songs[i].place)}</span>
            <span class="t trunc"><bdi>{s.entry.title}</bdi>{#if s.entry.repeat.kind !== "off"}<span class="sr-only">, {repeatWords(s.entry.repeat)}</span>{/if}</span>
            {#if i === 0}<span class="tag">{playing ? "playing" : "up first"}</span>{/if}
            {#if s.entry.repeat.kind !== "off"}<span class="chip rep" data-testid={`fold-repeat-${s.id}`} aria-hidden="true"><Icon name="repeat" size={11} />{repeatLabel(s.entry.repeat)}</span>{/if}
            {#if fx}<span class="chip fxchip" aria-hidden="true"><Icon name="sliders" size={11} /><span class="trunc">{fx}</span></span>{/if}
            <span class="dur num">{fmtDuration(s.ms)}</span>
            {#if mine}
              <span class="tools" role="group" aria-label={`Change ${s.entry.title}`}>
                <button class="icon-btn" data-testid={`fold-fx-${s.id}`} data-aim={AIM.effects(s.id)} aria-label={`Effects for ${s.entry.title}`} aria-expanded={fxFor === s.id} aria-controls={`fold-fx-panel-${s.id}`} title="Effects" onclick={() => (fxFor = fxFor === s.id ? null : s.id)}><Icon name="sliders" size={14} /></button>
                <button class="icon-btn" data-testid={`fold-remove-${s.id}`} aria-label={`Remove ${s.entry.title} from the queue`} title="Remove" onclick={() => void remove(s.id)}><Icon name="trash" size={14} /></button>
              </span>
            {/if}
            {#if fxFor === s.id}
              <EffectsPanel id={s.id} effects={s.entry.effects} title={s.entry.title} panelId={`fold-fx-panel-${s.id}`} testid={`fold-fx-panel-${s.id}`} />
            {/if}
          </li>
        {/each}
      </ol>
    </div>
  {/if}
</li>

<style>
  .source {
    --acts: 138px;
    position: relative; display: grid; align-items: center; column-gap: 14px; row-gap: 6px; min-width: 0;
    padding: 8px 10px 8px 12px; border-radius: 12px; background: var(--row); border: 1px solid transparent;
    grid-template-columns: 150px minmax(0, 1.3fr) minmax(0, 1fr) 132px 136px var(--acts);
    grid-template-areas: "who cover more flair state acts";
  }
  .source > * { min-width: 0; }
  .source.mine, .source.stage { background: var(--live-soft); }
  .source.stage { box-shadow: 0 0 20px -8px var(--accent); }
  .source.stage::before { content: ""; position: absolute; left: 0; top: 8px; bottom: 8px; width: 3px; border-radius: 2px; background: var(--live); }
  .source.out { opacity: 0.6; }
  /* A puck sent the member here: a still outline, which no motion setting needs to change. The row keeps the
     focus when it ends, and then the page's :focus-visible ring marks it for a keyboard. */
  .source.picked { outline: 2px solid var(--accent); outline-offset: 2px; }
  .source.next { border-color: color-mix(in srgb, var(--accent) 55%, transparent); border-style: dashed; }
  .source.won { animation: won 1.1s ease-out; }
  @keyframes won {
    0% { box-shadow: 0 0 0 0 color-mix(in srgb, var(--accent) 70%, transparent); transform: scale(1); }
    20% { transform: scale(1.015); }
    100% { box-shadow: 0 0 0 14px transparent; transform: scale(1); }
  }
  :global(:root[data-motion="reduce"]) .source.won { outline: 2px solid var(--accent); outline-offset: 2px; }

  .who { grid-area: who; display: flex; align-items: center; gap: 9px; }
  .lines, .text, .more { display: flex; flex-direction: column; min-width: 0; }
  .name { font-weight: 600; font-size: 13px; }
  .crown { color: var(--amber-text); margin-left: 3px; vertical-align: -1px; }
  .via { font-size: 12px; color: var(--muted); display: flex; align-items: center; gap: 4px; }
  .via :global(svg) { flex: none; }

  .cover { grid-area: cover; display: flex; align-items: center; gap: 10px; }
  .art { flex: none; width: 44px; height: 44px; border-radius: 8px; object-fit: cover; background: var(--surface); }
  .tile { display: inline-grid; place-items: center; color: var(--muted); border: 1px solid var(--hairline); }
  .qstack { color: var(--accent-text); border-color: color-mix(in srgb, var(--accent) 45%, transparent); background: color-mix(in srgb, var(--accent) 22%, var(--surface)); }
  .qstack.many { box-shadow: 4px -4px 0 -1px color-mix(in srgb, var(--accent) 35%, var(--surface)), 8px -8px 0 -2px color-mix(in srgb, var(--accent) 18%, var(--surface)); margin-right: 8px; }
  .text { flex: 1; }
  .title { font-weight: 600; font-size: 13.5px; }
  .sub { font-size: 12px; color: var(--muted); }

  .more { grid-area: more; font-size: 12px; color: var(--muted); gap: 1px; }
  .then { color: var(--text); opacity: 0.8; }

  .flair { grid-area: flair; display: flex; align-items: center; gap: 7px; font-size: 12px; color: var(--muted); }
  .stage .fl, .next .fl { color: var(--accent-text); font-weight: 600; }
  .votes { font-size: 16px; font-weight: 700; color: var(--text); min-width: 2ch; text-align: right; }
  .votes.none { color: var(--muted); font-weight: 500; }
  .count { position: relative; flex: none; }
  .plus1 { position: absolute; left: 50%; top: -6px; font-weight: 800; font-size: 13px; color: var(--accent-text); pointer-events: none; animation: plus1 0.9s ease-out forwards; }
  @keyframes plus1 {
    from { opacity: 0; transform: translate(-50%, 4px) scale(0.8); }
    25% { opacity: 1; transform: translate(-50%, -6px) scale(1.15); }
    to { opacity: 0; transform: translate(-50%, -22px) scale(1); }
  }
  .voters { display: inline-flex; flex: none; }
  .voter { display: inline-flex; margin-left: -4px; border-radius: 50%; box-shadow: 0 0 0 2px var(--row); }
  .voter:first-child { margin-left: 0; }
  .voter.fresh { animation: drop 0.5s cubic-bezier(0.3, 1.6, 0.5, 1); }
  @keyframes drop { from { transform: scale(0) translateY(-8px); } to { transform: none; } }
  :global(:root[data-motion="reduce"]) .voter.fresh { box-shadow: 0 0 0 2px var(--accent); }
  .share { flex: 1; min-width: 16px; height: 4px; border-radius: 2px; background: var(--hairline); overflow: hidden; }
  .share i { display: block; height: 100%; border-radius: 2px; background: var(--live); transition: width 0.5s cubic-bezier(0.3, 0.7, 0.2, 1); }
  .hint { font-size: 11.5px; color: var(--accent-text); line-height: 1.25; }
  .place { font-size: 16px; font-weight: 700; color: var(--text); }
  .turnno {
    width: 18px; height: 18px; border-radius: 50%; display: inline-grid; place-items: center; flex: none;
    font-size: 10.5px; font-weight: 700; background: transparent; border: 1px solid var(--hairline); color: var(--muted);
  }
  .stage .turnno { background: var(--live); color: #fff; border-color: transparent; }
  .next .turnno { border-color: var(--accent); color: var(--accent-text); }

  .state { grid-area: state; display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .state .chip { white-space: nowrap; max-width: 100%; }
  .chip-next { color: var(--accent-text); border-color: var(--accent); background: transparent; }
  .chip-live { color: var(--green-text); border-color: color-mix(in srgb, var(--green) 50%, transparent); background: transparent; }
  .chip-out { color: var(--muted); border-style: dashed; }
  .chip-away { color: var(--amber-text); border-color: color-mix(in srgb, var(--amber) 50%, transparent); background: var(--amber-bg); }
  .note { font-size: 12px; color: var(--muted); white-space: nowrap; }

  .acts { grid-area: acts; display: grid; grid-template-columns: minmax(0, 1fr) 34px; column-gap: 2px; align-items: center; }
  .play { display: inline-flex; justify-content: flex-end; white-space: nowrap; }
  .fold { display: inline-grid; width: 34px; }
  .chev :global(svg) { transition: transform 0.2s; }
  .chev[aria-expanded="true"] :global(svg) { transform: rotate(180deg); }

  .foot { grid-column: 1 / -1; }
  .songs { border-top: 1px solid var(--hairline); padding: 6px 0 2px 164px; }
  .songs ol { display: flex; flex-direction: column; gap: 1px; max-width: 640px; font-size: 12.5px; }
  .fsong { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; min-height: 34px; padding: 3px 6px; border-radius: 8px; position: relative; }
  .fsong.current { background: var(--live-soft); }
  .pos { min-width: 3ch; text-align: right; font-weight: 600; font-size: 11.5px; color: var(--muted); flex: none; }
  .t { flex: 1; min-width: 0; }
  .tag { font-size: 11px; color: var(--accent-text); flex: none; }
  .current .tag { color: var(--green-text); }
  .rep { flex: none; color: var(--accent-text); border-color: var(--accent); background: none; }
  .fxchip { flex: none; max-width: 22ch; min-width: 0; color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); }
  .dur { font-size: 12px; color: var(--muted); flex: none; }
  .tools { display: inline-flex; flex: none; }
  .tools .icon-btn { width: 26px; height: 26px; }
  .grip { width: 26px; height: 26px; flex: none; cursor: grab; touch-action: none; user-select: none; }
  .grip.gap { display: inline-block; cursor: default; }
  .grip[aria-pressed="true"] { cursor: grabbing; }
  .fsong.lifted { outline: 2px solid var(--accent); outline-offset: -2px; background: var(--live-soft); }

  @media (max-width: 999px) {
    .source { --acts: 134px; column-gap: 10px; grid-template-columns: 128px minmax(0, 1.4fr) minmax(0, 0.8fr) 104px 112px var(--acts); }
    .then { display: none; }
    .songs { padding-left: 138px; }
  }
  @media (max-width: 719px) {
    .source {
      --acts: 120px; padding: 8px 10px;
      grid-template-columns: minmax(0, 1.6fr) minmax(0, 0.9fr) 82px var(--acts);
      grid-template-areas: "who flair state acts" "cover more more acts";
    }
    .who { gap: 7px; }
    .lines { flex-direction: row; align-items: baseline; gap: 6px; }
    .name { flex: none; max-width: 60%; }
    .songs { padding-left: 0; }
    .share { display: none; }
  }
</style>

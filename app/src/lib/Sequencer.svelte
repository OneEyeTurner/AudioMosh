<script lang="ts">
  // The host's sequencer: a modal that edits a copy of the sequence the room plays next. Save
  // sends it as `setTurns`, and it plays from the next round. The rules live in `sequencer.ts`.
  import { onMount, tick, untrack } from "svelte";
  import type { Rule } from "./api";
  import { store } from "./store.svelte";
  import { trapTab } from "./dialog";
  import { SKIN_RGB } from "./avatar";
  import { LONG_SONG_MINUTES, MAX_TURN_SEC, MIN_TURN_SEC, TURN_RULE, turnSec } from "./settings";
  import { letters, scheme } from "./ready";
  import {
    MAX_BLOCK, MAX_SLOTS, addBlock, applyPreset, bars, bumpBlock, capped, effectiveEach, fill, fitEach, kindOf, moveBlock, normalize,
    pressed, removeBlock, saveState, say, stepEach, total, unit, type PresetButton,
  } from "./sequencer";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";
  import TurnSlots from "./TurnSlots.svelte";

  const turns = $derived(store.view?.turns ?? null);
  const order = $derived(turns?.order ?? []);
  const members = $derived(store.view?.members ?? []);

  const base = untrack(() => store.view!.turns!);
  const start = normalize(base.next ?? base.rule, base.order);
  let draft = $state<Rule>(start);
  const playing = $derived(turns ? normalize(turns.next ?? turns.rule, order) : start);

  // A following preset is the room's to fill, so it follows who is in the room while the editor is open.
  $effect(() => {
    const o = order;
    untrack(() => {
      if (draft.follows) draft.blocks = fill(draft.follows, o, draft.each);
    });
  });

  // Time slots remember their length and cut while the host flips to Songs and back.
  const firstMs = start.slot.kind === "time" ? start.slot.ms : store.turnSec * 1000;
  let lastMs = $state(firstMs);
  let lastCut = $state(start.slot.kind === "time" ? start.slot.cut : false);
  let timeSec = $state<number | null>(firstMs / 1000);
  const timeError = $derived(draft.slot.kind === "time" && turnSec(timeSec) === null ? TURN_RULE : "");

  let dlg: HTMLDialogElement;
  let heading: HTMLElement;
  let rowEl: HTMLElement;
  let announced = $state("");
  let cur = $state(0);
  let pick = $state<{ orig: Rule; from: number } | null>(null);

  const nameOf = (m: number) => members.find((x) => x.idx === m)?.name ?? "Someone";
  const colorOf = (m: number) => {
    const a = members.find((x) => x.idx === m)?.avatar;
    return a ? SKIN_RGB[a.skin] ?? SKIN_RGB.lime : "#8b93a7";
  };
  const letterOf = (m: number) => {
    const i = order.indexOf(m);
    return i < 0 ? "?" : String.fromCharCode(65 + i);
  };

  const tot = $derived(total(draft.blocks));
  const full = $derived(tot >= MAX_SLOTS);
  const spelled = $derived(letters(draft, order).split(" "));
  const rows = $derived(bars(draft.blocks));
  const out = $derived(order.filter((m) => !draft.blocks.some((b) => b.member === m)));
  const tray = $derived([...out, ...order.filter((m) => !out.includes(m))]);
  const press = $derived(pressed(draft));
  const fit = $derived(draft.follows ? fitEach(draft.follows, order.length) : MAX_BLOCK);
  const each = $derived(draft.follows ? effectiveEach(draft.follows, draft.each, order.length) : draft.each);
  const save = $derived(saveState(draft, playing, timeError));
  const showLong = $derived(draft.slot.kind === "song" || !draft.slot.cut);
  const longMin = $derived(draft.longSongMs / 60_000);
  const longChoices = $derived(LONG_SONG_MINUTES.includes(longMin) ? LONG_SONG_MINUTES : [...LONG_SONG_MINUTES, longMin].sort((a, b) => a - b));
  const past = $derived([...(turns?.past ?? [])].reverse());
  const PRESETS: { id: PresetButton; name: string; sub: string }[] = [
    { id: "inTurn", name: "In turn", sub: "ABAB" },
    { id: "snake", name: "Snake", sub: "ABBA" },
    { id: "shuffle", name: "Shuffle", sub: "new order" },
  ];

  onMount(() => {
    dlg.showModal();
    heading.focus();
  });

  async function onclose() {
    store.sequencerOpen = false;
    await tick();
    document.getElementById("seq-open")?.focus();
  }

  async function focusBlock(i: number) {
    await tick();
    dlg.querySelector<HTMLElement>(`[data-testid="seq-block-${i}"]`)?.focus({ preventScroll: true });
  }

  function apply(rule: Rule | null, text: string) {
    announced = text;
    if (rule) draft = rule;
    return rule !== null;
  }

  function choose(p: PresetButton) {
    apply(applyPreset(draft, p, order), `${PRESETS.find((x) => x.id === p)!.name}: ${letters({ blocks: fill(p === "snake" ? "snake" : "inTurn", order, draft.each) }, order)}. It follows the room.`);
    cur = 0;
  }
  function step(by: 1 | -1) {
    const r = stepEach(draft, order, by);
    if (r) apply(r, `Each member plays ${unit(effectiveEach(r.follows!, r.each, order.length), r.slot)}. ${letters(r, order)}.`);
  }
  function toggleShuffle() {
    draft = { ...draft, shuffle: !draft.shuffle };
    announced = draft.shuffle ? "Shuffle each round is on. The blocks play in a new order each round." : "Shuffle each round is off.";
  }

  function add(m: number, at?: number) {
    const e = addBlock(draft, m, nameOf(m), at);
    if (apply(e.rule, e.say)) cur = e.at;
  }
  function bump(i: number, by: 1 | -1) {
    const e = bumpBlock(draft, i, by, nameOf(draft.blocks[i]?.member));
    apply(e.rule, e.say);
    cur = i;
  }
  function remove(i: number) {
    const m = draft.blocks[i]?.member;
    const e = removeBlock(draft, i, nameOf(m));
    if (!apply(e.rule, e.say)) return;
    pick = null;
    cur = Math.max(0, e.at);
    if (e.at >= 0) void focusBlock(e.at);
    else void tick().then(() => dlg.querySelector<HTMLElement>(`[data-testid="seq-tray-${m}"]`)?.focus());
  }

  function setSlot(kind: "song" | "time") {
    if (kind === draft.slot.kind) return;
    draft = { ...draft, slot: kind === "song" ? { kind: "song" } : { kind: "time", ms: lastMs, cut: lastCut } };
    announced = kind === "song" ? "A slot is one song." : `A slot is a stretch of time, ${lastMs / 1000} seconds.`;
  }
  function setTime() {
    const s = turnSec(timeSec);
    if (s === null || draft.slot.kind !== "time") return;
    lastMs = s * 1000;
    draft = { ...draft, slot: { ...draft.slot, ms: lastMs } };
    announced = `A slot is ${s} seconds.`;
  }
  function setCut(cut: boolean) {
    if (draft.slot.kind !== "time") return;
    lastCut = cut;
    draft = { ...draft, slot: { ...draft.slot, cut } };
    announced = cut ? "The song is cut when time is up." : "The song finishes after time is up.";
  }
  function setLong(min: number) {
    draft = { ...draft, longSongMs: min * 60_000 };
    announced = `A long song ends after ${min} min.`;
  }

  function submit() {
    if (!save.on) return;
    void store.setTurns($state.snapshot(draft) as Rule);
    dlg.close();
  }

  // The keyboard: Space picks a block up, the arrows move it, Space drops it, Escape puts it back.
  function blockKey(e: KeyboardEvent, i: number) {
    const b = draft.blocks[i];
    if (!b) return;
    const name = nameOf(b.member);
    const dir = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    cur = i;
    if (e.key === " ") {
      e.preventDefault();
      if (pick) {
        pick = null;
        announced = say.dropped(name, i, draft.blocks.length);
      } else {
        pick = { orig: $state.snapshot(draft) as Rule, from: i };
        announced = say.pickedUp(name, draft, i);
      }
    } else if (dir) {
      e.preventDefault();
      if (pick) {
        const r = moveBlock(draft, i, i + dir);
        if (r) {
          draft = r;
          cur = i + dir;
          announced = say.moved(name, cur, r.blocks.length);
          void focusBlock(cur);
        }
      } else if (draft.blocks[i + dir]) {
        cur = i + dir;
        void focusBlock(cur);
      }
    } else if (e.key === "+" || e.key === "=") {
      e.preventDefault();
      bump(i, 1);
    } else if (e.key === "-" || e.key === "_") {
      e.preventDefault();
      bump(i, -1);
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      remove(i);
    } else if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      cur = e.key === "Home" ? 0 : draft.blocks.length - 1;
      void focusBlock(cur);
    }
  }

  function dialogKey(e: KeyboardEvent) {
    if (e.key === "Escape" && (pick || drag)) {
      e.preventDefault();
      e.stopPropagation();
      if (drag) return endDrag(false);
      const p = pick!;
      draft = p.orig;
      pick = null;
      cur = p.from;
      announced = say.putBack(nameOf(draft.blocks[p.from].member), p.from, draft.blocks.length);
      void focusBlock(p.from);
      return;
    }
    trapTab(dlg, e);
  }

  // The pointer: drag a tile into the row, or a block along it. A line shows where it lands.
  interface Drag { kind: "tile" | "block"; member: number; from: number; x0: number; y0: number; on: boolean; x: number; y: number; dx: number; dy: number; to: number; over: boolean; w: number; h: number }
  let drag = $state<Drag | null>(null);
  let line = $state<{ left: number; top: number; height: number } | null>(null);
  let noClick = false;

  function down(e: PointerEvent, kind: "tile" | "block", member: number, from: number) {
    if (e.button !== 0 || (e.target as HTMLElement).closest(".mini")) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    drag = { kind, member, from, x0: e.clientX, y0: e.clientY, on: false, x: 0, y: 0, dx: e.clientX - r.left, dy: e.clientY - r.top, to: 0, over: false, w: r.width, h: r.height };
  }
  function dropAt(x: number, y: number, skip: number) {
    const els = [...rowEl.querySelectorAll<HTMLElement>(".bk[data-block]:not(.cont)")].filter((el) => +el.dataset.block! !== skip);
    let i = 0;
    for (const el of els) {
      const r = el.getBoundingClientRect();
      if (y > r.bottom + 14 || (y >= r.top - 14 && x > r.left + r.width / 2)) i++;
    }
    const R = rowEl.getBoundingClientRect();
    const over = x > R.left - 14 && x < R.right + 14 && y > R.top - 14 && y < R.bottom + 14;
    const at = els[i] ?? els[els.length - 1];
    const r = at?.getBoundingClientRect();
    const bar = rowEl.querySelector(".bar")!.getBoundingClientRect();
    const h = r ?? { top: bar.top + 6, height: 106, left: bar.left + 8, right: bar.left + 8 };
    line = over ? { left: (r && i === els.length ? h.right + 3 : h.left - 4) - R.left, top: h.top - R.top, height: h.height } : null;
    return { to: i, over };
  }
  function move(e: PointerEvent) {
    const d = drag;
    if (!d) return;
    if (!d.on) {
      if (Math.hypot(e.clientX - d.x0, e.clientY - d.y0) < 6) return;
      d.on = true;
      announced = say.dragging(nameOf(d.member));
    }
    d.x = e.clientX - d.dx;
    d.y = e.clientY - d.dy;
    Object.assign(d, dropAt(e.clientX, e.clientY, d.kind === "block" ? d.from : -1));
  }
  function endDrag(drop: boolean) {
    const d = drag;
    drag = null;
    line = null;
    if (!d?.on) return;
    noClick = true;
    setTimeout(() => (noClick = false));
    if (!drop || !d.over) return;
    if (d.kind === "tile") add(d.member, d.to);
    else {
      const r = moveBlock(draft, d.from, d.to);
      if (r) {
        draft = r;
        cur = d.to;
        announced = say.moved(nameOf(d.member), d.to, r.blocks.length);
        void focusBlock(d.to);
      }
    }
  }
</script>

<svelte:window onpointermove={move} onpointerup={() => endDrag(true)} />

<dialog bind:this={dlg} class="seq card" data-testid="sequencer" aria-labelledby="seq-title" {onclose} onkeydown={dialogKey}>
  <header>
    <h2 id="seq-title" tabindex="-1" bind:this={heading}>Sequence</h2>
    <span class="muted sub">Round robin · this room</span>
    <button type="button" class="icon-btn" data-testid="seq-close" aria-label="Close the sequencer" onclick={() => dlg.close()}><Icon name="close" /></button>
  </header>

  <div class="body">
    <div class="big" data-testid="seq-letters">
      <p class="spell" aria-label={`Sequence letters: ${letters(draft, order) || "empty"}`}>
        {#each draft.blocks as b, i (i)}<span style:color={colorOf(b.member)} aria-hidden="true">{spelled[i]}</span>{:else}<em>Add a member to start</em>{/each}
      </p>
      <span class="count" class:full><b class="num">{tot}</b> of {MAX_SLOTS} slots</span>
      <span class="meter" aria-hidden="true"><i style:width="{(tot / MAX_SLOTS) * 100}%"></i></span>
    </div>

    <div class="presets">
      <span class="ordseg" role="group" aria-label="Presets">
        {#each PRESETS as p (p.id)}
          <button type="button" data-testid={`seq-preset-${p.id}`} aria-pressed={press === p.id} onclick={() => choose(p.id)}><b>{p.name}</b><small>{p.sub}</small></button>
        {/each}
      </span>
      {#if draft.follows}
        <span class="step" role="group" aria-label="Slots each member plays">
          <span class="lab">each</span>
          <button type="button" class="icon-btn" data-testid="seq-each-dec" aria-label="Each member, one slot fewer" aria-disabled={each <= 1} onclick={() => step(-1)}><Icon name="minus" size={14} /></button>
          <output class="num" data-testid="seq-each">×{each}</output>
          <button type="button" class="icon-btn" data-testid="seq-each-inc" aria-label="Each member, one slot more" aria-disabled={each >= fit} onclick={() => step(1)}><Icon name="plus" size={14} /></button>
        </span>
      {/if}
      <button type="button" class="sw" role="switch" data-testid="seq-shuffle" aria-checked={draft.shuffle} onclick={toggleShuffle}><i></i>Shuffle each round</button>
      <span class="kind" data-testid="seq-kind">{kindOf(draft)}</span>
    </div>
    {#if capped(draft, order.length)}<p class="note" role="status">×{each} each, the most that fits {MAX_SLOTS} slots</p>{/if}

    <div class="slots" role="group" aria-label="Slots">
      <span class="lab" id="seq-slots-l">Slots</span>
      <span class="seg" role="group" aria-labelledby="seq-slots-l">
        <button type="button" data-testid="seq-slot-song" aria-pressed={draft.slot.kind === "song"} onclick={() => setSlot("song")}>Songs</button>
        <button type="button" data-testid="seq-slot-time" aria-pressed={draft.slot.kind === "time"} onclick={() => setSlot("time")}>Time</button>
      </span>
      {#if draft.slot.kind === "time"}
        <label class="tfield">
          <input class="input num" type="number" min={MIN_TURN_SEC} max={MAX_TURN_SEC} step="1" data-testid="seq-time" aria-label="Slot length in seconds" aria-invalid={timeError ? "true" : undefined} aria-describedby={timeError ? "seq-time-error" : undefined} bind:value={timeSec} oninput={setTime} />
          <span class="muted">s a slot</span>
        </label>
        <label class="chk"><input type="checkbox" data-testid="seq-cut" checked={draft.slot.cut} onchange={(e) => setCut(e.currentTarget.checked)} /><span>Cut the song when time is up</span></label>
      {/if}
      {#if showLong}
        <label class="long"><span class="lab">A long song ends after</span>
          <select class="input" data-testid="seq-long" value={longMin} onchange={(e) => setLong(+e.currentTarget.value)}>{#each longChoices as m (m)}<option value={m}>{m} min</option>{/each}</select>
        </label>
      {/if}
    </div>
    {#if timeError}<p class="field-error" id="seq-time-error" role="alert">{timeError}</p>{/if}

    <section aria-labelledby="seq-members-h">
      <div class="sechead">
        <h3 id="seq-members-h">Members</h3>
        <small>{out.length && full ? `${out.map(nameOf).join(", ")} wait${out.length === 1 ? "s" : ""} outside: the sequence is full.` : "Click a tile, or drag it into the row."}</small>
      </div>
      <div class="tray" role="group" aria-label="Members">
        {#each tray as m (m)}
          {@const isOut = out.includes(m)}
          {@const k = draft.blocks.filter((b) => b.member === m).length}
          {@const mem = members.find((x) => x.idx === m)}
          <button
            type="button" class="tile" class:out={isOut} class:lifted={drag?.on && drag.kind === "tile" && drag.member === m}
            style:--c={colorOf(m)} data-testid={`seq-tray-${m}`} aria-disabled={full}
            aria-label={`Add ${nameOf(m)} to the sequence${isOut ? ", not in it yet" : ""}`}
            onpointerdown={(e) => down(e, "tile", m, -1)}
            onclick={() => { if (!noClick) add(m); }}
          >
            {#if mem}<Avatar avatar={mem.avatar} size={30} />{/if}
            <span class="tl"><b><span class="lt">{letterOf(m)}</span> {nameOf(m)}</b><small>{isOut ? (full ? "Waiting: sequence full" : "Not in the sequence") : `${k} block${k === 1 ? "" : "s"}`}</small></span>
          </button>
        {/each}
      </div>
    </section>

    <section aria-labelledby="seq-row-h">
      <div class="sechead"><h3 id="seq-row-h">Row</h3><small>Bars of 16 slots. Each block plays its slots, left to right.</small></div>
      <div class="row" role="list" aria-label="Sequence" bind:this={rowEl}>
        {#each rows as segs, k (k)}
          <div class="bar" role="presentation">
            {#each { length: 16 } as _, j (j)}<span class="pad" class:g={(j >> 2) & 1} style:grid-column={j + 1} aria-hidden="true">{k * 16 + j + 1}</span>{/each}
            {#if !draft.blocks.length && k === 0}<span class="hint0">Drag members here, or click a tile.</span>{/if}
            {#each segs as s (`${s.block}-${s.cont}`)}
              {@const b = draft.blocks[s.block]}
              {@const lifted = drag?.on && drag.kind === "block" && drag.from === s.block}
              {#if s.cont}
                <div class="bk cont" class:lifted data-block={s.block} style:grid-column="{s.col} / span {s.span}" style:--c={colorOf(b.member)} aria-hidden="true"><span class="lt">{letterOf(b.member)}</span></div>
              {:else}
                {@const mem = members.find((x) => x.idx === b.member)}
                <div
                  class="bk" class:picked={pick && cur === s.block} class:lifted class:one={b.slots === 1}
                  role="listitem" data-block={s.block} style:grid-column="{s.col} / span {s.span}" style:--c={colorOf(b.member)}
                  onpointerdown={(e) => down(e, "block", b.member, s.block)}
                >
                  <button
                    type="button" class="bk-main" data-testid={`seq-block-${s.block}`} tabindex={s.block === Math.min(cur, draft.blocks.length - 1) ? 0 : -1}
                    aria-pressed={!!pick && cur === s.block}
                    aria-label={`${nameOf(b.member)}, ${unit(b.slots, draft.slot)}, place ${s.block + 1} of ${draft.blocks.length}`}
                    onkeydown={(e) => blockKey(e, s.block)} onfocus={() => (cur = s.block)}
                  >
                    <span class="grip" aria-hidden="true"></span>
                    {#if mem}<Avatar avatar={mem.avatar} size={26} />{/if}
                    <b class="lt" aria-hidden="true">{letterOf(b.member)}</b>
                  </button>
                  <span class="cnt">
                    <button type="button" class="mini" tabindex="-1" aria-label={`${nameOf(b.member)}, one fewer`} aria-disabled={b.slots <= 1} onclick={() => bump(s.block, -1)}><Icon name="minus" size={11} /></button>
                    <output class="num">×{b.slots}</output>
                    <button type="button" class="mini" tabindex="-1" aria-label={`${nameOf(b.member)}, one more`} aria-disabled={b.slots >= MAX_BLOCK || full} onclick={() => bump(s.block, 1)}><Icon name="plus" size={11} /></button>
                  </span>
                  <button type="button" class="mini rm" tabindex="-1" data-testid={`seq-remove-${s.block}`} aria-label={`Remove ${nameOf(b.member)} from the sequence`} onclick={() => remove(s.block)}><Icon name="close" size={10} /></button>
                </div>
              {/if}
            {/each}
          </div>
        {/each}
        {#if line}<i class="dropline" style:left="{line.left}px" style:top="{line.top}px" style:height="{line.height}px"></i>{/if}
      </div>
      <p class="help">Space picks a block up, the arrow keys move it, Space drops it. + and − change its count. Delete removes it. {full ? `The row holds ${MAX_SLOTS} slots, and it is full.` : `A block holds ${MAX_BLOCK} slots, the row ${MAX_SLOTS}.`}</p>
    </section>

    {#if turns}
      <section class="lane" aria-label="This round">
        <div class="sechead"><h3>This round</h3><small>Round {turns.round} · {scheme(turns.rule, order)}{turns.next ? " · the saved sequence plays from the next round" : ""}</small></div>
        {#if turns.now.length}<TurnSlots played={turns.now} at={turns.at} label="This round" size="lane" />{:else}<p class="muted small">Nothing has played yet.</p>{/if}
      </section>
      {#each past as round, k (k)}
        {@const n = turns.round - 1 - k}
        <section class="lane" aria-label={`Round ${n}`}>
          <div class="sechead"><h3>Round {n}</h3></div>
          <TurnSlots played={round} at={null} label={`Round ${n}`} size="lane" />
        </section>
      {/each}
    {/if}
  </div>

  <p class="sr-only" role="status" aria-live="polite" data-testid="seq-live">{announced}</p>

  <footer>
    <span class="foot" class:bad={!save.on && draft.blocks.length === 0} data-testid="seq-note">{save.why}</span>
    <button type="button" class="btn" data-testid="seq-cancel" onclick={() => dlg.close()}>Cancel</button>
    <button type="button" class="btn btn-primary" data-testid="seq-save" disabled={!save.on} onclick={submit}>Save</button>
  </footer>
</dialog>

{#if drag?.on}
  <div class="ghost tile" style:--c={colorOf(drag.member)} style:left="{drag.x}px" style:top="{drag.y}px" style:width="{drag.w}px" style:height="{drag.h}px" aria-hidden="true">
    {#if members.find((x) => x.idx === drag!.member)}<Avatar avatar={members.find((x) => x.idx === drag!.member)!.avatar} size={26} />{/if}
    <b class="lt">{letterOf(drag.member)}</b>
  </div>
{/if}

<style>
  .seq { width: min(1040px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 0; margin: auto; color: var(--text); box-shadow: var(--shadow); overflow: hidden; }
  .seq[open] { display: flex; flex-direction: column; }
  .seq::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  header { display: flex; align-items: baseline; gap: 12px; padding: 14px 18px; border-bottom: 1px solid var(--border); }
  header h2 { margin: 0; font-size: 18px; }
  header h2:focus { outline: none; }
  header .sub { flex: 1; font-size: 14px; }
  header .icon-btn { align-self: center; }
  /* `flex: 1` would make the body's basis 0 inside a dialog whose height is only capped, and WebKit then collapses it. */
  .body { flex: 1 1 auto; min-height: 0; overflow: auto; display: flex; flex-direction: column; gap: 16px; padding: 16px 18px; }
  footer { display: flex; align-items: center; gap: 10px; padding: 12px 18px; border-top: 1px solid var(--border); }
  .foot { flex: 1; color: var(--muted); font-size: 13px; }
  .foot.bad { color: var(--amber-text); }
  .lab { color: var(--muted); font-size: 13px; font-weight: 500; }
  .help, .note { font-size: 12.5px; color: var(--muted); margin-top: 8px; }
  .note { margin: -6px 0 0; color: var(--amber-text); }
  .small { font-size: 13px; }
  .field-error { margin: -8px 0 0; color: var(--red-text); font-size: 12.5px; }

  .big { display: flex; align-items: baseline; gap: 18px; flex-wrap: wrap; padding: 12px 16px; border-radius: var(--radius); background: var(--live-soft); border: 1px solid color-mix(in srgb, var(--accent) 35%, var(--border)); }
  .spell { flex: 1; min-width: 0; font-size: 34px; font-weight: 800; letter-spacing: 0.1em; line-height: 1.15; overflow-wrap: anywhere; }
  .spell span { margin-right: 0.5em; display: inline-block; }
  .spell em { font-style: normal; color: var(--muted); font-size: 18px; letter-spacing: 0; font-weight: 600; }
  .count { font-size: 14px; font-weight: 600; color: var(--muted); white-space: nowrap; }
  .count b { color: var(--text); font-size: 20px; }
  .count.full b { color: var(--amber-text); }
  .meter { flex: 1 0 100%; height: 4px; border-radius: 2px; background: var(--border); overflow: hidden; }
  .meter i { display: block; height: 100%; background: var(--live); }

  .presets, .slots { display: flex; align-items: center; flex-wrap: wrap; gap: 10px 16px; }
  .kind { margin-left: auto; color: var(--accent-text); font-weight: 600; font-size: 14px; }
  .ordseg { display: grid; grid-template-columns: repeat(3, 1fr); gap: 2px; padding: 3px; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .ordseg button { display: flex; flex-direction: column; align-items: center; justify-content: center; min-width: 86px; min-height: 40px; padding: 2px 8px; border: 0; border-radius: 7px; background: transparent; color: var(--muted); line-height: 1.15; }
  .ordseg b { font-size: 13.5px; color: var(--text); }
  .ordseg small { font-size: 10.5px; letter-spacing: 0.06em; }
  .ordseg button[aria-pressed="true"] { background: var(--accent-strong); color: #e9e2ff; }
  .ordseg button[aria-pressed="true"] b { color: #fff; }
  .seg { display: inline-flex; padding: 3px; gap: 2px; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .seg button { min-height: 26px; padding: 0 12px; background: transparent; border: 0; border-radius: 7px; color: var(--muted); font-weight: 500; font-size: 13px; }
  .seg button[aria-pressed="true"] { background: var(--accent-strong); color: #fff; }
  .step { display: inline-flex; align-items: center; gap: 2px; }
  .step .lab { margin-right: 6px; }
  .step output { min-width: 2.4ch; text-align: center; font-weight: 700; }
  .sw { display: inline-flex; align-items: center; gap: 8px; min-height: 30px; padding: 0; background: none; border: 0; font-weight: 500; }
  .sw i { position: relative; width: 36px; height: 20px; border-radius: 999px; background: var(--border); transition: background 0.15s; flex: none; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #fff; transition: transform 0.15s; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.4); }
  .sw[aria-checked="true"] i { background: var(--accent-strong); }
  .sw[aria-checked="true"] i::after { transform: translateX(16px); }
  .tfield, .long, .chk { display: inline-flex; align-items: center; gap: 8px; }
  .tfield input { width: 84px; }
  .long select { width: auto; min-width: 90px; }
  .chk { cursor: pointer; font-size: 13px; }
  .chk input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; }

  .sechead { display: flex; align-items: baseline; gap: 10px; flex-wrap: wrap; margin-bottom: 8px; }
  .sechead h3 { font-size: 12px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }
  .sechead small { color: var(--muted); font-size: 13px; }
  .tray { display: flex; flex-wrap: wrap; gap: 8px; }
  .tile { position: relative; display: flex; align-items: center; gap: 8px; min-width: 128px; padding: 6px 12px 6px 8px; border-radius: 11px; text-align: left; touch-action: none; user-select: none; cursor: grab; background: color-mix(in srgb, var(--c) 30%, var(--surface-2)); border: 2px solid color-mix(in srgb, var(--c) 70%, transparent); box-shadow: 0 3px 0 color-mix(in srgb, var(--c) 40%, #000); }
  .tile :global(svg) { border-radius: 50%; flex: none; }
  .tl { display: flex; flex-direction: column; line-height: 1.15; }
  .tl b { font-size: 15px; }
  .tl small { font-size: 11px; color: var(--muted); }
  .tile.out { border-style: dashed; }
  .tile.out small { color: var(--amber-text); }
  .tile:hover:not([aria-disabled="true"]) { background: color-mix(in srgb, var(--c) 42%, var(--surface-2)); }
  .tile:active:not([aria-disabled="true"]) { box-shadow: 0 1px 0 color-mix(in srgb, var(--c) 40%, #000); transform: translateY(2px); }
  .tile.lifted, .bk.lifted { opacity: 0.3; }
  .lt { color: color-mix(in srgb, var(--c) 85%, var(--text)); font-weight: 700; }
  .ghost { position: fixed; z-index: 99; pointer-events: none; opacity: 0.92; transform: rotate(2deg) scale(1.04); box-shadow: 0 14px 30px rgba(0, 0, 0, 0.5); justify-content: center; }

  .row { position: relative; display: flex; flex-direction: column; gap: 8px; }
  .bar { position: relative; display: grid; grid-template-columns: repeat(16, minmax(0, 1fr)); grid-template-rows: 106px; padding: 6px 8px; border-radius: 12px; background: var(--bg); border: 1px solid var(--border); }
  .bar > :global(*) { grid-row: 1; }
  .pad { margin: 2px; border-radius: 7px; background: var(--surface-2); border: 1px solid var(--border); display: flex; align-items: flex-end; padding: 2px 5px; font-size: 9.5px; color: var(--muted); }
  .pad.g { background: color-mix(in srgb, var(--surface-2) 70%, var(--text) 5%); }
  .hint0 { grid-column: 1 / -1; align-self: center; text-align: center; color: var(--muted); z-index: 1; }
  .bk { position: relative; z-index: 1; margin: 2px; border-radius: 9px; touch-action: none; user-select: none; cursor: grab; background: color-mix(in srgb, var(--c) 34%, var(--surface-2)); border: 2px solid color-mix(in srgb, var(--c) 78%, transparent); box-shadow: 0 3px 0 color-mix(in srgb, var(--c) 40%, #000); min-width: 0; }
  .bk.cont { cursor: default; margin-left: 0; border-left: 0; border-radius: 0 9px 9px 0; display: grid; place-items: center; font-size: 11px; }
  .bk-main { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; padding: 3px 2px 26px; gap: 1px; background: none; border: 0; border-radius: 7px; color: inherit; cursor: inherit; }
  .bk-main:focus-visible { outline: none; }
  .bk:has(.bk-main:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }
  .grip { align-self: flex-start; margin-left: 4px; height: 10px; width: 22px; background: radial-gradient(circle, color-mix(in srgb, var(--text) 55%, transparent) 1.1px, transparent 1.4px) 0 0 / 6px 5px; opacity: 0.8; }
  .bk-main :global(svg) { border-radius: 50%; margin-top: 2px; }
  .bk-main b { font-size: 17px; line-height: 1; }
  .cnt { position: absolute; left: 0; right: 0; bottom: 3px; display: flex; align-items: center; justify-content: center; z-index: 2; }
  .cnt output { font-size: 12px; font-weight: 800; min-width: 17px; text-align: center; }
  .mini { width: 15px; height: 20px; padding: 0; display: inline-grid; place-items: center; border: 0; border-radius: 6px; background: rgba(0, 0, 0, 0.22); color: var(--text); }
  .mini:hover:not([aria-disabled="true"]) { background: var(--accent-strong); color: #fff; }
  .rm { position: absolute; top: 2px; right: 2px; z-index: 2; width: 16px; height: 16px; background: transparent; color: var(--muted); }
  .rm:hover { background: var(--red-strong); color: #fff; }
  .bk.one .mini { width: 12px; }
  .bk.one .cnt output { min-width: 0; font-size: 10px; }
  .bk.picked { transform: translateY(-5px); z-index: 3; border-color: var(--text); box-shadow: 0 10px 18px rgba(0, 0, 0, 0.45), 0 0 0 3px var(--accent); }
  .dropline { position: absolute; width: 4px; border-radius: 2px; background: var(--accent-text); box-shadow: 0 0 10px var(--accent); pointer-events: none; z-index: 5; }

  @media (max-width: 899px) {
    .bk.one .cnt output { display: none; }
  }
  @media (max-width: 719px) {
    .spell { font-size: 26px; }
    .body { padding: 12px; }
    .kind { margin-left: 0; }
  }
</style>

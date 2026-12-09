<script lang="ts">
  // Your alien's temperament, as a sheet that rises from the bottom of the window. Tabs: Yours (a
  // preview, five sliders, presets and the bubble tint), Looks (wear a saved look in a click) and
  // Everyone (each member's, read only).
  // Every change saves at once, as the alien maker does. The preview alien dances while the sheet
  // is open, as hard as its Party step says, so the slider is felt. "Try it" shows a line in the
  // sheet only: nothing in here is ever sent to the room.
  import { onMount, tick, untrack } from "svelte";
  import { store } from "./store.svelte";
  import * as api from "./api";
  import { vars } from "./actions";
  import { trapTab } from "./dialog";
  import { decode, palette } from "./look";
  import {
    DEFAULT_TEMPERAMENT, DEFAULT_TINT, FEELINGS, FINISHES, PLACEHOLDER_LINE, PRESETS, TINT_COLORS, TRAITS,
    finishLabel, randomTemperament, sameTemperament, shareBar, summary, swayOf, tintLabel, titleOf,
    feelingInfo, type Finish, type Preview, type Temperament, type TintColor, type TraitKey,
  } from "./feelings";
  import { radioKeys, radioTarget } from "./radio";
  import Avatar from "./Avatar.svelte";
  import SavedLooks from "./SavedLooks.svelte";
  import FeelBubble from "./FeelBubble.svelte";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";
  import MyMenuAlien from "./MyMenuAlien.svelte";

  /** The tabs, in order. Another tab is one more entry here and one more branch in the panel below. */
  const TABS = [
    { id: "yours", label: "Yours" },
    { id: "looks", label: "Looks" },
    { id: "everyone", label: "Everyone" },
  ] as const;
  type TabId = (typeof TABS)[number]["id"];

  let dlg: HTMLDialogElement;
  let tab = $state<TabId>("yours");

  const look = $derived(decode(store.settings.look, store.settings.avatar));
  const skin = $derived(palette(look).skin);
  const tint = $derived(store.settings.bubbleTint ?? DEFAULT_TINT);

  // What the sliders show. A drag changes it at once (the preview follows), and the change saves
  // when the drag ends. Between those, a settings update must not pull it back.
  let draft = $state<Temperament>({ ...(store.settings.temperament ?? DEFAULT_TEMPERAMENT) });
  let touching = false;
  $effect(() => {
    const saved = store.settings.temperament ?? DEFAULT_TEMPERAMENT;
    if (!untrack(() => touching)) draft = { ...saved };
  });
  const sway = $derived(swayOf(draft.party));

  /** What a screen reader hears after a change. */
  let said = $state("");

  function set(next: Temperament, what: string) {
    draft = next;
    touching = false;
    said = `${what} Saved.`;
    void store.saveTemperament({ ...next });
  }

  function slide(key: TraitKey, e: Event & { currentTarget: HTMLInputElement }) {
    touching = true;
    draft = { ...draft, [key]: Number(e.currentTarget.value) as Temperament[TraitKey] };
  }
  function slid(key: TraitKey) {
    const t = TRAITS.find((x) => x.key === key)!;
    set(draft, `${t.name}: ${t.steps[draft[key]]}.`);
  }

  function preset(id: string) {
    if (id === "random") {
      const next = randomTemperament(Math.random);
      return set(next, `Random: ${titleOf(next)}.`);
    }
    const p = PRESETS.find((x) => x.id === id)!;
    set({ ...p.steps }, `${p.label}: ${titleOf(p.steps)}.`);
  }

  function pickFinish(finish: Finish) {
    said = `Tint finish: ${finishLabel(finish)}. Saved.`;
    void store.saveTint({ ...tint, finish });
  }
  function pickColor(color: TintColor) {
    said = `Tint color: ${tintLabel(color)}. Saved.`;
    void store.saveTint({ ...tint, color });
  }

  // The share bar and Try it ask the backend, which says nothing to the room. Until it can, the bar
  // stays hidden and Try it shows a fixed line.
  let preview = $state<Preview | null>(null);
  let barFailed = $state(false);
  let asked = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const t = { ...draft };
    clearTimeout(timer);
    timer = setTimeout(() => void refresh(t), 160);
  });
  async function refresh(t: Temperament) {
    if (untrack(() => barFailed)) return;
    const mine = ++asked;
    try {
      const p = await api.temperPreview(t);
      if (mine === asked) preview = p;
    } catch {
      barFailed = true;
      preview = null;
    }
  }
  const bar = $derived(preview ? shareBar(preview.shares) : []);

  const HELLO = { text: "Hello, earthlings. This is how I talk.", feeling: "plain" as const, auto: false };
  let sample = $state<{ text: string; feeling: Preview["line"]["feeling"]; auto: boolean }>(HELLO);
  let tries = $state(0);
  async function tryIt() {
    let line = PLACEHOLDER_LINE;
    try {
      line = (await api.temperPreview({ ...draft })).line;
    } catch {
      // The placeholder stands in.
    }
    sample = { ...line, auto: true };
    tries++;
    said = `Preview, ${feelingInfo(line.feeling).label.toLowerCase()}: ${line.text}`;
  }

  // The tabs: arrows move and select, as in Settings.
  function onTabKeys(e: KeyboardEvent) {
    const at = TABS.findIndex((t) => t.id === tab);
    const to = radioTarget(e.key, at, TABS.length);
    if (to === null || e.key === " " || e.key === "Enter") return;
    e.preventDefault();
    tab = TABS[to].id;
    dlg.querySelector<HTMLElement>(`#temper-tab-${tab}`)?.focus();
  }

  const members = $derived(store.view?.members ?? []);

  onMount(() => {
    dlg.showModal();
    return () => clearTimeout(timer);
  });

  // Esc, the close button and a click on the backdrop all end here. Focus goes back to what opened
  // the sheet, or to the button the page shows now for it, since a room may have come or gone.
  async function onclose() {
    const from = store.temperFrom;
    store.temperOpen = false;
    store.temperFrom = null;
    await tick();
    const back = from?.isConnected
      ? from
      : (document.querySelector<HTMLElement>('[data-testid="temper-open"]') ?? document.querySelector<HTMLElement>('[data-testid="settings-temper-open"]'));
    back?.focus();
  }

  const FINISH_ID = "temper-finish";
  const COLOR_ID = "temper-color";
  let finishGroup = $state<HTMLDivElement>();
  let colorGroup = $state<HTMLDivElement>();
  const swatch = (c: TintColor) => (c === "alien" ? skin : c === "rainbow" ? "" : `var(--t-${c})`);
</script>

<dialog
  bind:this={dlg}
  class="temper card"
  data-testid="temper-sheet"
  aria-labelledby="temper-title"
  {onclose}
  onkeydown={(e) => trapTab(dlg, e)}
  onclick={(e) => { if (e.target === dlg) dlg.close(); }}
>
  <div class="grab" aria-hidden="true"></div>
  <div class="head">
    <h2 id="temper-title">Temperament</h2>
    <div class="tabs" role="tablist" aria-label="Temperament and looks">
      {#each TABS as t (t.id)}
        <button
          type="button"
          role="tab"
          class="tab"
          id={`temper-tab-${t.id}`}
          data-testid={`temper-tab-${t.id}`}
          aria-selected={tab === t.id}
          aria-controls={`temper-panel-${t.id}`}
          tabindex={tab === t.id ? 0 : -1}
          onclick={() => (tab = t.id)}
          onkeydown={onTabKeys}
        >{t.label}</button>
      {/each}
    </div>
    <button type="button" class="icon-btn x" data-testid="temper-close" aria-label="Close temperament" onclick={() => dlg.close()}><Icon name="close" /></button>
  </div>

  {#each TABS as t (t.id)}
    <div class="panel" role="tabpanel" id={`temper-panel-${t.id}`} aria-labelledby={`temper-tab-${t.id}`} hidden={tab !== t.id}>
      {#if t.id === "yours"}
        <div class="body">
          <div class="hero">
            <div class="stagebox">
              <div class="say">
                {#key tries}
                  <FeelBubble text={sample.text} feeling={sample.feeling} auto={sample.auto} finish={tint.finish} color={tint.color} {skin} data-testid="temper-sample" data-feeling-sample={sample.feeling} />
                {/key}
              </div>
              <Avatar {look} size={96} mood="dance" {sway} />
            </div>
            <div>
              <p class="title" data-testid="temper-title">{titleOf(draft)}</p>
              <p class="sum" data-testid="temper-summary">{summary(draft)}</p>
              {#if bar.length}
                <p class="sum gap">When a new song starts, it feels:</p>
                <div class="shares" aria-hidden="true" data-testid="temper-shares">
                  {#each bar as s (s.feeling)}<i style:width={`${(s.share * 100).toFixed(1)}%`} style:--hue={s.feeling === "plain" ? "var(--muted)" : `var(--f-${s.feeling})`}></i>{/each}
                </div>
                <ul class="legend">
                  {#each bar as s (s.feeling)}<li style:--hue={s.feeling === "plain" ? "var(--muted)" : `var(--f-${s.feeling})`}><i></i>{feelingInfo(s.feeling).label} {Math.round(s.share * 100)}%</li>{/each}
                </ul>
              {/if}
              <button type="button" class="btn btn-sm try" data-testid="temper-try" onclick={() => void tryIt()}>Try it</button>
              <span class="help try-note">Shown here only. Nothing is sent to the room.</span>
            </div>
            <fieldset class="presets">
              <legend>Start from</legend>
              {#each PRESETS as p (p.id)}
                <button type="button" class="chip pre" data-testid={`temper-preset-${p.id}`} aria-pressed={sameTemperament(p.steps, draft)} onclick={() => preset(p.id)}>{p.label}</button>
              {/each}
              <button type="button" class="chip pre" data-testid="temper-preset-random" onclick={() => preset("random")}>Random</button>
            </fieldset>
          </div>

          <div class="traits">
            {#each TRAITS as tr (tr.key)}
              {@const v = draft[tr.key]}
              <div class="trait">
                <div class="top">
                  <label for={`temper-trait-${tr.key}`}>{tr.name}</label>
                  <span class="what">{tr.what}</span>
                  <output for={`temper-trait-${tr.key}`}>{tr.steps[v]}</output>
                </div>
                <div class="slide">
                  <span aria-hidden="true">{tr.steps[0]}</span>
                  <input
                    id={`temper-trait-${tr.key}`}
                    class="range"
                    type="range"
                    min="0"
                    max="4"
                    step="1"
                    value={v}
                    aria-valuetext={`${tr.steps[v]}, ${v + 1} of 5`}
                    aria-describedby={`temper-drives-${tr.key}`}
                    data-testid={`temper-trait-${tr.key}`}
                    use:vars={{ "--fill": `${v * 25}%` }}
                    oninput={(e) => slide(tr.key, e)}
                    onchange={() => slid(tr.key)}
                  />
                  <span aria-hidden="true">{tr.steps[4]}</span>
                </div>
                <p class="drives" id={`temper-drives-${tr.key}`}>{tr.at(v)}</p>
              </div>
            {/each}
          </div>

          <div class="tint">
            <h3 class="legend-title" id="temper-tint-title">Bubble tint</h3>
            <div class="finishes" role="radiogroup" tabindex="-1" aria-labelledby={FINISH_ID + "-label"} bind:this={finishGroup} onkeydown={(e) => finishGroup && radioKeys(e, finishGroup, (i) => pickFinish(FINISHES[i].value))}>
              <span class="sub" id={FINISH_ID + "-label"}>Finish</span>
              <div class="row">
                {#each FINISHES as f (f.value)}
                  <!-- The group's keydown handler takes the keys: arrows, Home, End, Space and Enter. -->
                  <!-- svelte-ignore a11y_click_events_have_key_events -->
                  <div class="pick fin" role="radio" aria-checked={tint.finish === f.value} tabindex={tint.finish === f.value ? 0 : -1} data-testid={`tint-finish-${f.value}`} onclick={() => pickFinish(f.value)}>{f.label}</div>
                {/each}
              </div>
            </div>
            <div class="colors" role="radiogroup" tabindex="-1" aria-labelledby={COLOR_ID + "-label"} bind:this={colorGroup} onkeydown={(e) => colorGroup && radioKeys(e, colorGroup, (i) => pickColor(TINT_COLORS[i].value))}>
              <span class="sub" id={COLOR_ID + "-label"}>Color</span>
              <div class="row">
                {#each TINT_COLORS as c (c.value)}
                  <!-- svelte-ignore a11y_click_events_have_key_events -->
                  <div class="pick col" role="radio" aria-checked={tint.color === c.value} aria-label={c.label} title={c.label} tabindex={tint.color === c.value ? 0 : -1} data-testid={`tint-color-${c.value}`} onclick={() => pickColor(c.value)}>
                    <span class="sw" class:rainbow={c.value === "rainbow"} style:background={c.value === "rainbow" ? undefined : swatch(c.value)}></span>
                  </div>
                {/each}
              </div>
            </div>
            <p class="help">Your tint goes around your bubbles, or shines across them. The border, the badge and the words keep the feeling's color.</p>
            <div class="specimens" role="group" aria-label="Your bubbles, one per feeling">
              {#each FEELINGS as f (f.name)}
                <FeelBubble text={f.label} feeling={f.name} finish={tint.finish} color={tint.color} {skin} still data-testid={`temper-specimen-${f.name}`} />
              {/each}
            </div>
          </div>
        </div>
      {:else if t.id === "looks"}
        <div class="looks">
          <Avatar {look} size={64} label="Your alien" />
          <SavedLooks compact say={(text) => (said = text)} />
          <p class="help">Make your alien and your saucer, and save up to three looks in Settings, Profile. Wear one here in a click, and friends in your room see it within a few seconds. A room hosted on an older AudioMosh shows the nearest alien and saucer that version can draw.</p>
        </div>
      {:else if t.id === "everyone"}
        <div class="room">
          {#if members.length}
            <ul class="members">
              {#each members as m (m.idx)}
                {@const tm = m.temperament}
                <li class="who" data-testid={`temper-member-${m.idx}`} data-shared={tm !== null}>
                  <Avatar look={decode(m.look, m.avatar)} size={30} seed={m.idx} />
                  <div class="info">
                    <p class="name"><bdi>{m.name}</bdi>{#if m.idx === store.view?.me}<span class="muted">{" · you"}</span>{/if}</p>
                    {#if tm}
                      <ul class="meters">
                        {#each TRAITS as tr (tr.key)}
                          <li class="meter">
                            <span class="lbl">{tr.name}</span>
                            <span class="bars" aria-hidden="true">{#each [0, 1, 2, 3, 4] as i (i)}<i class:on={i <= tm[tr.key]}></i>{/each}</span>
                            <span class="sr-only">: {tr.steps[tm[tr.key]]}</span>
                          </li>
                        {/each}
                      </ul>
                    {:else}
                      <p class="muted meters">Shares no temperament: an older AudioMosh.</p>
                    {/if}
                  </div>
                  {#if tm}<p class="muted ttl">{titleOf(tm)}</p>{/if}
                </li>
              {/each}
            </ul>
          {:else}
            <p class="muted empty">Join a room to see everyone's temperament.</p>
          {/if}
        </div>
      {/if}
    </div>
  {/each}
  <p class="saved" role="status" data-testid="temper-saved">{said || "Changes save at once, and the room sees your alien act this way."}</p>
  <Toasts />
  <MyMenuAlien />
</dialog>

<style>
  .temper {
    width: min(1060px, 100vw); max-width: 100vw; max-height: min(88vh, 780px); margin: auto auto 0; padding: 0;
    overflow: auto; color: var(--text); border-radius: 18px 18px 0 0; border-bottom: 0;
    box-shadow: 0 -10px 40px rgba(0, 0, 0, 0.35); animation: sheet-up 260ms cubic-bezier(0.2, 0.9, 0.3, 1);
  }
  .temper:not([open]) { display: none; }
  .temper::backdrop { background: rgba(5, 6, 10, 0.5); }
  @keyframes sheet-up { from { transform: translateY(40px); opacity: 0.4; } }
  .grab { width: 42px; height: 4px; margin: 8px auto 0; border-radius: 2px; background: var(--border); }
  .head { display: flex; align-items: center; gap: 12px; padding: 10px 18px 0; }
  h2 { margin: 0; font-size: 16px; }
  .tabs { display: flex; gap: 2px; padding: 3px; background: var(--field); border-radius: 999px; }
  .tab { min-height: 28px; padding: 0 14px; background: transparent; border: 0; border-radius: 999px; color: var(--muted); font-weight: 500; }
  .tab:hover:not([aria-selected="true"]) { color: var(--text); }
  .tab[aria-selected="true"] { background: var(--accent-strong); color: #fff; }
  .x { margin-left: auto; }
  .panel[hidden] { display: none; }

  .body { display: grid; grid-template-columns: 220px minmax(0, 1fr) 280px; gap: 22px; padding: 12px 18px 14px; }
  .hero { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .stagebox {
    display: flex; flex-direction: column; align-items: center; justify-content: flex-end; gap: 16px; min-height: 196px; padding: 12px 10px;
    border-radius: 12px; background: radial-gradient(80% 70% at 50% 75%, color-mix(in srgb, var(--accent) 22%, transparent), transparent), var(--surface-2);
    border: 1px solid var(--border);
  }
  .say { display: flex; align-items: flex-end; justify-content: center; min-height: 66px; padding-top: 10px; }
  .title { margin: 0; font-size: 16px; font-weight: 700; }
  .sum { margin: 2px 0 0; color: var(--muted); font-size: 12.5px; }
  .sum.gap { margin-top: 8px; }
  .shares { display: flex; height: 10px; margin-top: 6px; border-radius: 5px; overflow: hidden; }
  .shares i { display: block; height: 100%; background: var(--hue); }
  .legend { display: flex; flex-wrap: wrap; gap: 2px 9px; margin: 5px 0 0; font-size: 11.5px; color: var(--muted); }
  .legend i { display: inline-block; width: 8px; height: 8px; margin-right: 4px; border-radius: 2px; background: var(--hue); }
  .try { margin-top: 10px; }
  .try-note { display: block; margin-top: 4px; }
  .presets { display: flex; flex-wrap: wrap; gap: 6px; margin: 0; padding: 0; border: 0; min-width: 0; }
  .presets legend { padding: 0; margin-bottom: 5px; font-weight: 600; font-size: 13px; }
  .pre { padding: 3px 10px; cursor: pointer; font-size: 12.5px; color: var(--text); }
  .pre:hover { background: var(--control); }
  .pre[aria-pressed="true"] { border-color: var(--accent); color: var(--accent-text); }

  .trait { padding: 7px 0 8px; border-top: 1px solid var(--border); }
  .trait:first-child { border-top: 0; padding-top: 0; }
  .top { display: flex; align-items: baseline; gap: 8px; }
  .top label { font-weight: 650; }
  .what { color: var(--muted); font-size: 12px; }
  output { margin-left: auto; color: var(--accent-text); font-weight: 600; font-size: 12.5px; }
  .slide { display: grid; grid-template-columns: 78px minmax(0, 1fr) 78px; align-items: center; gap: 8px; margin: 2px 0; color: var(--muted); font-size: 11.5px; }
  .slide span:last-child { text-align: right; }
  .drives { margin: 0; font-size: 12px; color: var(--muted); }

  .tint { min-width: 0; }
  .legend-title { margin: 0 0 4px; font-size: 14px; font-weight: 650; }
  .sub { display: block; margin: 6px 0 4px; font-size: 12px; color: var(--muted); }
  .row { display: flex; flex-wrap: wrap; gap: 4px; }
  .fin { display: inline-flex; align-items: center; min-height: 30px; padding: 0 12px; font-size: 13px; }
  .col { display: grid; place-items: center; width: 34px; height: 34px; }
  .sw { display: block; width: 22px; height: 22px; border-radius: 50%; border: 1.5px solid var(--border); }
  .sw.rainbow { background: conic-gradient(var(--t-rainbow)); }
  .pick:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .specimens {
    display: grid; grid-template-columns: 1fr 1fr; gap: 18px 12px; align-items: end; justify-items: center;
    margin-top: 10px; padding: 18px 8px 14px; border-radius: 12px; background: var(--bg);
  }
  .specimens :global(.bubble) { max-width: 110px; }

  .room { padding: 10px 18px 14px; }
  .looks { display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: center; gap: 8px 16px; padding: 12px 18px 14px; }
  .looks .help { grid-column: 2; margin: 0; }
  .members { display: flex; flex-direction: column; }
  .who { display: grid; grid-template-columns: 30px minmax(0, 1fr) auto; gap: 4px 12px; align-items: center; padding: 8px 0; border-bottom: 1px solid var(--border); }
  .who:last-child { border-bottom: 0; }
  .name { margin: 0; font-weight: 600; }
  .ttl { margin: 0; font-size: 12.5px; }
  .meters { display: flex; flex-wrap: wrap; gap: 4px 12px; margin-top: 2px; font-size: 11.5px; color: var(--muted); }
  .meter { display: inline-flex; align-items: center; gap: 5px; }
  .bars { display: inline-flex; gap: 2px; }
  .bars i { width: 5px; height: 10px; border-radius: 1px; background: var(--border); }
  .bars i.on { background: var(--accent-text); }
  .empty { padding: 18px 0; }

  .saved { margin: 0; padding: 8px 18px 12px; color: var(--muted); font-size: 12px; border-top: 1px solid var(--border); }

  @media (max-width: 860px) {
    .body { grid-template-columns: minmax(0, 1fr); }
    .who { grid-template-columns: 30px minmax(0, 1fr); }
    .ttl { grid-column: 2; }
  }
</style>

<script lang="ts">
  // "When you're on stage" in Settings, Profile: one radio group of the 15 marks in four groups,
  // each a card with a live preview of your own alien wearing it. Tab reaches the checked card and
  // the arrow keys move and pick, as in any radio group. A pick saves at once through the settings,
  // which also tells the room, and is said once. Above the group, your pick at the sizes friends
  // see it: on your row in Ready to play, on the turn line and on the stage card's owner line, and
  // on your saucer's rider in the sky.
  import { store } from "./store.svelte";
  import { decode } from "./look";
  import { DEFAULT_MARK, GROUPS, KIND_LABEL, MARK, MARKS, markOf, type MarkId } from "./marks";
  import StageMark from "./StageMark.svelte";
  import SaucerPic from "./SaucerPic.svelte";
  import { decode as decodeSaucer, safeSaucer, type SaucerLook } from "./saucer";

  let { labelledby }: { labelledby: string } = $props();

  const alien = $derived(decode(store.settings.look, store.settings.avatar));
  const mine = $derived(markOf(store.settings.stageMark));
  /** The saucer you fly, as the maker draws it in the sky, with no trail: the strip has no room for one. */
  const ship = $derived<SaucerLook>({ ...decodeSaucer(store.settings.saucerLook, safeSaucer(store.settings.saucer, store.settings.avatar)), trail: "none" });
  let said = $state("");
  // The alien's size in each place: `SourceRow`, `TurnStatus`, and `StageCard` and `SeatTile`.
  const SEEN = [
    { where: "Ready to play", size: 26 },
    { where: "Turn line", size: 20 },
    { where: "Owner line", size: 16 },
  ];

  async function pick(id: MarkId) {
    if ((await store.saveSettings({ stageMark: id })) === null) said = `Saved: ${MARK[id].name}.`;
  }
</script>

<div class="seen" aria-hidden="true" data-testid="mark-seen" data-mark={mine}>
  <span class="seen-name"><b>{MARK[mine].name}</b> as friends see it</span>
  {#each SEEN as at (at.size)}
    <figure data-size={at.size}><span class="at"><StageMark look={alien} size={at.size} mark={mine} ground="var(--surface-2)" /></span><figcaption>{at.where}</figcaption></figure>
  {/each}
  <figure data-size="sky"><SaucerPic look={alien} saucer={ship} width={96} seed={3} mark={mine} /><figcaption>In the sky</figcaption></figure>
</div>
<div class="picker" role="radiogroup" aria-labelledby={labelledby} data-testid="mark-picker">
  {#each GROUPS as g (g.id)}
    <h5 class="group-name" id="mark-group-{g.id}">{g.name} <small>{g.line}</small></h5>
    <div class="cards" role="group" aria-labelledby="mark-group-{g.id}">
      {#each MARKS.filter((m) => m.group === g.id) as m (m.id)}
        <label class="card-pick">
          <input
            type="radio"
            name="stage-mark"
            value={m.id}
            checked={mine === m.id}
            aria-labelledby="mark-name-{m.id}"
            aria-describedby="mark-line-{m.id}"
            data-testid="mark-{m.id}"
            onchange={() => void pick(m.id)}
          />
          <span class="preview"><StageMark look={alien} size={64} mark={m.id} ground="var(--surface-2)" /></span>
          <span class="name" id="mark-name-{m.id}">{m.name}{#if m.id === DEFAULT_MARK}<span class="default"> default</span>{/if}</span>
          <span class="line" id="mark-line-{m.id}">{m.line}</span>
          <span class="kind" aria-hidden="true">{KIND_LABEL[m.kind]}</span>
          <span class="check" aria-hidden="true">✓</span>
        </label>
      {/each}
    </div>
  {/each}
</div>
<p class="help">Everyone in the room sees this on your alien while you’re on stage. Only the choice travels.</p>
<p class="sr-only" aria-live="polite" data-testid="mark-said">{said}</p>

<style>
  .seen {
    display: flex; flex-wrap: wrap; align-items: flex-end; gap: 6px 22px; margin-bottom: 14px; padding: 8px 14px 10px;
    border-radius: var(--radius-sm); background: var(--surface-2); color: var(--muted); font-size: 12.5px;
  }
  .seen-name { align-self: center; flex: 1 1 100%; color: var(--text); }
  .seen figure { margin: 0; display: grid; justify-items: center; gap: 2px; font-size: 11.5px; white-space: nowrap; }
  /* Room for the mark, which reaches 0.6 of the alien's size past each side of it. */
  .seen .at { display: grid; place-items: center; width: 60px; height: 58px; }
  .picker { display: flex; flex-direction: column; font-size: 13px; }
  .group-name { margin: 14px 0 8px; font-size: 13px; font-weight: 650; display: flex; gap: 8px; align-items: baseline; }
  .group-name:first-child { margin-top: 0; }
  .group-name small { font-weight: 400; color: var(--muted); font-size: 12.5px; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(168px, 1fr)); gap: 10px; }
  .card-pick {
    position: relative; display: flex; flex-direction: column; gap: 4px; padding: 10px 12px 12px;
    border: 1.5px solid var(--border); border-radius: var(--radius-sm); background: var(--surface-2); cursor: pointer;
  }
  .card-pick:hover { border-color: color-mix(in srgb, var(--accent) 55%, var(--border)); }
  .card-pick:has(input:checked) { border-color: var(--accent); box-shadow: 0 0 0 1px var(--accent) inset; }
  .card-pick:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }
  .card-pick input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .preview { display: grid; place-items: center; height: 118px; pointer-events: none; }
  .name { font-weight: 650; }
  .default { font-size: 11px; font-weight: 500; color: var(--muted); }
  .line { color: var(--muted); font-size: 12.5px; }
  .kind { align-self: flex-start; margin-top: 2px; padding: 1px 7px; border-radius: 999px; font-size: 11px; color: var(--muted); border: 1px solid var(--border); }
  .check {
    position: absolute; top: 8px; right: 8px; width: 20px; height: 20px; border-radius: 50%;
    background: var(--accent-strong); color: #fff; display: none; place-items: center; font-size: 12px; font-weight: 700;
  }
  .card-pick:has(input:checked) .check { display: grid; }
  .help { margin-top: 10px; }
</style>

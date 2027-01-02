<script lang="ts">
  // Settings, Network and buffer. It draws a `NetworkView` and reports each change, so a story
  // can show every state with no room behind it. docs/design/hear-with-room.md, section 5.
  import { vars } from "./actions";
  import { BUFFERS, NUDGE_MAX_MS, NUDGE_MIN_MS, NUDGE_STEP_MS, NOTHING_HEARD, NO_DEVICE, hearLine, nudgeText, pctText, switchDisabled, tripText } from "./network";
  import type { BufferChoice, NetworkView } from "./network";

  interface Props {
    view: NetworkView;
    onhear: (on: boolean) => void;
    onnudge: (ms: number, released: boolean) => void;
    onbuffer: (choice: BufferChoice) => void;
  }
  let { view, onhear, onnudge, onbuffer }: Props = $props();

  const blocked = $derived(view.status.kind === "blocked");
  const disabled = $derived(switchDisabled(view.status));
  const line = $derived(hearLine(view.hear, view.status));
  const picked = $derived(BUFFERS.find((b) => b.key === view.buffer) ?? BUFFERS[1]);
  // The slider's own place while it moves, as the stage volume keeps one.
  let draft = $state<number | null>(null);
  const nudge = $derived(draft ?? view.nudgeMs);
  const fill = $derived(((nudge - NUDGE_MIN_MS) / (NUDGE_MAX_MS - NUDGE_MIN_MS)) * 100);
</script>

<div class="net">
  <div class="setting">
    <label class="check" class:off={disabled}>
      <input
        type="checkbox"
        data-testid="settings-hear"
        checked={view.hear && !disabled}
        {disabled}
        aria-describedby="settings-hear-help settings-hear-line"
        onchange={(e) => onhear(e.currentTarget.checked)}
      />
      <span>
        <span class="setting-label">Hear it with the room</span>
        <span class="help" id="settings-hear-help">While you share an app, you hear it late, when your friends do, so singing along lines up. Your player goes quiet and AudioMosh plays it back to you.</span>
      </span>
    </label>
    <p class="status" class:warn={blocked} id="settings-hear-line" data-testid="settings-hear-line" aria-live="polite">{line}</p>
  </div>

  <div class="setting">
    <label class="setting-label" for="settings-nudge">Nudge</label>
    <div class="row">
      <input
        id="settings-nudge"
        class="range"
        type="range"
        min={NUDGE_MIN_MS}
        max={NUDGE_MAX_MS}
        step={NUDGE_STEP_MS}
        value={nudge}
        data-testid="settings-nudge"
        aria-describedby="settings-nudge-help"
        aria-valuetext={nudgeText(nudge)}
        use:vars={{ "--fill": `${fill}%` }}
        oninput={(e) => {
          draft = e.currentTarget.valueAsNumber;
          onnudge(draft, false);
        }}
        onchange={(e) => {
          onnudge(e.currentTarget.valueAsNumber, true);
          draft = null;
        }}
      />
      <span class="num muted amount" aria-hidden="true">{nudgeText(nudge)}</span>
    </div>
    <p class="help" id="settings-nudge-help">
      Moves the stage later or earlier for you. Ask friends to count along: later if they sound late, earlier if they sound early.
      {#if view.atFloor}<span data-testid="settings-nudge-floor">You already hear it as early as your buffer allows.</span>{/if}
    </p>
  </div>

  <fieldset class="setting" aria-describedby="settings-buffer-help">
    <legend class="setting-label">Buffer</legend>
    <div class="choices">
      {#each BUFFERS as b (b.key)}
        <label class="choice">
          <input type="radio" name="settings-buffer" value={b.key} data-testid={`settings-buffer-${b.key}`} checked={view.buffer === b.key} onchange={() => onbuffer(b.key)} />
          <span class="face"><span class="name">{b.name}</span><span class="num muted">{b.ms} ms</span></span>
        </label>
      {/each}
    </div>
    <p class="help" id="settings-buffer-help">{picked.name}: {picked.help} Friends who share line up with the delay you report, so it stays where you set it.</p>
  </fieldset>

  {#if view.now}
    {@const n = view.now}
    <div class="setting">
      <span class="setting-label" id="settings-now-label">Right now</span>
      <dl class="now" aria-labelledby="settings-now-label" data-testid="settings-now">
        <dt>To the host and back</dt><dd class="num">{tripText(n.trip)}</dd>
        {#if n.heard}
          <dt>Packets lost, last 10 s</dt><dd class="num">{pctText(n.heard.loss?.lostPct ?? null)}</dd>
          <dt>Packets late, last 10 s</dt><dd class="num">{pctText(n.heard.loss?.latePct ?? null)}</dd>
          <dt>Buffer</dt><dd class="num">{n.heard.bufferMs} ms of {n.heard.targetMs} ms</dd>
        {:else}
          <dt>Buffer</dt><dd>{NOTHING_HEARD}</dd>
        {/if}
        <dt>Output device</dt><dd class="num">{n.outputMs === null ? NO_DEVICE : `${n.outputMs} ms`}</dd>
      </dl>
      {#if n.wireless}<p class="status warn flush" data-testid="settings-wireless">Bluetooth adds delay this number may not include. Use Nudge.</p>{/if}
    </div>
  {/if}
</div>

<style>
  .net { display: flex; flex-direction: column; gap: 16px; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check.off { cursor: default; }
  .check.off .setting-label { color: var(--muted); }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .status { margin: 6px 0 0 26px; font-size: 12px; }
  .status:empty { margin: 0; }
  .status.warn { color: var(--amber-text); }
  .status.flush { margin-left: 0; }
  .row { display: flex; align-items: center; gap: 10px; }
  .amount { width: 13ch; text-align: right; font-size: 12px; }
  /* Radio buttons drawn as tiles. The input stays in the page, so arrow keys and screen readers
     work as with any radio group. */
  .choices { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
  .choice { position: relative; display: flex; }
  .choice input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .face { flex: 1; display: flex; flex-direction: column; gap: 2px; padding: 8px 10px; border-radius: var(--radius-sm); border: 1px solid var(--border); background: var(--surface-2); font-size: 13px; }
  .face .num { font-size: 12px; }
  .choice input:checked + .face { border-color: var(--accent-strong); box-shadow: inset 0 0 0 1px var(--accent-strong); }
  .choice input:focus-visible + .face { outline: 2px solid var(--accent-strong); outline-offset: 2px; }
  .now { display: grid; grid-template-columns: auto 1fr; gap: 4px 16px; margin: 6px 0 0; font-size: 13px; }
  .now dt { color: var(--muted); }
  .now dd { margin: 0; }
</style>

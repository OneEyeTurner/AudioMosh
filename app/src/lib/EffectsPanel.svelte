<script lang="ts">
  import type { Effects } from "./api";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { BASS, NONE, PRESETS, REVERB, SPEED, presetOf, same } from "./effects";

  // The effects of one queued track, for its owner and the host. Presets set all three at once.
  // A slider shows its value while it moves and sends it when it settles, so a drag or a held
  // arrow key is one intent, not one per step.
  let { id, effects, title, panelId, testid }: { id: number; effects: Effects; title: string; panelId: string; testid: string } = $props();

  /** A value being dragged, or sent and not yet back from the room. */
  let draft = $state<Effects | null>(null);
  const shown = $derived(draft ?? effects);
  const preset = $derived(presetOf(shown));

  let sendTimer: ReturnType<typeof setTimeout> | undefined;
  let dropTimer: ReturnType<typeof setTimeout> | undefined;
  /** A value waiting out its debounce, for the entry it was set on. */
  let queued: { id: number; effects: Effects } | null = null;
  function flush() {
    const q = queued;
    queued = null;
    // An entry that left the queue meanwhile takes no effects: the room would refuse them.
    if (q && store.view?.queue.some((e) => e.id === q.id)) void store.intent({ kind: "setEffects", ...q });
  }
  function send(fx: Effects, wait = 0) {
    draft = fx;
    // The entry is fixed now: a send that waits out its debounce still goes to this one.
    queued = { id, effects: fx };
    clearTimeout(sendTimer);
    sendTimer = setTimeout(() => {
      flush();
      // The room's value wins once it arrives, or after a while if it never does (refused).
      clearTimeout(dropTimer);
      dropTimer = setTimeout(() => (draft = null), 1500);
    }, wait);
  }
  function slide(fx: Effects) {
    // A drag keeps its own value until it is let go, even past an earlier send's wait.
    clearTimeout(dropTimer);
    draft = fx;
  }
  // The room took a value: show the room's from now on.
  $effect(() => {
    if (draft && same(draft, effects)) draft = null;
  });
  // Closing the panel sends what it still held.
  $effect(() => () => {
    clearTimeout(sendTimer);
    clearTimeout(dropTimer);
    flush();
  });

  const sliders = [
    { key: "speed", name: "Speed", range: SPEED, text: (v: number) => `${v}%` },
    { key: "bassDb", name: "Bass boost", range: BASS, text: (v: number) => (v ? `+${v} dB` : "Off") },
    { key: "reverb", name: "Reverb", range: REVERB, text: (v: number) => (v ? `${v}%` : "Off") },
  ] as const;
  const fill = (v: number, r: { min: number; max: number }) => `${((v - r.min) / (r.max - r.min)) * 100}%`;
  const slug = (name: string) => name.toLowerCase().replace(/[^a-z]+/g, "-");
</script>

<div class="fx" id={panelId} role="group" aria-label={`Effects for ${title}`} data-testid={testid}>
  <div class="presets seg" role="group" aria-label="Presets">
    {#each PRESETS as p (p.name)}
      <button data-testid={`${testid}-preset-${slug(p.name)}`} aria-pressed={preset === p.name} onclick={() => send(p.effects)}>{p.name}</button>
    {/each}
    <button data-testid={`${testid}-preset-none`} aria-pressed={same(shown, NONE)} onclick={() => send(NONE)}>None</button>
  </div>
  {#each sliders as s (s.key)}
    <label class="row">
      <span class="name">{s.name}</span>
      <input
        class="range"
        type="range"
        min={s.range.min}
        max={s.range.max}
        step={s.range.step}
        value={shown[s.key]}
        data-testid={`${testid}-${slug(s.name)}`}
        aria-valuetext={s.text(shown[s.key])}
        use:vars={{ "--fill": fill(shown[s.key], s.range) }}
        oninput={(e) => slide({ ...shown, [s.key]: e.currentTarget.valueAsNumber })}
        onchange={(e) => send({ ...shown, [s.key]: e.currentTarget.valueAsNumber }, 150)}
      />
      <span class="val num muted" aria-hidden="true">{s.text(shown[s.key])}</span>
    </label>
  {/each}
  <p class="hint muted">Everyone hears these. Speed changes the pitch too, like nightcore.</p>
</div>

<style>
  .fx { display: grid; gap: 8px; padding: 10px 12px; background: var(--surface-2); border: 1px solid var(--border); border-radius: var(--radius-sm); flex-basis: 100%; min-width: 0; }
  .presets { flex-wrap: wrap; justify-self: start; max-width: 100%; }
  .row { display: grid; grid-template-columns: 9ch 1fr 7ch; align-items: center; gap: 10px; font-size: 13px; }
  .val { text-align: right; font-size: 12px; }
  .hint { margin: 0; font-size: 12px; }
</style>

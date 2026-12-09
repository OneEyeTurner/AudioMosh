<script lang="ts">
  // Your laser, in Settings, Profile: a type and an impact mark, mixed and matched. Each choice
  // previews itself with the other half you picked, and the stage above fires your pick from your
  // alien. The previews run on one clock, only while they show and motion is on; with reduced
  // motion each holds the moment of impact.
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { motion } from "./motion.svelte";
  import { IMPACT_INFO, LASER_IMPACTS, LASER_TYPES, MARK_MS, TYPE_INFO, impactOf, typeOf, type LaserImpact, type LaserType } from "./lasers";
  import Avatar from "./Avatar.svelte";
  import { decode } from "./look";
  import LaserMark from "./LaserMark.svelte";
  import LaserShot from "./LaserShot.svelte";

  const type = $derived(typeOf(store.settings.laserType));
  const impact = $derived(impactOf(store.settings.laserImpact));

  let root: HTMLElement;
  let shown = $state(false);
  let clock = $state(0);
  onMount(() => {
    const io = new IntersectionObserver(([e]) => (shown = e.isIntersecting));
    io.observe(root);
    return () => io.disconnect();
  });
  $effect(() => {
    if (!shown || motion.reduce) return;
    let f = requestAnimationFrame(function step(t) {
      clock = t;
      f = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(f);
  });

  interface Preview { from: { x: number; y: number }; to: { x: number; y: number }; flight: number }
  // The stage fires at the speed of a shot in the room. The tiles fire slower, so each shape reads.
  const STAGE: Preview = { from: { x: 44, y: 70 }, to: { x: 318, y: 44 }, flight: 320 };
  const TILE: Preview = { from: { x: 12, y: 42 }, to: { x: 80, y: 24 }, flight: 520 };

  /** One loop of a preview: the shot, its mark, a breath. `offset` keeps the tiles out of step, and
   * `fast` plays the mark that many times faster, so a type tile shows its shot more of the time. */
  function moment(p: Preview, offset: number, fast = 1): { t: number; age: number | null } {
    if (motion.reduce) return { t: p.flight - 1, age: 180 };
    const cycle = p.flight + MARK_MS / fast + 160;
    const t = (clock + offset) % cycle;
    return { t, age: t >= p.flight ? (t - p.flight) * fast : null };
  }

  const stage = $derived(moment(STAGE, 0));

  const pickType = (k: LaserType) => void store.saveSettings({ laserType: LASER_TYPES.indexOf(k) });
  const pickImpact = (k: LaserImpact) => void store.saveSettings({ laserImpact: LASER_IMPACTS.indexOf(k) });
</script>

<div class="lasers" bind:this={root}>
  <p class="help" id="settings-laser-help">
    When a click of yours changes the room, your alien fires this at what changed. You and your friends see the laser you
    pick here.
  </p>
  <div class="stage" aria-hidden="true" data-testid="settings-laser-preview">
    <svg viewBox="0 0 360 110">
      <rect class="row" x="268" y="28" width="84" height="32" rx="9" />
      <rect class="line" x="280" y="38" width="44" height="5" rx="2.5" />
      <rect class="line dim" x="280" y="47" width="28" height="4" rx="2" />
      {#if stage.age !== null}<LaserMark {impact} at={STAGE.to} age={stage.age} seed={5} />{/if}
      <LaserShot {type} from={STAGE.from} to={STAGE.to} seed={5} t={stage.t} flight={STAGE.flight} />
      <g transform="translate(26 52)"><Avatar look={decode(store.settings.look, store.settings.avatar)} size={36} /></g>
    </svg>
  </div>

  <fieldset class="setting" aria-describedby="settings-laser-type-help">
    <legend class="setting-label">Type</legend>
    <div class="tiles">
      {#each LASER_TYPES as k, i (k)}
        {@const m = moment(TILE, i * 210, 2)}
        <label class="tile">
          <input type="radio" name="settings-laser-type" value={k} data-testid={`settings-laser-type-${k}`} checked={type === k} onchange={() => pickType(k)} />
          <span class="face">
            <svg viewBox="0 0 106 56" aria-hidden="true">
              {#if m.age !== null}<LaserMark {impact} at={TILE.to} age={m.age} seed={i + 1} />{/if}
              <LaserShot type={k} from={TILE.from} to={TILE.to} seed={i + 1} t={m.t} flight={TILE.flight} />
            </svg>
            <span class="name">{TYPE_INFO[k].label}</span>
          </span>
        </label>
      {/each}
    </div>
    <p class="help" id="settings-laser-type-help">{TYPE_INFO[type].label}: {TYPE_INFO[type].blurb}</p>
  </fieldset>

  <fieldset class="setting" aria-describedby="settings-laser-impact-help">
    <legend class="setting-label">Impact</legend>
    <div class="tiles">
      {#each LASER_IMPACTS as k, i (k)}
        {@const m = moment(TILE, i * 210 + 100)}
        <label class="tile">
          <input type="radio" name="settings-laser-impact" value={k} data-testid={`settings-laser-impact-${k}`} checked={impact === k} onchange={() => pickImpact(k)} />
          <span class="face">
            <svg viewBox="0 0 106 56" aria-hidden="true">
              {#if m.age !== null}<LaserMark impact={k} at={TILE.to} age={m.age} seed={i + 11} />{/if}
              <LaserShot {type} from={TILE.from} to={TILE.to} seed={i + 11} t={m.t} flight={TILE.flight} />
            </svg>
            <span class="name">{IMPACT_INFO[k].label}</span>
          </span>
        </label>
      {/each}
    </div>
    <p class="help" id="settings-laser-impact-help">{IMPACT_INFO[impact].label}: {IMPACT_INFO[impact].blurb}</p>
  </fieldset>
</div>

<style>
  .lasers { display: flex; flex-direction: column; gap: 14px; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .stage { border-radius: var(--radius-sm); background: var(--bg); border: 1px solid var(--border); overflow: hidden; }
  .stage svg { display: block; width: 100%; height: auto; max-height: 150px; }
  .row { fill: var(--surface-2); stroke: var(--border); }
  .line { fill: var(--muted); opacity: 0.7; }
  .line.dim { opacity: 0.4; }
  /* Radio buttons drawn as tiles. The input stays in the page, so arrow keys and screen readers
     work as with any radio group. */
  .tiles { display: grid; grid-template-columns: repeat(auto-fill, minmax(92px, 1fr)); gap: 6px; }
  .tile { position: relative; display: flex; }
  .tile input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .face {
    flex: 1; display: flex; flex-direction: column; align-items: stretch; gap: 2px; padding: 4px 4px 6px;
    border: 1px solid var(--border); border-radius: var(--radius-sm); background: var(--bg); color: var(--muted);
  }
  .face svg { display: block; width: 100%; height: auto; }
  .name { text-align: center; font-size: 12px; font-weight: 500; }
  .tile:hover input:not(:checked) + .face { color: var(--text); border-color: var(--muted); }
  .tile input:checked + .face { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); color: var(--text); }
  .tile input:checked + .face .name { font-weight: 650; }
  .tile input:focus-visible + .face { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>

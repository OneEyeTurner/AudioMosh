<script lang="ts">
  import { vars } from "./actions";
  import { percent } from "./seats";

  // A level in percent: the room's seat level (`shared`, cyan, 0 to 100) or Your level (`local`, the
  // accent, 0 to 200). The arrow keys move it 1% a press, and the slider keeps its focus because the
  // seat's tile stays in the page while its level changes. `onchange` fires when a drag ends or a key
  // is pressed, `oninput` while it moves.
  let { value, max, tone, label, valuetext, disabled = false, title, testid, oninput, onchange }: {
    value: number;
    max: number;
    tone: "shared" | "local";
    label: string;
    valuetext: string;
    disabled?: boolean;
    title?: string;
    testid: string;
    oninput: (level: number) => void;
    onchange: (level: number) => void;
  } = $props();
</script>

<span class="level" {title}>
  <input
    class={["range", tone === "shared" && "shared"]}
    type="range"
    min="0"
    {max}
    step="1"
    {value}
    {disabled}
    aria-label={label}
    aria-valuetext={valuetext}
    data-testid={testid}
    use:vars={{ "--fill": `${(value / max) * 100}%` }}
    oninput={(e) => oninput(e.currentTarget.valueAsNumber)}
    onchange={(e) => onchange(e.currentTarget.valueAsNumber)}
  />
  <span class="pct num muted" data-testid={`${testid}-pct`}>{percent(value)}</span>
</span>

<style>
  .level { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
  .pct { width: 4.5ch; text-align: right; font-size: 12px; }
</style>

<script lang="ts">
  import { vars } from "./actions";
  import { percent } from "./seats";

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

// The time left on a timed turn, counting down while it runs. Only components that show a countdown
// call it: it ticks four times a second while the turn is playing, and stands still otherwise.
import type { TurnsView } from "./api";
import { store } from "./store.svelte";
import { timeLeft } from "./turns";

export function turnLeft(turns: () => TurnsView | null) {
  let now = $state(performance.now());
  const ticking = $derived.by(() => {
    const t = turns();
    return !!t && t.rule.slot.kind === "time" && t.phase === "playing";
  });
  $effect(() => {
    if (!ticking) return;
    now = performance.now();
    const id = setInterval(() => (now = performance.now()), 250);
    return () => clearInterval(id);
  });
  return {
    get left() {
      const t = turns();
      return t ? timeLeft(t, store.viewAt, now) : 0;
    },
  };
}

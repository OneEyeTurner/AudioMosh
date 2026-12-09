// A clock for a timed turn: `performance.now()` while `active`, ticking four times a second.
// Only components that show a countdown run one.
export function turnClock(active: () => boolean) {
  let now = $state(performance.now());
  $effect(() => {
    if (!active()) return;
    now = performance.now();
    const id = setInterval(() => (now = performance.now()), 250);
    return () => clearInterval(id);
  });
  return { get now() { return now; } };
}

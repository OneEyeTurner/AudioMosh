// Sends the latest value at most once per `ms` while a slider moves, and once more when it is let go.
// The clock and the timers are arguments, so `throttle.test.ts` runs without waiting.

export interface Timers {
  set(f: () => void, ms: number): unknown;
  clear(handle: unknown): void;
}

export interface Throttled<T> {
  /** A value while the slider moves: sent now when `ms` have passed since the last send, else
   * held and sent when they have. A newer value replaces a held one. */
  push(value: T): void;
  /** The value at release: sent now unless it is the last value sent, and nothing held is sent
   * after it. */
  release(value: T): void;
}

export function throttle<T>(
  send: (value: T) => void,
  ms: number,
  now: () => number = () => performance.now(),
  timers: Timers = { set: (f, d) => setTimeout(f, d), clear: (h) => clearTimeout(h as ReturnType<typeof setTimeout>) },
): Throttled<T> {
  let last = -Infinity;
  let sentValue: { value: T } | null = null;
  let held: { value: T } | null = null;
  let timer: unknown = null;
  const fire = (value: T) => {
    last = now();
    sentValue = { value };
    send(value);
  };
  const stop = () => {
    if (timer !== null) timers.clear(timer);
    timer = null;
    held = null;
  };
  return {
    push(value) {
      const wait = last + ms - now();
      if (wait <= 0) {
        stop();
        fire(value);
        return;
      }
      held = { value };
      sentValue = null;
      timer ??= timers.set(() => {
        timer = null;
        const h = held;
        held = null;
        if (h) fire(h.value);
      }, wait);
    },
    release(value) {
      stop();
      if (sentValue?.value !== value) fire(value);
    },
  };
}

/** How often a seat level goes to the host while its slider moves. */
export const SEAT_LEVEL_MS = 100;

// The stage's sound as the page sees it, and the one place that asks for it. The backend measures
// the stage only while the page asks (`set_stage_levels`) and sends `stage://levels` frames at
// about 30 a second (see Stage visualizer in ARCHITECTURE.md). Everything that draws to the music
// reads this store, so the page keeps one listener and one answer to the backend, whoever reads.
//
// Levels flow while some reader holds a `read()` and `wantLevels` holds. A page that stops asking
// drops `frame` and `beatAt` to null, so a stale picture never stays up, and the first frame after
// it asks again only sets the baseline for beats (`isBeat`).

import { untrack } from "svelte";
import * as api from "./api";
import { isBeat, parseFrame, parseSeats, wantLevels } from "./levels";
import type { Frame } from "./levels";
import { store } from "./store.svelte";
import { keyOf } from "./util";
import type { KeyView } from "./api";

class StageLevels {
  /** The newest frame, or null before the first one since the page began to ask, and whenever it
   * does not ask. */
  frame = $state.raw<Frame | null>(null);
  /** When the newest beat arrived, on `performance.now()`, or null with none since the page began
   * to ask. A reader that wants each beat compares this with the one it saw last. */
  beatAt = $state<number | null>(null);
  /** The newest bands of each seat in Multi by `keyOf`, or null before the first `stage://seats`
   * frame since the page began to ask, and whenever it does not ask. */
  seats = $state.raw<ReadonlyMap<string, number[]> | null>(null);
  /** The seat's newest bands, or null before a frame or when the seat is not in it. */
  bandsOf(key: KeyView): number[] | null {
    return this.seats?.get(keyOf(key.member, key.source)) ?? null;
  }

  #readers = 0;
  #active = $state(false);
  #visible = $state(true);
  #reduce = $state(false);
  #stop: (() => void) | null = null;

  /** Some seat plays and its share is not paused. A paused share may still send silence, so it
   * rests, as an empty stage does. */
  sounding = $derived(store.stageSounding);
  flowing = $derived(
    this.#active &&
      wantLevels(this.sounding, this.#reduce, this.#visible, store.settingsOpen, store.settingsOpen && store.settingsTab === "profile"),
  );

  /** Returns the function that stops asking; calling it twice does nothing. */
  read(): () => void {
    if (this.#readers++ === 0) {
      this.#active = true;
      this.#stop = this.#start();
    }
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      if (--this.#readers === 0) {
        this.#active = false;
        this.#stop?.();
        this.#stop = null;
      }
    };
  }

  #start(): () => void {
    const root = document.documentElement;
    const onVisible = () => (this.#visible = document.visibilityState === "visible");
    const onMotion = () => (this.#reduce = root.dataset.motion === "reduce");
    onVisible();
    onMotion();
    document.addEventListener("visibilitychange", onVisible);
    // `App` sets the motion on the root from Settings and the system.
    const motion = new MutationObserver(onMotion);
    motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });

    let off: (() => void) | undefined;
    let gone = false;
    void api.onStageLevels((payload) => this.#take(payload)).then((f) => (gone ? f() : (off = f)));
    let offSeats: (() => void) | undefined;
    void api.onSeatLevels((payload) => this.#takeSeats(payload)).then((f) => (gone ? f() : (offSeats = f)));

    const effects = $effect.root(() => {
      $effect(() => {
        const ask = this.flowing;
        // A page that asks again starts at rest, as the backend does: no frame, so no beat.
        if (!ask) untrack(() => this.#clear());
        void api.setStageLevels(ask).catch(() => {});
      });
    });
    return () => {
      gone = true;
      off?.();
      offSeats?.();
      document.removeEventListener("visibilitychange", onVisible);
      motion.disconnect();
      effects();
      this.#clear();
      void api.setStageLevels(false).catch(() => {});
    };
  }

  #clear() {
    this.frame = null;
    this.beatAt = null;
    this.seats = null;
  }

  /** A frame from the backend. One that was already on its way when the page stopped asking must
   * not stay up. */
  #take(payload: unknown) {
    if (!this.flowing) return;
    const next = parseFrame(payload);
    if (!next) return;
    if (isBeat(this.frame, next)) this.beatAt = performance.now();
    this.frame = next;
  }

  /** A `stage://seats` frame, under the same check as `#take`. */
  #takeSeats(payload: unknown) {
    if (!this.flowing) return;
    const next = parseSeats(payload);
    if (next) this.seats = next;
  }
}

export const stageLevels = new StageLevels();

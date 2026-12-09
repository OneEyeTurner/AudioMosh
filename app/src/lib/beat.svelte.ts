// The stage's levels and beat, shared by the stage bars and the on-stage marks: one subscription to
// `stage://levels`, asked for only while `wantLevels` holds, a `Groove` fed with each message, and
// at most one animation frame loop. The loop runs only while the stage sounds, motion is full, the
// window shows and a mark that moves is on the page; each frame it writes the marks' beat values on
// the root as `--mk-k` and the rest (`marks.ts`). Otherwise the root holds the still pose, or the
// silent one, and the marks run no animation. `App.svelte` starts it.
import { untrack } from "svelte";
import * as api from "./api";
import { store } from "./store.svelte";
import { Groove } from "./groove";
import { wantLevels } from "./levels";
import { POSE_KEYS, SILENT, STILL, pose, spinRate, type Pose } from "./marks";

/** How long the drop's confetti and burst play. */
const DROP_MS = 1300;

class Beat {
  /** The last levels frame while the page asks for them, else null. */
  levels = $state<number[] | null>(null);
  visible = $state(document.visibilityState === "visible");
  /** `App` sets the motion on the root from Settings and the system. */
  reduce = $state(document.documentElement.dataset.motion === "reduce");
  /** The stage plays and its share is not paused. A paused share may still send silence. */
  sounding = $derived(store.stagePlaying && !store.stagePaused);
  /** The page asks the backend for levels. */
  want = $derived(
    wantLevels(this.sounding, this.reduce, this.visible, store.settingsOpen, store.settingsOpen && store.settingsTab === "profile"),
  );
  /** Every mark holds its still pose and runs no animation: reduced motion, or a stage that does not sound. */
  still = $derived(this.reduce || !this.sounding);
  /** The song just dropped: the marks that burst at the drop do. */
  dropping = $state(false);
  /** When the song last dropped, on `performance.now()`, or -Infinity. The sky reads it for the mood and the drop's flip. Not reactive. */
  dropAt = -Infinity;
  /** How many marks that move are on the page. */
  #moving = $state(0);
  #groove = new Groove();

  /** What the groove has heard so far: its energy, its beat period and its beat position. The sky
   * reads it every frame, so it is not reactive. A page that stops asking for levels starts a new one. */
  get groove(): Groove {
    return this.#groove;
  }

  /** A `StageMark` showing a mark that moves counts itself while it shows; call the result when it
   * stops. It runs inside the mark's effect, so it must not read the count it writes: that effect
   * would run again on its own write, without end. */
  show(): () => void {
    untrack(() => this.#moving++);
    let shown = true;
    return () => {
      if (shown) untrack(() => this.#moving--);
      shown = false;
    };
  }

  /** Starts listening and returns the function that stops. */
  start(): () => void {
    const root = document.documentElement;
    const write = (p: Pose) => {
      for (const k of POSE_KEYS) root.style.setProperty(`--mk-${k}`, p[k].toFixed(3));
    };
    let dropTimer: ReturnType<typeof setTimeout> | undefined;
    const stopEffects = $effect.root(() => {
      $effect(() => {
        const onVisible = () => (this.visible = document.visibilityState === "visible");
        // The page set `data-motion` after this module loaded, so read both now: the sky parks its
        // saucers from its first frame, not from the next change.
        onVisible();
        this.reduce = root.dataset.motion === "reduce";
        document.addEventListener("visibilitychange", onVisible);
        const motion = new MutationObserver(() => (this.reduce = root.dataset.motion === "reduce"));
        motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
        let off: (() => void) | undefined;
        let gone = false;
        void api
          .onStageLevels((l) => {
            // A frame already on its way when the page stopped asking must not stay up.
            if (!this.want) return;
            this.levels = l;
            if (this.#groove.feed(l, performance.now()).drop) {
              this.dropAt = performance.now();
              this.dropping = true;
              clearTimeout(dropTimer);
              dropTimer = setTimeout(() => (this.dropping = false), DROP_MS);
            }
          })
          .then((f) => (gone ? f() : (off = f)));
        return () => {
          gone = true;
          off?.();
          document.removeEventListener("visibilitychange", onVisible);
          motion.disconnect();
        };
      });

      // Ask while the page wants levels. A page that asks again starts at rest, as the backend does.
      let asked = false;
      $effect(() => {
        const want = this.want;
        if (!want) {
          this.levels = null;
          this.#groove = new Groove();
          this.dropAt = -Infinity;
        }
        if (want !== asked) void api.setStageLevels(want).catch(() => {});
        asked = want;
      });

      $effect(() => {
        if (this.still) {
          write(this.sounding ? STILL : SILENT);
          return;
        }
        if (!this.want || this.#moving === 0) return;
        let raf = 0;
        let last: number | null = null;
        let spin = 0;
        const frame = (now: number) => {
          const dt = last === null ? 0 : Math.min(0.1, (now - last) / 1000);
          last = now;
          const g = this.#groove;
          spin = (spin + dt * spinRate(g.energy)) % 1000;
          write(pose(g.beats(now), g.energy, this.levels ?? [], spin));
          raf = requestAnimationFrame(frame);
        };
        raf = requestAnimationFrame(frame);
        return () => cancelAnimationFrame(raf);
      });
    });
    return () => {
      stopEffects();
      clearTimeout(dropTimer);
      if (this.want) void api.setStageLevels(false).catch(() => {});
    };
  }
}

export const beat = new Beat();

// The stage's beat for the on-stage marks: a `Groove` fed with each frame `stageLevels` takes, and
// at most one animation frame loop. It reads `stageLevels` for as long as it runs, so the levels flow
// whenever `wantLevels` holds. The loop runs only while the stage sounds, motion is full, the window
// shows and a mark that moves is on the page; each frame it writes the beat values, `--mk-k` and the
// rest (`marks.ts`), on each moving mark's own element, so a frame restyles the marks and not the
// whole page. Otherwise those elements hold the still pose, or the silent one, and the marks run no
// animation. `App.svelte` starts it.
import { Groove } from "./groove";
import { stageLevels } from "./levels.svelte";
import { POSE_KEYS, SILENT, STILL, pose, spinRate, type Pose } from "./marks";

/** How long the drop's confetti and burst play. */
const DROP_MS = 1300;
const NAMES = POSE_KEYS.map((k) => `--mk-${k}`);
const put = (el: HTMLElement | SVGElement, values: readonly string[]) => NAMES.forEach((n, i) => el.style.setProperty(n, values[i]));

class Beat {
  /** The last frame's seven bands, 0 to 255 each, bass first, while the page asks for levels, else null. */
  levels = $state<number[] | null>(null);
  visible = $state(document.visibilityState === "visible");
  /** `App` sets the motion on the root from Settings and the system. */
  reduce = $state(document.documentElement.dataset.motion === "reduce");
  /** The stage plays and its share is not paused. A paused share may still send silence. */
  sounding = $derived(stageLevels.sounding);
  /** The page asks the backend for levels. */
  want = $derived(stageLevels.flowing);
  /** Every mark holds its still pose and runs no animation: reduced motion, or a stage that does not sound. */
  still = $derived(this.reduce || !this.sounding);
  /** The song just dropped: the marks that burst at the drop do. */
  dropping = $state(false);
  /** When the song last dropped, on `performance.now()`, or -Infinity. The sky reads it for the mood and the drop's flip. Not reactive. */
  dropAt = -Infinity;
  /** The element of each mark that moves on the page, which the beat values are written on. */
  #marks = new Set<HTMLElement | SVGElement>();
  /** How many there are. */
  #moving = $state(0);
  /** The beat values last written, as each element takes them. */
  #values = POSE_KEYS.map((k) => STILL[k].toFixed(3));
  #groove = new Groove();

  /** What the groove has heard so far: its energy, its beat period and its beat position. The sky
   * reads it every frame, so it is not reactive. A page that stops asking for levels starts a new one. */
  get groove(): Groove {
    return this.#groove;
  }

  /** A `StageMark` showing a mark that moves hands in its element while it shows, which takes the
   * beat values at once; call the result when it stops. It runs inside the mark's effect, so it must
   * not read the count it writes: that effect would run again on its own write, without end. */
  show(el: HTMLElement | SVGElement): () => void {
    put(el, this.#values);
    this.#marks.add(el);
    this.#moving = this.#marks.size;
    return () => {
      this.#marks.delete(el);
      this.#moving = this.#marks.size;
    };
  }

  #write(p: Pose) {
    this.#values = POSE_KEYS.map((k) => p[k].toFixed(3));
    for (const el of this.#marks) put(el, this.#values);
  }

  /** Starts listening and returns the function that stops. */
  start(): () => void {
    const root = document.documentElement;
    let dropTimer: ReturnType<typeof setTimeout> | undefined;
    const release = stageLevels.read();
    const stopEffects = $effect.root(() => {
      $effect(() => {
        const onVisible = () => (this.visible = document.visibilityState === "visible");
        onVisible();
        this.reduce = root.dataset.motion === "reduce";
        document.addEventListener("visibilitychange", onVisible);
        const motion = new MutationObserver(() => (this.reduce = root.dataset.motion === "reduce"));
        motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
        return () => {
          document.removeEventListener("visibilitychange", onVisible);
          motion.disconnect();
        };
      });

      // `stageLevels` drops its frame when the page stops asking, so the groove starts again when it asks again.
      $effect(() => {
        const frame = stageLevels.frame;
        if (!frame) {
          this.levels = null;
          this.#groove = new Groove();
          this.dropAt = -Infinity;
          return;
        }
        const l = frame.bands.map((b) => Math.round(b * 255));
        this.levels = l;
        if (this.#groove.feed(l, performance.now()).drop) {
          this.dropAt = performance.now();
          this.dropping = true;
          clearTimeout(dropTimer);
          dropTimer = setTimeout(() => (this.dropping = false), DROP_MS);
        }
      });

      $effect(() => {
        if (this.still) {
          this.#write(this.sounding ? STILL : SILENT);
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
          this.#write(pose(g.beats(now), g.energy, this.levels ?? [], spin));
          raf = requestAnimationFrame(frame);
        };
        raf = requestAnimationFrame(frame);
        return () => cancelAnimationFrame(raf);
      });
    });
    return () => {
      stopEffects();
      release();
      clearTimeout(dropTimer);
    };
  }
}

export const beat = new Beat();

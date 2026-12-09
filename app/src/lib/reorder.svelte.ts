import { tick } from "svelte";
import { moved, type Movable } from "./reorder.ts";

const ANSWER_WAIT_MS = 3000;
interface Source {
  /** The list as the room has it, in shown order. */
  list: Movable[];
  /** The room's whole queue, which a move is made on. */
  queue: Movable[];
  targets: (id: number) => number[];
  title: (id: number) => string;
  send: (id: number, to: number) => void;
  /** A count of the host's refusals of my intents: a new one ends the move shown meanwhile. */
  refusals: number;
}

/** One list's drag-and-keyboard reorder: the entry picked up, the place it would take, and the
 * order the list shows meanwhile. */
export class Reorder {
  /** The entry picked up. */
  lifted = $state<number | null>(null);
  /** The place it would take: the entry whose place it takes. */
  to = $state<number | null>(null);
  /** What a screen reader hears, for an assertive live region. */
  said = $state("");
  #sent = $state<{ against: number[]; shows: number[]; refusals: number } | null>(null);
  #timer: ReturnType<typeof setTimeout> | undefined;
  #get: () => Source;
  #undrag: (() => void) | undefined;

  constructor(get: () => Source) {
    this.#get = get;
  }

  /** The list as the preview shows it: the room's queue after the move, cut to `list`. */
  order<T extends Movable>(list: T[]): T[] {
    const { queue, refusals } = this.#get();
    let after: number[] | null = null;
    if (this.lifted !== null && this.to !== null) after = moved(queue, this.lifted, this.to).map((e) => e.id);
    else if (this.#sent && this.#sent.refusals === refusals && sameIds(this.#sent.against, queue)) after = this.#sent.shows;
    if (!after) return list;
    const rank = new Map(after.map((id, i) => [id, i]));
    return list.slice().sort((a, b) => (rank.get(a.id) ?? 0) - (rank.get(b.id) ?? 0));
  }

  keydown(e: KeyboardEvent, id: number) {
    const grip = e.currentTarget instanceof HTMLElement ? e.currentTarget : null;
    // Moving a row in the DOM can drop its focus.
    const keep = () =>
      void tick().then(() => {
        if (grip?.isConnected && document.activeElement !== grip) grip.focus();
      });
    if (e.key === " " || e.key === "Enter") {
      e.preventDefault();
      if (this.lifted === id) {
        this.#drop();
        keep();
      } else if (this.lifted === null) this.#lift(id);
    } else if (this.lifted === id && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      e.preventDefault();
      this.#step(id, e.key === "ArrowDown" ? 1 : -1);
      keep();
    } else if (this.lifted === id && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      this.cancel(true);
    }
  }

  /** Focus that leaves the grip puts the entry back, unless a move put it back on a moment later. */
  blur(grip: HTMLElement, id: number) {
    setTimeout(() => {
      if (this.lifted === id && !this.#undrag && document.activeElement !== grip) this.cancel();
    }, 0);
  }

  /** `items` are the list's rows, each marked `data-entry` with its entry's id. */
  pointerdown(e: PointerEvent, id: number, items: () => HTMLElement[]) {
    if (e.button !== 0 || this.lifted !== null) return;
    e.preventDefault();
    this.#lift(id, false);
    const move = (m: PointerEvent) => this.#follow(m.clientY, id, items());
    const up = () => {
      stop();
      this.#drop();
    };
    const abort = () => {
      stop();
      this.cancel();
    };
    const key = (k: KeyboardEvent) => {
      if (k.key === "Escape") abort();
    };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", abort);
      window.removeEventListener("keydown", key);
      this.#undrag = undefined;
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", abort);
    window.addEventListener("keydown", key);
    this.#undrag = stop;
  }

  cancel(say = false) {
    this.#undrag?.();
    if (say && this.lifted !== null) this.said = `${this.#get().title(this.lifted)} put back.`;
    this.lifted = null;
    this.to = null;
  }

  #lift(id: number, say = true) {
    const { targets, title } = this.#get();
    if (targets(id).length < 2) return;
    this.lifted = id;
    this.to = id;
    if (say) this.said = `${title(id)} picked up, ${this.#where(id)}. The arrow keys move it, Space puts it down, Escape puts it back.`;
  }

  #step(id: number, by: 1 | -1) {
    const ok = this.#get().targets(id);
    const next = ok[ok.indexOf(this.to ?? id) + by];
    if (next === undefined) return;
    this.to = next;
    this.said = `${this.#get().title(id)}, ${this.#where(id)}.`;
  }

  #follow(y: number, id: number, items: HTMLElement[]) {
    const slot = this.#slotUnder(y, items);
    if (slot >= 0) this.to = this.#nearestTarget(id, slot) ?? this.to;
  }

  #slotUnder(y: number, items: HTMLElement[]): number {
    const shown = this.order(this.#get().list).map((e) => e.id);
    let slot = -1;
    let best = Infinity;
    for (const el of items) {
      const at = shown.indexOf(Number(el.dataset.entry));
      const r = el.getBoundingClientRect();
      const gap = Math.abs(y - (r.top + r.bottom) / 2);
      if (at >= 0 && gap < best) [slot, best] = [at, gap];
    }
    return slot;
  }

  #nearestTarget(id: number, slot: number): number | null {
    const { list, targets } = this.#get();
    const distance = (t: number) => Math.abs(list.findIndex((e) => e.id === t) - slot);
    return targets(id).reduce<number | null>((near, t) => (near === null || distance(t) < distance(near) ? t : near), null);
  }

  #drop() {
    const { id, to } = { id: this.lifted, to: this.to };
    this.#undrag?.();
    this.lifted = null;
    this.to = null;
    if (id === null || to === null) return;
    const { queue, title, send, refusals } = this.#get();
    if (to === id) {
      this.said = `${title(id)} put back.`;
      return;
    }
    const after = moved(queue, id, to);
    this.#sent = { against: queue.map((e) => e.id), shows: after.map((e) => e.id), refusals };
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => (this.#sent = null), ANSWER_WAIT_MS);
    this.said = `${title(id)} moved to ${this.#where(id, after)}.`;
    send(id, to);
  }

  #where(id: number, queue = moved(this.#get().queue, id, this.to ?? id)): string {
    const shown = new Set(this.#get().list.map((e) => e.id));
    const now = queue.filter((e) => shown.has(e.id));
    return `position ${now.findIndex((e) => e.id === id) + 1} of ${now.length}`;
  }
}

function sameIds(ids: number[], queue: Movable[]): boolean {
  return ids.length === queue.length && ids.every((id, i) => queue[i].id === id);
}

// YouTube search in the queue's link box, as pure logic. `Searcher` takes its I/O as `SearchDeps`
// and keeps no Svelte or Tauri import, so `node --test` runs the tests in `search.test.ts`.

/** One result, as `search_youtube` returns it. `url` is built by the backend from the video id. */
export interface SearchHit {
  id: string;
  url: string;
  title: string;
  channel: string | null;
  lengthMs: number | null;
  live: boolean;
}

/** A result with its thumbnail: the `data:` URL the backend returned, once it has. */
export interface ShownHit extends SearchHit { thumb: string | null }

/** A pause in typing this long starts a search. */
export const PAUSE_MS = 600;
/** The pause alone never searches for one character. */
export const MIN_AUTO_CHARS = 2;

export type InputKind = "empty" | "link" | "words";

/** A link is text with a scheme (`x://`), as `MediaUrl::parse` wants. Anything else is words. */
export function inputKind(text: string): InputKind {
  const t = text.trim();
  if (!t) return "empty";
  return /^[a-z][a-z0-9+.-]*:\/\//i.test(t) ? "link" : "words";
}

/** "3:34", "1:02:03", "Live", or "" when unknown. */
export function lengthText(hit: Pick<SearchHit, "lengthMs" | "live">): string {
  if (hit.live) return "Live";
  if (hit.lengthMs === null) return "";
  const total = Math.floor(hit.lengthMs / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

export type SearchState =
  | { phase: "idle" }
  | { phase: "waiting"; words: string }
  | { phase: "searching"; words: string }
  /** `active` is -1 when no option is chosen. */
  | { phase: "results"; words: string; hits: ShownHit[]; active: number; open: boolean }
  | { phase: "failed"; words: string; message: string };

/** What a screen reader hears, in the box's status line. "" when there is nothing to say. */
export function announce(s: SearchState): string {
  if (s.phase === "searching") return "Searching YouTube";
  if (s.phase !== "results") return "";
  const n = s.hits.length;
  if (n === 0) return "No results.";
  return `${n} ${n === 1 ? "result" : "results"}. Use the up and down arrow keys to choose one.`;
}

export interface SearchDeps {
  search(words: string): Promise<SearchHit[]>;
  cancel(): void;
  thumbnail(id: string): Promise<string | null>;
  /** The component keeps the state in `$state`. */
  set(state: SearchState): void;
}

/** The backend answers a search that a newer one or `cancel` stopped with this. */
const CANCELLED = "Cancelled.";

const tidy = (text: string) => text.trim().replace(/\s+/g, " ");
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export class Searcher {
  #deps: SearchDeps;
  #state: SearchState = { phase: "idle" };
  /** A newer search, or a stop, bumps it, so an older answer is ignored. */
  #seq = 0;
  #timer: ReturnType<typeof setTimeout> | null = null;

  constructor(deps: SearchDeps) {
    this.#deps = deps;
  }

  get state(): SearchState {
    return this.#state;
  }

  /** The option Enter would pick, or null. */
  get picked(): ShownHit | null {
    const s = this.#state;
    return s.phase === "results" && s.open ? (s.hits[s.active] ?? null) : null;
  }

  /** Each change of the text. Words restart the pause; anything else goes idle. */
  typed(text: string, enabled: boolean): void {
    this.#clearTimer();
    const words = enabled && inputKind(text) === "words" ? tidy(text) : "";
    const s = this.#state;
    if ([...words].length < MIN_AUTO_CHARS) return this.#stop();
    if (s.phase !== "waiting" && "words" in s && s.words === words) return;
    if (s.phase === "searching") this.#deps.cancel();
    this.#seq++;
    this.#set({ phase: "waiting", words });
    this.#timer = setTimeout(() => {
      this.#timer = null;
      this.#start(words);
    }, PAUSE_MS);
  }

  /** Enter with no option picked, or the Search button: search now. The same words already
   * searching or shown only open the list. */
  submit(text: string): void {
    this.#clearTimer();
    if (inputKind(text) !== "words") return;
    const words = tidy(text);
    const s = this.#state;
    if (s.phase === "searching" && s.words === words) return;
    if (s.phase === "results" && s.words === words) return this.#set({ ...s, open: true });
    this.#start(words);
  }

  /** ArrowDown or ArrowUp. Opens a closed list. Wraps. Returns whether it used the key. */
  move(key: "ArrowDown" | "ArrowUp"): boolean {
    const s = this.#state;
    if (s.phase !== "results" || s.hits.length === 0) return false;
    const n = s.hits.length;
    const active = key === "ArrowDown" ? (s.active + 1) % n : s.active <= 0 ? n - 1 : s.active - 1;
    this.#set({ ...s, open: true, active });
    return true;
  }

  /** Closes an open list, or stops a pending or running search. Returns whether it used the key. */
  escape(): boolean {
    const s = this.#state;
    if (s.phase === "results" && s.open) {
      this.#set({ ...s, open: false });
      return true;
    }
    if (s.phase === "waiting" || s.phase === "searching") {
      this.#stop();
      return true;
    }
    return false;
  }

  /** Focus left the box: closes the list, keeps the results. */
  blur(): void {
    const s = this.#state;
    if (s.phase === "results" && s.open) this.#set({ ...s, open: false });
  }

  /** After a pick, or when the box is cleared: forget everything. */
  reset(): void {
    this.#stop();
  }

  #set(state: SearchState) {
    this.#state = state;
    this.#deps.set(state);
  }

  #clearTimer() {
    if (this.#timer !== null) clearTimeout(this.#timer);
    this.#timer = null;
  }

  #stop() {
    this.#clearTimer();
    if (this.#state.phase === "searching") this.#deps.cancel();
    this.#seq++;
    if (this.#state.phase !== "idle") this.#set({ phase: "idle" });
  }

  #start(words: string) {
    const seq = ++this.#seq;
    this.#set({ phase: "searching", words });
    this.#deps.search(words).then(
      (found) => {
        if (seq !== this.#seq) return;
        const hits = found.map((h) => ({ ...h, thumb: null }));
        this.#set({ phase: "results", words, hits, active: -1, open: true });
        for (const h of hits) void this.#thumb(seq, h.id);
      },
      (e) => {
        if (seq !== this.#seq) return;
        const message = errText(e);
        this.#set(message === CANCELLED ? { phase: "idle" } : { phase: "failed", words, message });
      },
    );
  }

  async #thumb(seq: number, id: string) {
    const thumb = await this.#deps.thumbnail(id).catch(() => null);
    const s = this.#state;
    if (!thumb || seq !== this.#seq || s.phase !== "results") return;
    this.#set({ ...s, hits: s.hits.map((h) => (h.id === id ? { ...h, thumb } : h)) });
  }
}

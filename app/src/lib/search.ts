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

export function inputKind(text: string): InputKind {
  const t = text.trim();
  if (!t) return "empty";
  return /^[a-z][a-z0-9+.-]*:\/\//i.test(t) ? "link" : "words";
}

/** Whether an `input` event of this `inputType` typed or deleted text key by key. A paste, a drop,
 * an undo and a change that names no type did not. */
export function typedByHand(inputType: string | undefined): boolean {
  return /^(insertText|insertCompositionText|insertFromComposition|delete[A-Z][A-Za-z]*)$/.test(inputType ?? "");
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
  | { phase: "results"; words: string; hits: ShownHit[]; active: number | null; open: boolean }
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
  set(state: SearchState): void;
}

const tidy = (text: string) => text.trim().replace(/\s+/g, " ");
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export class Searcher {
  #deps: SearchDeps;
  #state: SearchState = { phase: "idle" };
  #seq = 0;
  #timer: ReturnType<typeof setTimeout> | null = null;
  #held = false;

  constructor(deps: SearchDeps) {
    this.#deps = deps;
  }

  get state(): SearchState {
    return this.#state;
  }

  get activeHit(): ShownHit | null {
    const s = this.#state;
    return s.phase === "results" && s.open && s.active !== null ? (s.hits[s.active] ?? null) : null;
  }

  /** Each change of the text by a key. Words restart the pause; anything else goes idle. */
  typed(text: string, enabled: boolean): void {
    this.#clearTimer();
    if (inputKind(text) === "empty") this.#held = false;
    const words = enabled && !this.#held && inputKind(text) === "words" ? tidy(text) : "";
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

  /** A change of the text that no key typed, such as a paste. The pause never searches it, nor
   * what is typed after it, until Enter or an empty box: a wrong clipboard may hold a secret. */
  pasted(text: string, enabled: boolean): void {
    this.#held = true;
    this.typed(text, enabled);
  }

  /** Enter with no option picked, or the Search button: search now. The same words already
   * searching or shown only open the list. */
  submit(text: string): void {
    this.#clearTimer();
    if (inputKind(text) !== "words") return;
    this.#held = false;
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
    const down = s.active === null ? 0 : (s.active + 1) % n;
    const up = s.active === null || s.active === 0 ? n - 1 : s.active - 1;
    const active = key === "ArrowDown" ? down : up;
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
    this.#held = false;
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
        this.#set({ phase: "results", words, hits, active: null, open: true });
        for (const h of hits) void this.#thumb(seq, h.id);
      },
      (e) => {
        if (seq !== this.#seq) return;
        this.#set({ phase: "failed", words, message: errText(e) });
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

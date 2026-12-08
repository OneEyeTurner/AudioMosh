import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import * as api from "./api";
import { EMPTY_LIBRARY, capBytes, type LibraryEntry, type LibraryView } from "./library";
import { store } from "./store.svelte";
import { AUDIO_EXTENSIONS } from "./util";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Shows up to two lines, then how many more. */
function report(lines: string[], what: string) {
  for (const line of lines.slice(0, 2)) store.toast(line);
  if (lines.length > 2) store.toast(`${lines.length - 2} more ${what}.`);
}

/** The personal library: saved downloads and local files. Rust owns the index and the files;
 * this keeps the last list it sent and the panel's open state. `App` shows the panel, so it
 * stays open when the user enters or leaves a room. */
class Library {
  open = $state(false);
  view = $state<LibraryView>(EMPTY_LIBRARY);
  /** The list arrived at least once. */
  loaded = $state(false);
  adding = $state(false);
  /** Entry ids being removed or queued, so their buttons wait. */
  busy = $state<Record<number, true>>({});
  /** Saved downloads' bytes at the last list, so a save that crosses the limit warns once. */
  #bytes: number | null = null;
  /** Each list or change is numbered when it starts. The view shows the newest that answered. */
  #asked = 0;
  #shown = 0;

  /** Listens for changes Rust makes: a saved download, a play, a removal. Returns a function
   * that stops. */
  async start(): Promise<() => void> {
    const off = await listen("library://changed", () => void this.refresh());
    void this.refresh();
    return off;
  }

  /** The limit in bytes, or null with none. */
  get capBytes(): number | null {
    const gb = store.settings.libraryCapGb;
    return gb === null ? null : capBytes(gb);
  }
  get over(): boolean {
    const cap = this.capBytes;
    return cap !== null && this.view.downloadBytes > cap;
  }

  async refresh() {
    const n = ++this.#asked;
    try {
      this.#show(n, await api.libraryList());
    } catch (e) {
      console.warn("Library:", errText(e));
    }
  }

  /** Shows `v`, the answer to call `n`, unless a call that started later answered first. A change
   * answered late lists again, since a list that started after it may not include it. */
  #show(n: number, v: LibraryView, change = false) {
    if (n < this.#shown) {
      if (change) void this.refresh();
      return;
    }
    this.#shown = n;
    this.view = v;
    this.loaded = true;
    if (v.notice) store.toast(v.notice);
    // Saved downloads growing past the limit say so once, and never remove anything. A library
    // already over it at launch, or over a limit the user just lowered, waits for the panel.
    const cap = this.capBytes;
    const before = this.#bytes;
    this.#bytes = v.downloadBytes;
    if (cap !== null && before !== null && before <= cap && v.downloadBytes > cap && !this.open) {
      store.toast("Your library is over its limit. Open Library to choose what to remove.", "info");
    }
  }

  show() {
    this.open = true;
    void this.refresh();
  }

  async addFiles() {
    if (this.adding) {
      store.toast("Still adding the last files. Try again in a moment.", "info");
      return;
    }
    let picked: string[] | null;
    try {
      picked = await open({
        multiple: true,
        directory: false,
        title: "Add songs to your library",
        filters: [{ name: "Audio", extensions: AUDIO_EXTENSIONS }],
      });
    } catch (e) {
      store.toast(errText(e));
      return;
    }
    if (picked?.length) await this.addPaths(picked);
  }

  /** Adds files the user picked or dropped. */
  async addPaths(paths: string[]) {
    if (this.adding) {
      store.toast("Still adding the last files. Try again in a moment.", "info");
      return;
    }
    this.adding = true;
    try {
      const n = ++this.#asked;
      const r = await api.libraryAddFiles(paths);
      this.#show(n, r.library, true);
      report(r.failed, "files could not be added");
      const added = paths.length - r.failed.length;
      if (added > 0) store.toast(added === 1 ? "Added 1 song to your library." : `Added ${added} songs to your library.`, "info");
    } catch (e) {
      store.toast(errText(e));
    } finally {
      this.adding = false;
    }
  }

  async #with(ids: number[], f: () => Promise<void>) {
    if (ids.some((id) => this.busy[id])) return;
    for (const id of ids) this.busy[id] = true;
    try {
      await f();
    } catch (e) {
      store.toast(errText(e));
    } finally {
      for (const id of ids) delete this.busy[id];
    }
  }

  /** Resolves true once the entries are gone from the list. */
  async remove(ids: number[]): Promise<boolean> {
    let ok = false;
    await this.#with(ids, async () => {
      const n = ++this.#asked;
      this.#show(n, await api.libraryRemove(ids), true);
      ok = true;
    });
    return ok;
  }

  /** Queues an entry in this room, through the same path as files. */
  async queue(e: LibraryEntry) {
    await this.#with([e.id], async () => {
      const failed = await api.libraryQueue([e.id]);
      if (failed.length) report(failed, "songs could not be queued");
      else store.toast(`Queued ${e.title}.`, "info");
    });
  }
}

export const library = new Library();

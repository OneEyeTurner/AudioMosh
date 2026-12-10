import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { createSubscriber } from "svelte/reactivity";
import * as api from "./api";
import { EMPTY_LIBRARY, capBytes, keepOf, replaces, type Keep, type LibraryEntry, type LibraryView } from "./library";
import { store } from "./store.svelte";
import { AUDIO_EXTENSIONS } from "./util";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

const minutes = createSubscriber((update) => {
  const t = setInterval(update, 60_000);
  return () => clearInterval(t);
});

/** Now, for day labels. A page that shows one reads it again each minute, so Today turns into
 * Yesterday at midnight. */
export function dayNow(): number {
  minutes();
  return Date.now();
}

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
  keeping = $state<Record<number, true>>({});
  keepFailed = $state<Record<number, string>>({});
  /** Saved downloads' bytes at the last list, so a save that crosses the limit warns once. */
  #bytes: number | null = null;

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
    try {
      this.#show(await api.libraryList());
    } catch (e) {
      console.warn("Library:", errText(e));
    }
  }

  /** Shows `v` unless the list shown is newer: answers can arrive out of order, and Rust numbers
   * each list by the changes saved before it. A notice is said once either way. */
  #show(v: LibraryView) {
    if (v.notice) store.toast(v.notice);
    if (!replaces(this.loaded ? this.view : null, v)) return;
    this.view = v;
    this.loaded = true;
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
      const r = await api.libraryAddFiles(paths);
      this.#show(r.library);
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
    if (ids.some((id) => this.busy[id])) {
      store.toast("A song here is still being queued or removed. Try again in a moment.", "info");
      return;
    }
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
      this.#show(await api.libraryRemove(ids));
      ok = true;
    });
    return ok;
  }

  /** Queues an entry in this room, through the same path as files. `say: false` leaves the
   * "Queued" toast to the caller. Resolves true once it is queued. */
  async queue(e: LibraryEntry, say = true): Promise<boolean> {
    let ok = false;
    await this.#with([e.id], async () => {
      const failed = await api.libraryQueue([e.id]);
      if (failed.length) report(failed, "songs could not be queued");
      else {
        ok = true;
        if (say) store.toast(`Queued ${e.title}.`, "info");
      }
    });
    return ok;
  }

  keepFor(entry: number, keepKey: string | null): Keep | null {
    return keepOf(keepKey, this.view, !!this.keeping[entry], this.keepFailed[entry] ?? null);
  }

  /** Keeps a copy of my queued download. A press while it saves only says so. */
  async keep(entry: number, title: string) {
    if (this.keeping[entry]) {
      store.toast(`Still saving ${title}.`, "info");
      return;
    }
    this.keeping[entry] = true;
    delete this.keepFailed[entry];
    try {
      this.#show(await api.keepQueued(entry));
      store.toast(`Kept ${title} in your library.`, "info");
    } catch (e) {
      this.keepFailed[entry] = errText(e);
    } finally {
      delete this.keeping[entry];
    }
  }

  forget(ids: number[]) {
    for (const id of ids) delete this.keepFailed[id];
  }
}

export const library = new Library();

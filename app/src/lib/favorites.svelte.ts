import * as api from "./api";
import { mainAction, type FavoriteSort, type FavoriteView } from "./favorites";
import { library } from "./library.svelte";
import { store } from "./store.svelte";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
const songs = (n: number) => (n === 1 ? "1 song" : `${n.toLocaleString("en")} songs`);
const named = (f: FavoriteView) => (f.artist ? `${f.title} by ${f.artist}` : f.title);

/** How long the Undo toast stays. Ctrl+Z works after it goes, until the next removal. */
const UNDO_MS = 10_000;

/** The favorites manager: whether it is open, the covers it has fetched, the sort it was left
 * on, and what its buttons and keys do. `store.favorites` stays the one list; every command that
 * returns the list replaces it. `App` shows the panel, so it stays open when the user enters or
 * leaves a room. */
class Favorites {
  open = $state(false);
  /** Kept while the app runs, and never saved to settings. */
  sort = $state<FavoriteSort>("newest");
  /** `data:` URLs by favorite key. A cover never changes for its key, so these are kept. */
  covers = $state.raw<Record<string, string>>({});
  /** The last removal can be undone. */
  undoable = $state(false);
  /** The keys Undo put back, for the panel to select once. The panel clears it. */
  restored = $state.raw<string[] | null>(null);
  /** A removal or an undo is waiting for Rust. */
  busy = false;
  #removed: string[] = [];
  #toast: number | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;

  show() {
    this.open = true;
    void this.#loadCovers();
  }

  /** Rust keeps the removed favorites for Undo only while the manager is open. */
  close() {
    this.open = false;
    this.#endOffer();
    void api.forgetRemovedFavorites().catch((e) => console.warn("Favorites:", errText(e)));
  }

  async #loadCovers() {
    try {
      this.covers = { ...this.covers, ...(await api.favoriteCovers()) };
    } catch (e) {
      console.warn("Favorites:", errText(e));
    }
  }

  /** Removes `list`, and offers to put it back. Resolves true once they are gone. */
  async remove(list: FavoriteView[]): Promise<boolean> {
    if (!list.length || this.busy) return false;
    this.busy = true;
    try {
      store.favorites = await api.removeFavorites(list.map((f) => f.key));
    } catch (e) {
      store.toast(errText(e));
      return false;
    } finally {
      this.busy = false;
    }
    this.#endOffer();
    this.#removed = list.map((f) => f.key);
    this.undoable = true;
    const text = list.length === 1 ? `Removed ${list[0].title}.` : `Removed ${songs(list.length)}.`;
    const id = store.toast(text, "info", {
      label: "Undo",
      aria: () => (list.length === 1 ? `Undo removing ${list[0].title}` : `Undo removing ${songs(list.length)}`),
      run: () => void this.undo(),
    });
    this.#toast = id;
    this.#timer = setTimeout(() => store.dismissToast(id), UNDO_MS);
    return true;
  }

  /** Puts the last removal back, and hands its keys to the panel to select. */
  async undo(): Promise<void> {
    if (!this.undoable || this.busy) return;
    this.busy = true;
    try {
      store.favorites = await api.undoRemoveFavorites();
    } catch (e) {
      store.toast(errText(e));
      return;
    } finally {
      this.busy = false;
    }
    const have = new Set(store.favorites.map((f) => f.key));
    const back = this.#removed.filter((k) => have.has(k));
    this.#endOffer();
    this.undoable = false;
    this.restored = back;
    store.toast(back.length === 1 ? "Restored 1 song." : `Restored ${songs(back.length)}.`, "info");
  }

  #endOffer() {
    clearTimeout(this.#timer);
    if (this.#toast !== null) store.dismissToast(this.#toast);
    this.#toast = null;
    this.#removed = [];
    this.undoable = false;
  }

  /** What Enter does for `list`: queue what can be queued, else copy. */
  async main(list: FavoriteView[], inRoom: boolean) {
    const entries = library.view.entries;
    if (list.some((f) => mainAction(f, entries, inRoom).kind !== "copy")) await this.queue(list, inRoom);
    else await this.copy(list);
  }

  /** Queues each song that has a link or a library file, one at a time: a link shares the paste
   * box's download, so only one runs. */
  async queue(list: FavoriteView[], inRoom: boolean) {
    if (!inRoom) return void store.toast("Join or host a room to queue songs.", "info");
    const entries = library.view.entries;
    const plan = list.map((f) => ({ f, action: mainAction(f, entries, true) }));
    const ok = plan.filter((p) => p.action.kind !== "copy");
    if (!ok.length) {
      return void store.toast(list.length === 1 ? "AudioMosh has no link or library file for this song." : "None of these songs has a link or a library file.");
    }
    if (ok.some((p) => p.action.kind === "queueLink") && store.fetching) {
      return void store.toast("Still adding the last link. Try again in a moment.", "info");
    }
    let queued = 0;
    let title = "";
    for (const { f, action } of ok) {
      if (action.kind === "queueLibrary") {
        if (await library.queue(action.entry, false)) {
          queued++;
          title = action.entry.title;
        }
      } else if (await store.queueFavorite(f.key)) {
        queued++;
        title = store.linkAdded;
      } else {
        // A cancel leaves no error, and ends the rest.
        if (store.linkError) store.toast(store.linkError);
        break;
      }
    }
    if (!queued) return;
    const skipped = list.length - ok.length;
    store.toast(queued === 1 && !skipped ? `Queued ${title}.` : `Queued ${songs(queued)}.${skipped ? ` ${songs(skipped)} had no link or library file.` : ""}`, "info");
  }

  async copy(list: FavoriteView[]) {
    if (!list.length) return;
    try {
      await api.copyFavorites(list.map((f) => f.key));
      store.toast(list.length === 1 ? `Copied “${named(list[0])}”.` : `Copied ${songs(list.length)}, one a line.`, "info");
    } catch (e) {
      store.toast(errText(e));
    }
  }

  async openLink(f: FavoriteView) {
    if (!f.link) return;
    try {
      await api.openFavoriteLink(f.key);
      store.toast(`Opened ${f.link.host} in your browser.`, "info");
    } catch (e) {
      store.toast(errText(e));
    }
  }
}

export const favorites = new Favorites();

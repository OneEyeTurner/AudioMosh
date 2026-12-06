import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { store } from "./store.svelte";
import * as u from "./update";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Checks GitHub Releases for a newer AudioMosh and installs it when the user asks. A failed
 * check only logs: offline is normal, and nobody asked. */
class Updater {
  state = $state<u.UpdateState>(u.initial);
  /** The running version, shown in the lobby so a tester can see an update land. */
  version = $state("");
  #update: Update | null = null;
  #checking = false;

  /** Starts checking shortly after launch and then every 6 hours. Returns a function that stops. */
  start(): () => void {
    let stopped = false;
    const timers: ReturnType<typeof setTimeout>[] = [];
    getVersion().then(
      (v) => (this.version = v),
      (e) => console.warn("No app version:", errText(e)),
    );
    void (async () => {
      let blocker: string | null;
      try {
        blocker = await invoke<string | null>("update_blocker");
      } catch (e) {
        console.warn("Update check skipped:", errText(e));
        return;
      }
      if (blocker) {
        console.info(`Update check skipped: ${blocker}.`);
        return;
      }
      if (stopped) return;
      timers.push(setTimeout(() => void this.check(), u.FIRST_CHECK_MS));
      timers.push(setInterval(() => void this.check(), u.CHECK_EVERY_MS));
    })();
    return () => {
      stopped = true;
      timers.forEach((t) => clearTimeout(t));
    };
  }

  async check() {
    const k = this.state.phase.kind;
    if (this.#checking || k === "downloading" || k === "installing") return;
    this.#checking = true;
    try {
      const update = await check({ timeout: u.CHECK_TIMEOUT_MS });
      this.#hold(update);
      this.state = update ? u.found(this.state, update.version) : u.upToDate(this.state);
    } catch (e) {
      console.warn("Update check failed:", errText(e));
    } finally {
      this.#checking = false;
    }
  }

  /** Keeps the newest check's update and releases the one before it on the Rust side. */
  #hold(update: Update | null) {
    const old = this.#update;
    this.#update = update;
    if (old && old !== update) old.close().catch(() => {});
  }

  later() {
    this.state = u.later(this.state);
  }

  /** Downloads and verifies first, so a failed download keeps the user in their room. Then leaves
   * the room, installs and restarts. On Windows the installer closes the app and restarts it. */
  async install() {
    const update = this.#update;
    if (!update || this.state.phase.kind !== "ready") return;
    this.state = u.start(this.state);
    try {
      await update.download((e) => (this.state = u.progress(this.state, e)), { timeout: u.DOWNLOAD_TIMEOUT_MS });
      this.state = u.downloaded(this.state);
      if (store.phase === "room") await store.leave();
      await update.install();
      await relaunch();
    } catch (e) {
      console.warn("Update failed:", errText(e));
      this.state = u.failed(this.state, errText(e));
    }
  }
}

export const updater = new Updater();

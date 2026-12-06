import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { store } from "./store.svelte";
import * as u from "./update";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** What `update_info` returns. */
interface UpdateInfo {
  channel: u.Channel;
  blocker: string | null;
}

/** Checks GitHub Releases for a newer AudioMosh and installs it when the user asks. A failed
 * check only logs: offline is normal, and nobody asked. */
class Updater {
  state = $state<u.UpdateState>(u.initial);
  /** The running version, shown in the lobby so a tester can see an update land. */
  version = $state("");
  channel = $state<u.Channel>("prod");
  #update: Update | null = null;
  #checking = false;
  #stopped = false;

  get name() {
    return u.productName(this.channel);
  }

  /** Starts checking shortly after launch and then on the channel's interval. Returns a function
   * that stops. */
  start(): () => void {
    this.#stopped = false;
    let timeout: ReturnType<typeof setTimeout> | undefined;
    let interval: ReturnType<typeof setInterval> | undefined;
    getVersion().then(
      (v) => (this.version = v),
      (e) => console.warn("No app version:", errText(e)),
    );
    void (async () => {
      let info: UpdateInfo;
      try {
        info = await invoke<UpdateInfo>("update_info");
      } catch (e) {
        console.warn("Update check skipped:", errText(e));
        return;
      }
      this.channel = info.channel;
      if (info.blocker) {
        console.info(`Update check skipped: ${info.blocker}.`);
        return;
      }
      if (this.#stopped) return;
      timeout = setTimeout(() => void this.check(), u.FIRST_CHECK_MS);
      interval = setInterval(() => void this.check(), u.CHECK_EVERY_MS[info.channel]);
    })();
    return () => {
      this.#stopped = true;
      clearTimeout(timeout);
      clearInterval(interval);
      this.#hold(null);
    };
  }

  async check() {
    if (this.#checking || this.#stopped || !u.mayCheck(this.state)) return;
    this.#checking = true;
    try {
      const update = await check({ timeout: u.CHECK_TIMEOUT_MS });
      // The user may have clicked the button while this check ran. Its download or install uses
      // the update held then, so leave that one alone.
      if (this.#stopped || !u.mayCheck(this.state)) {
        void update?.close().catch(() => {});
        return;
      }
      if (!update) {
        this.#hold(null);
        this.state = u.upToDate(this.state);
        return;
      }
      if (update.version === this.#update?.version) {
        void update.close().catch(() => {});
      } else {
        this.#hold(update);
      }
      this.state = u.found(this.state, update.version, this.channel === "dev");
      // A dev build downloads first and asks once the update is verified.
      if (this.state.phase.kind === "downloading") await this.#download().catch(() => {});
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

  /** Downloads and verifies the held update. Throws when that fails. */
  async #download() {
    const update = this.#update;
    if (!update) throw new Error("no update to download");
    try {
      await update.download((e) => (this.state = u.progress(this.state, e)), { timeout: u.DOWNLOAD_TIMEOUT_MS });
    } catch (e) {
      // A background download fails quietly: failed() hides it and the next check retries.
      console.warn("Update download failed:", errText(e));
      this.state = u.failed(this.state, errText(e));
      throw e;
    }
    this.state = u.downloaded(this.state);
  }

  later() {
    this.state = u.later(this.state);
  }

  /** Downloads and verifies first, unless that already happened, so a failed download keeps the
   * user in their room. Then leaves the room, installs and restarts. On Windows the installer
   * closes the app and restarts it. */
  async install() {
    const update = this.#update;
    const phase = this.state.phase;
    if (!update || phase.kind !== "ready") return;
    const atClick: u.Place = store.phase;
    this.state = u.start(this.state);
    try {
      if (!phase.downloaded) await this.#download();
    } catch {
      return; // #download has put the reason in the banner.
    }
    try {
      const step = u.nextStep(atClick, store.phase);
      if (step === "leave") await store.leave();
      // A leave the user had already started may still be running.
      if (step === "wait" || store.phase !== "lobby") {
        this.state = u.wait(this.state);
        return;
      }
      await update.install();
      await relaunch();
    } catch (e) {
      console.warn("Update failed:", errText(e));
      this.state = u.failed(this.state, errText(e));
    }
  }
}

export const updater = new Updater();

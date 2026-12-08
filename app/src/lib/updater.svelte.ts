import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { store } from "./store.svelte";
import * as api from "./api";
import * as u from "./update";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** What `update_info` returns. */
interface UpdateInfo {
  channel: u.Channel;
  blocker: string | null;
  /** AudioMosh Dev, whose testers move to AudioMosh. */
  moved: boolean;
}

/** Checks GitHub Releases for a newer AudioMosh and installs it when the user asks. A failed
 * timed check only logs, and Settings shows it: offline is normal, and nobody asked. */
class Updater {
  state = $state<u.UpdateState>(u.initial);
  /** The running version, shown in the lobby so a tester can see an update land. */
  version = $state("");
  channel = $state<u.Channel>("prod");
  /** This is AudioMosh Dev, which no longer updates. See `u.MOVED`. */
  moved = $state(false);
  #update: Update | null = null;
  /** The held update once its download is verified, so a check that finds it again does not
   * download it again. */
  #fetched: Update | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stopped = false;

  get name() {
    return u.productName(this.channel);
  }

  /** Starts checking shortly after launch and then on the channel's interval. Returns a function
   * that stops. */
  start(): () => void {
    this.#stopped = false;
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
        this.state = u.allow(this.state, "it could not read its update details");
        return;
      }
      this.channel = info.channel;
      this.moved = info.moved === true;
      this.state = u.allow(this.state, info.blocker);
      if (info.blocker) {
        console.info(`Update check skipped: ${info.blocker}.`);
        return;
      }
      if (this.#stopped) return;
      this.#schedule(u.FIRST_CHECK_MS);
    })();
    return () => {
      this.#stopped = true;
      clearTimeout(this.#timer);
      this.#hold(null);
    };
  }

  /** The next timed check runs `ms` from now, and each one after it a full interval later. */
  #schedule(ms: number) {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      this.#schedule(u.CHECK_EVERY_MS[this.channel]);
      void this.check(false);
    }, ms);
  }

  /** Checks now, unless a check, a download or an install is under way. The Settings button
   * makes a `manual` check: it brings back a version put off with Later, and the next timed
   * check waits a full interval from now. */
  async check(manual: boolean) {
    if (this.#stopped) return;
    const next = u.begin(this.state, manual);
    if (next === this.state) return;
    this.state = next;
    if (manual) this.#schedule(u.CHECK_EVERY_MS[this.channel]);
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
        this.state = u.upToDate(this.state, Date.now());
        return;
      }
      if (update.version === this.#update?.version) {
        void update.close().catch(() => {});
      } else {
        this.#hold(update);
      }
      this.state = u.found(this.state, update.version, this.channel === "dev", Date.now());
      // A dev build downloads first and asks once the update is verified. A manual check can
      // bring back one that is downloaded already, after Later.
      if (this.state.phase.kind === "downloading" && this.#fetched === this.#update) {
        this.state = u.downloaded(this.state);
      } else if (this.state.phase.kind === "downloading") {
        try {
          await this.#download();
        } catch (e) {
          this.state = u.checkFailed(this.state, u.plainError(errText(e), "download"), Date.now());
        }
      }
    } catch (e) {
      console.warn("Update check failed:", errText(e));
      this.state = u.checkFailed(this.state, u.plainError(errText(e), "check"), Date.now());
    } finally {
      this.state = u.done(this.state);
    }
  }

  /** Keeps the newest check's update and releases the one before it on the Rust side. */
  #hold(update: Update | null) {
    const old = this.#update;
    this.#update = update;
    if (this.#fetched !== update) this.#fetched = null;
    if (old && old !== update) old.close().catch(() => {});
  }

  /** Downloads and verifies the held update. Throws when that fails. */
  async #download() {
    const update = this.#update;
    if (!update) throw new Error("no update to download");
    try {
      await update.download((e) => (this.state = u.progress(this.state, e)), { timeout: u.DOWNLOAD_TIMEOUT_MS });
      this.#fetched = update;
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
    // The app the update starts rejoins the room this one leaves, if it starts within 5 minutes.
    let resume = false;
    try {
      const step = u.nextStep(atClick, store.phase);
      if (step === "leave") {
        resume = await api.prepareRestart(true).then(() => true, () => false);
        await store.leave();
      }
      // A leave the user had already started may still be running.
      if (step === "wait" || store.phase !== "lobby") {
        if (resume) void api.prepareRestart(false).catch(() => {});
        this.state = u.wait(this.state);
        return;
      }
      await u.installAndRelaunch({ mark: api.beforeRelaunch, install: () => update.install(), relaunch });
    } catch (e) {
      if (resume) void api.prepareRestart(false).catch(() => {});
      console.warn("Update failed:", errText(e));
      this.state = u.failed(this.state, errText(e));
    }
  }
}

export const updater = new Updater();

import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { ToolsProgress, ToolsView } from "./youtube";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** YouTube links: whether links to web pages work, and the yt-dlp and Deno that AudioMosh
 * installs when the user asks. The queue panel and Settings share it, so an install started in
 * one shows in the other. */
class YouTube {
  /** Null until the app has asked. */
  view = $state<ToolsView | null>(null);
  installing = $state(false);
  /** The install's last progress event, or null before the first. */
  progress = $state<ToolsProgress | null>(null);
  /** Why the last install did not finish. Empty after a cancel. */
  installError = $state("");
  /** The install just finished, so the queue panel says links are on until the user moves on. */
  justEnabled = $state(false);
  updating = $state(false);
  removing = $state(false);
  /** What the last "Update now" said. */
  updateResult = $state<{ text: string; failed: boolean } | null>(null);

  /** Whether links to web pages can be queued, once the app knows. */
  get ytdlp(): boolean | null {
    return this.view ? this.view.ytdlp : null;
  }

  /** Listens for install progress and for timed updates. Returns a function that stops. */
  async start(): Promise<() => void> {
    const offs = await Promise.all([
      listen<ToolsProgress>("tools://progress", (e) => {
        if (this.installing) this.progress = e.payload;
      }),
      listen("tools://changed", () => void this.refresh(false)),
    ]);
    return () => offs.forEach((off) => off());
  }

  /** Asks again, so a yt-dlp the user just installed works without a restart. The queue panel
   * passes `inUse`: links in use is when AudioMosh checks for new versions. */
  async refresh(inUse: boolean) {
    try {
      this.view = await (inUse ? api.urlSupport() : api.toolsStatus());
    } catch (e) {
      console.warn("YouTube links status:", errText(e));
    }
  }

  /** Resolves true once yt-dlp and Deno are installed. A cancel resolves false and shows no
   * error. */
  async install(): Promise<boolean> {
    if (this.installing) return false;
    this.installing = true;
    this.progress = null;
    this.installError = "";
    this.justEnabled = false;
    try {
      const v = await api.installTools();
      if (!v) return false;
      this.view = v;
      this.justEnabled = true;
      return true;
    } catch (e) {
      this.installError = errText(e);
      await this.refresh(false);
      return false;
    } finally {
      this.installing = false;
      this.progress = null;
    }
  }

  async cancel() {
    try {
      await api.cancelTools();
    } catch (e) {
      console.warn("Cancel install:", errText(e));
    }
  }

  async update() {
    if (this.updating) return;
    this.updating = true;
    this.updateResult = null;
    try {
      const r = await api.updateTools();
      this.view = r.tools;
      this.updateResult = { text: r.message, failed: r.failed };
    } catch (e) {
      this.updateResult = { text: errText(e), failed: true };
      await this.refresh(false);
    } finally {
      this.updating = false;
    }
  }

  /** Resolves true once AudioMosh's copies are gone. */
  async remove(): Promise<boolean> {
    if (this.removing) return false;
    this.removing = true;
    this.updateResult = null;
    try {
      this.view = await api.removeTools();
      this.justEnabled = false;
      return true;
    } catch (e) {
      // A removal that stopped part way can leave nothing usable: show what is there now.
      this.updateResult = { text: errText(e), failed: true };
      await this.refresh(false);
      return false;
    } finally {
      this.removing = false;
    }
  }
}

export const youtube = new YouTube();

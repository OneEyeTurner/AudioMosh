// YouTube links: the "Enable YouTube links" opt-in in the queue panel and the YouTube links
// group of Settings, Library, as pure functions. `youtube.svelte.ts` does the I/O and keeps this free of
// Svelte and Tauri imports, so `node --test` runs the tests in `youtube.test.ts`.

/** The yt-dlp and Deno that AudioMosh installed, as `tools_status` reports them. */
export interface ToolsVersions { ytdlp: string; deno: string }

/** What `url_support`, `tools_status`, `install_tools` and `remove_tools` return. */
export interface ToolsView {
  /** Links to web pages work: a yt-dlp is installed, the user's or AudioMosh's. */
  ytdlp: boolean;
  /** The user installed yt-dlp, which links use before AudioMosh's. */
  system: boolean;
  /** AudioMosh can install yt-dlp and Deno for this OS and CPU. */
  supported: boolean;
  /** AudioMosh's own copies, when installed. */
  managed: ToolsVersions | null;
  /** The last update check that reached GitHub, in Unix ms. */
  checkedAt: number | null;
}

export type ToolsStep = "ytdlp" | "deno" | "install";
/** A `tools://progress` event. `total` is null when GitHub sends no length. */
export interface ToolsProgress { step: ToolsStep; bytes: number; total: number | null }
/** What "Update now" returns: one sentence, and whether it reports a failure. */
export interface UpdateView { tools: ToolsView; message: string; failed: boolean }

/** The one line every opt-in shows. */
export const NOTICE = "Downloading from YouTube may break YouTube's terms. You are responsible for what you play.";

/** How to install yt-dlp, and Deno, which yt-dlp needs for YouTube, without AudioMosh. */
const INSTALL: Record<string, { lead: string; commands: string[] }> = {
  macos: { lead: "With Homebrew:", commands: ["brew install yt-dlp deno"] },
  windows: { lead: "In a terminal:", commands: ["winget install yt-dlp.yt-dlp", "winget install DenoLand.Deno"] },
  linux: { lead: "From your package manager, or with pipx, plus Deno from deno.com:", commands: ['pipx install "yt-dlp[default]"'] },
};

export function installFor(os: string): { lead: string; commands: string[] } {
  return INSTALL[os] ?? INSTALL.linux;
}

/** What the queue panel shows under the paste box: nothing while links work or before it knows,
 * the button where AudioMosh can install yt-dlp, else only the commands. */
export type Offer = "none" | "enable" | "commands";

export function offer(v: ToolsView | null): Offer {
  if (!v || v.ytdlp) return "none";
  return v.supported ? "enable" : "commands";
}

const NAMES: Record<ToolsStep, string> = { ytdlp: "yt-dlp", deno: "Deno", install: "" };

export function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/** The line beside the install's progress bar. */
export function progressText(p: ToolsProgress | null): string {
  if (!p) return "Finding the latest versions…";
  if (p.step === "install") return "Checking and installing…";
  const name = NAMES[p.step];
  if (!p.bytes) return `Downloading ${name}…`;
  return p.total ? `Downloading ${name} · ${megabytes(p.bytes)} of ${megabytes(p.total)}` : `Downloading ${name} · ${megabytes(p.bytes)}`;
}

/** What the screen reader hears: the step, never the byte count. */
export function progressAnnouncement(p: ToolsProgress | null): string {
  if (!p) return "Enabling YouTube links";
  return p.step === "install" ? "Checking and installing" : `Downloading ${NAMES[p.step]}`;
}

/** The bar's value, or null for a bar that only moves. */
export function progressPercent(p: ToolsProgress | null): number | null {
  if (!p || p.step === "install" || !p.total || p.total <= 0) return null;
  return Math.min(100, Math.max(0, Math.floor((p.bytes / p.total) * 100)));
}

/** The first line of the Settings group. */
export function statusText(v: ToolsView | null): string {
  if (!v) return "";
  if (v.system) {
    return v.managed
      ? "Links use the yt-dlp you installed. AudioMosh's copy waits in case you remove yours."
      : "Links use the yt-dlp you installed.";
  }
  if (v.managed) return "On. AudioMosh installed yt-dlp and Deno for YouTube and other sites.";
  if (!v.supported) return "Off. AudioMosh can't install yt-dlp on this computer, but you can.";
  return "Off. Turn them on with Enable YouTube links in a room's queue.";
}

/** The question before Remove. Links keep working when the user has their own yt-dlp. */
export function removeQuestion(v: ToolsView | null): string {
  return v?.system
    ? "Remove the yt-dlp and Deno that AudioMosh installed? Links keep using the yt-dlp you installed."
    : "Remove the yt-dlp and Deno that AudioMosh installed? Links to YouTube and other sites stop working until you turn them on again.";
}

/** How often AudioMosh looks for new versions, in the words of the Settings group. */
export const UPDATE_RULE = "While you use YouTube links, AudioMosh looks for a new yt-dlp once a day and a new Deno once a week.";

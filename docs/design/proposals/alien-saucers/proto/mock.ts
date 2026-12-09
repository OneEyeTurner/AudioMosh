// A stand-in backend, so the app's real Room.svelte runs in a plain page: Tauri's own IPC mock
// answers the commands, and a beat machine plays `stage://levels` the way the engine sends them.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { DEFAULT_SETTINGS } from "../../../../../app/src/lib/settings";
import type { BubbleView } from "../../../../../app/src/lib/bubbles";
import { roomView, SONGS } from "./room";

let epoch = 1;
let bubbleId = 1;
export const backend = { levelsWanted: false, me: 0 };

export function install() {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "get_settings":
          return { settings: { ...DEFAULT_SETTINGS, name: "ada", avatar: roomView(1).members[0].avatar }, notice: null };
        case "app_info":
          return { defaultName: "ada", os: "linux", discordShare: false, discordPresence: false, handoff: { apps: { pause: true, mute: true, default: "pause" }, everything: { pause: false, mute: true, default: "mute" } } };
        case "url_support":
        case "tools_status":
          return { ytdlp: false, system: false, supported: true, managed: null, checkedAt: null };
        case "set_settings":
          return a.settings;
        case "favorites":
          return { favorites: [], notice: null };
        case "set_stage_levels":
          backend.levelsWanted = !!a.on;
          return null;
        case "say":
          void bubble({ id: bubbleId++, from: backend.me, auto: false, kind: "words", text: String(a.text) });
          return null;
        case "react":
          void bubble({ id: bubbleId++, from: backend.me, auto: false, kind: "react", reaction: a.reaction as never });
          return null;
        default:
          (globalThis as { mockCalls?: string[] }).mockCalls?.push(cmd);
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}

export const bubble = (b: BubbleView) => emit("room://bubble", b);
export const nextBubbleId = () => bubbleId++;

export async function room(n: number) {
  const v = roomView(n);
  v.epoch = ++epoch;
  await emit("room://state", v);
  await emit("room://playing", SONGS.filter((s) => s.member < n));
}

/** A song for the stage: a kick on every beat at 122 BPM, a snare on two and four, hats, and a
 * bass line, with a quiet 8-bar intro and then the drop, over and over. Each frame is seven bands
 * from 0 to 255, bass first, 30 a second, as the engine's analyzer sends them. */
export class BeatMachine {
  #t0 = performance.now();
  #timer: ReturnType<typeof setInterval> | undefined;
  playing = false;

  start() {
    this.playing = true;
    this.#t0 = performance.now();
    clearInterval(this.#timer);
    this.#timer = setInterval(() => void this.#tick(), 33);
  }
  stop() {
    this.playing = false;
    clearInterval(this.#timer);
    void emit("stage://levels", [0, 0, 0, 0, 0, 0, 0]);
  }
  levels(now: number): number[] {
    const beat = 60000 / 122;
    const t = now - this.#t0;
    const phrase = (t / (beat * 4 * 8)) % 2; // 8 bars quiet, 8 bars loud
    const loud = phrase >= 1;
    const b = (t % beat) / beat;
    const kick = Math.exp(-b * 9) * (loud ? 1 : 0.55);
    const half = ((t + beat) % (beat * 2)) / (beat * 2);
    const snare = loud ? Math.exp(-half * 18) : 0;
    const hat = Math.exp(-((t % (beat / 2)) / (beat / 2)) * 14) * (loud ? 0.8 : 0.4);
    const pad = loud ? 0.55 : 0.3;
    const wob = 0.08 * Math.sin(t / 900);
    const bands = [kick * 0.95 + 0.1, kick * 0.8 + pad * 0.4, pad * 0.7 + wob, pad * 0.6 + snare * 0.4, snare * 0.7 + pad * 0.3, hat * 0.7 + snare * 0.3, hat * 0.8];
    return bands.map((v) => Math.round(Math.max(0, Math.min(1, v)) * 255));
  }
  async #tick() {
    if (!this.playing) return;
    await emit("stage://levels", this.levels(performance.now()));
  }
}

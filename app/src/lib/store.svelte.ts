import * as api from "./api";
import type { AppEntry, Drops, Intent, KeyView, ListenMode, ModeKind, RoomView, ShareSpec, SourceKind } from "./api";
import { findMember, keyOf, sameKey } from "./util";

export interface Toast { id: number; text: string; kind: "error" | "info" }
export interface MyShare { id: number; label: string; kind: SourceKind; live: boolean; reason: string; gone: boolean }

const NAME_KEY = "audiomosh.name";
const OUTPUT_KEY = "audiomosh.output";
const ZERO_DROPS: Drops = { malformed: 0, unpublished: 0, rateLimited: 0, sendFailed: 0, localFull: 0 };

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

class RoomStore {
  phase = $state<"lobby" | "connecting" | "room">("lobby");
  view = $state<RoomView | null>(null);
  ticket = $state("");
  copied = $state(false);

  name = $state(localStorage.getItem(NAME_KEY) ?? "");
  output = $state<string | null>(localStorage.getItem(OUTPUT_KEY) || null);
  outputDevices = $state<string[]>([]);
  os = $state("");
  lobbyError = $state("");
  lobbyNotice = $state("");

  listen = $state<ListenMode>({ kind: "stage" });
  soloPick = $state<KeyView | null>(null);
  volumes = $state<Record<string, number>>({});
  turnSec = $state(60);

  inPps = $state(0);
  outPps = $state(0);
  underruns = $state(0);
  drops = $state<Drops>(ZERO_DROPS);
  streamPps = $state<Record<string, number>>({});
  discord = $state(false);

  shares = $state<MyShare[]>([]);
  apps = $state<AppEntry[]>([]);
  appsError = $state("");
  appsLoading = $state(false);
  inputDevices = $state<string[]>([]);

  toasts = $state<Toast[]>([]);

  dropsTotal = $derived(Object.values(this.drops).reduce((a, b) => a + b, 0));
  stagePlaying = $derived.by(() => {
    const v = this.view;
    if (!v?.stage) return false;
    if (v.stage.member === v.me) return this.outPps > 0;
    return (this.streamPps[keyOf(v.stage.member, v.stage.source)] ?? 0) > 0;
  });

  #timers: ReturnType<typeof setInterval>[] = [];
  #prev: { t: number; s: api.Stats } | null = null;
  #toastId = 0;

  /** Subscribes to backend events once; returns the unsubscribe function. */
  async init(): Promise<() => void> {
    const off = await api.subscribe({
      state: (v) => this.#onState(v),
      ended: (e) => {
        if (e.reason === "left" && this.phase === "lobby") return;
        const text =
          e.reason === "kicked" ? "The host removed you from the room."
          : e.reason === "disconnected" ? `Disconnected${e.detail ? `: ${e.detail}` : "."}`
          : "You left the room.";
        this.#toLobby(text);
      },
      rejected: (m) => this.toast(m),
      shareStopped: (e) => {
        const r = this.#record(e.source);
        r.live = false;
        r.reason = e.reason;
      },
    });
    api.appInfo().then(
      (info) => {
        this.os = info.os;
        this.discord = info.discordShare;
        if (!this.name) this.name = info.defaultName;
      },
      (e) => this.toast(errText(e)),
    );
    void this.refreshOutputs();
    return off;
  }

  toast(text: string, kind: Toast["kind"] = "error") {
    const id = ++this.#toastId;
    this.toasts = [...this.toasts.slice(-3), { id, text, kind }];
    setTimeout(() => this.dismissToast(id), 7000);
  }
  dismissToast(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }
  #fail = (e: unknown) => this.toast(errText(e));

  async refreshOutputs() {
    try {
      this.outputDevices = await api.listOutputDevices();
    } catch (e) {
      this.#fail(e);
      return;
    }
    if (this.output !== null && !this.outputDevices.includes(this.output)) this.#saveOutput(null);
  }
  #saveOutput(device: string | null) {
    this.output = device;
    localStorage.setItem(OUTPUT_KEY, device ?? "");
  }
  async chooseOutput(device: string | null) {
    const prev = this.output;
    this.#saveOutput(device);
    try {
      await api.setOutput(device);
    } catch (e) {
      this.#saveOutput(prev);
      this.#fail(e);
    }
  }

  host = () => this.#enter((out) => api.hostRoom(this.name.trim(), out));
  join(ticket: string) {
    const t = ticket.trim();
    if (!t) {
      this.lobbyError = "Paste a ticket first.";
      return Promise.resolve();
    }
    return this.#enter((out) => api.joinRoom(t, this.name.trim(), out));
  }

  async #enter(go: (output: string | null) => Promise<api.Joined>) {
    if (this.phase !== "lobby") return;
    if (!this.name.trim()) {
      this.lobbyError = "Enter a name first.";
      return;
    }
    this.lobbyError = "";
    this.lobbyNotice = "";
    this.#reset();
    this.phase = "connecting";
    localStorage.setItem(NAME_KEY, this.name.trim());
    try {
      await this.refreshOutputs();
      const joined = await go(this.output);
      if (this.phase !== "connecting") return; // ended while connecting
      this.ticket = joined.ticket;
      this.#onState(joined.room);
      this.phase = "room";
      this.#timers = [setInterval(() => void this.#pollStats(), 1000), setInterval(() => void this.#pollDiscord(), 5000)];
      void this.refreshOutputs();
    } catch (e) {
      if (this.phase === "connecting") {
        this.phase = "lobby";
        this.lobbyError = errText(e);
      }
    }
  }

  async leave() {
    try {
      await api.leaveRoom();
    } catch (e) {
      this.#fail(e);
    }
    this.#toLobby("");
  }

  #toLobby(notice: string) {
    this.#reset();
    this.phase = "lobby";
    this.lobbyNotice = notice;
  }

  #reset() {
    this.#timers.forEach(clearInterval);
    this.#timers = [];
    this.#prev = null;
    this.view = null;
    this.ticket = "";
    this.copied = false;
    this.listen = { kind: "stage" };
    this.soloPick = null;
    this.volumes = {};
    this.shares = [];
    this.inPps = this.outPps = this.underruns = 0;
    this.drops = ZERO_DROPS;
    this.streamPps = {};
  }

  #onState(v: RoomView) {
    if (this.phase === "lobby" || (this.view && v.epoch < this.view.epoch)) return;
    this.view = v;
    if (v.mode.kind === "roundRobin") this.turnSec = Math.round(v.mode.turnMs / 1000);
    const has = (k: KeyView) => !!findMember(v, k.member)?.sources.some((s) => s.id === k.source);
    if (this.soloPick && !has(this.soloPick)) this.soloPick = null;
    if (this.listen.kind === "solo" && !has(this.listen)) {
      this.toast("The solo source ended. Back to the stage.", "info");
      void this.chooseListen({ kind: "stage" });
    }
    this.#syncShares(v);
  }

  // The room view is the truth for my sources. The local record keeps the ones that vanished, with a reason.
  #syncShares(v: RoomView) {
    const mine = findMember(v, v.me)?.sources ?? [];
    for (const s of mine) {
      const r = this.shares.find((x) => x.id === s.id);
      if (!r) this.shares.push({ id: s.id, label: s.label, kind: s.kind, live: true, reason: "", gone: false });
      else if (!r.live && r.gone) Object.assign(r, { label: s.label, kind: s.kind, live: true, reason: "", gone: false }); // id reused
      else if (r.live) Object.assign(r, { label: s.label, kind: s.kind });
    }
    for (const r of this.shares) {
      if (mine.some((s) => s.id === r.id)) continue;
      if (r.live) {
        r.live = false;
        r.reason ||= "Ended";
      }
      r.gone = true;
    }
  }
  #record(id: number): MyShare {
    if (!this.shares.some((x) => x.id === id))
      this.shares.push({ id, label: `Source ${id}`, kind: "device", live: true, reason: "", gone: false });
    return this.shares.find((x) => x.id === id)!;
  }

  async #pollStats() {
    let s: api.Stats;
    try {
      s = await api.stats();
    } catch {
      return; // a missed poll only freezes the numbers for a second
    }
    if (this.phase !== "room") return;
    const now = performance.now();
    const prev = this.#prev;
    const dt = prev ? (now - prev.t) / 1000 : 0;
    const rate = (cur: number, old: number | undefined) => (dt > 0 && old !== undefined ? Math.max(0, (cur - old) / dt) : 0);
    this.inPps = rate(s.packetsReceived, prev?.s.packetsReceived);
    this.outPps = rate(s.packetsSent, prev?.s.packetsSent);
    this.streamPps = Object.fromEntries(
      s.streams.map((x) => [keyOf(x.member, x.source), rate(x.received, prev?.s.streams.find((p) => p.member === x.member && p.source === x.source)?.received)]),
    );
    this.underruns = s.underruns;
    this.drops = s.drops;
    this.#prev = { t: now, s };
  }
  async #pollDiscord() {
    try {
      this.discord = await api.discordShare();
    } catch {
      /* keep the last known flag */
    }
  }

  async copyTicket() {
    try {
      await navigator.clipboard.writeText(this.ticket);
    } catch {
      this.toast("Could not copy the ticket to the clipboard.");
      return;
    }
    this.copied = true;
    setTimeout(() => (this.copied = false), 2000);
  }

  async intent(i: Intent) {
    try {
      await api.roomIntent(i);
    } catch (e) {
      this.#fail(e);
    }
  }
  setMode(mode: ModeKind) {
    return this.intent(mode === "roundRobin" ? { kind: "setMode", mode, turnMs: this.turnSec * 1000 } : { kind: "setMode", mode });
  }
  commitTurn(value: number | null) {
    if (value === null || !Number.isInteger(value) || value < 10 || value > 3600) {
      this.toast("Turn length is 10 to 3600 seconds.");
      this.turnSec = this.view?.mode.kind === "roundRobin" ? Math.round(this.view.mode.turnMs / 1000) : 60;
      return;
    }
    this.turnSec = value;
    if (this.view?.mode.kind === "roundRobin") void this.setMode("roundRobin");
  }
  takeStage = (m: number, s: number) => this.intent({ kind: "takeStage", member: m, source: s });
  vote(m: number, s: number) {
    const mine = findMember(this.view, this.view?.me ?? -1)?.vote;
    return this.intent({ kind: "vote", key: sameKey(mine, m, s) ? null : { member: m, source: s } });
  }
  async kick(member: number) {
    try {
      await api.kick(member);
    } catch (e) {
      this.#fail(e);
    }
  }

  async chooseListen(l: ListenMode) {
    const prev = this.listen;
    this.listen = l;
    if (l.kind === "solo") this.soloPick = { member: l.member, source: l.source };
    try {
      await api.setListen(l);
    } catch (e) {
      this.listen = prev;
      this.#fail(e);
    }
  }
  toggleSolo(m: number, s: number) {
    const on = this.listen.kind === "solo" && this.listen.member === m && this.listen.source === s;
    return this.chooseListen(on ? { kind: "stage" } : { kind: "solo", member: m, source: s });
  }
  /** True when the stream plays to me: never my own, and only the ones the listen mode picks. */
  heard(m: number, s: number): boolean {
    const v = this.view;
    if (!v || m === v.me) return false;
    const l = this.listen;
    if (l.kind === "mix") return true;
    return l.kind === "solo" ? l.member === m && l.source === s : sameKey(v.stage, m, s);
  }
  volume = (m: number, s: number) => this.volumes[keyOf(m, s)] ?? 1;
  async setVolume(m: number, s: number, gain: number) {
    this.volumes[keyOf(m, s)] = gain;
    try {
      await api.setVolume(m, s, gain);
    } catch (e) {
      this.#fail(e);
    }
  }

  async loadApps() {
    this.appsLoading = true;
    this.appsError = "";
    try {
      const seen = new Set<string>();
      this.apps = (await api.listApps()).filter((a) => !seen.has(a.name) && !!seen.add(a.name));
    } catch (e) {
      this.apps = [];
      this.appsError = errText(e);
    } finally {
      this.appsLoading = false;
    }
  }
  async loadInputs() {
    try {
      this.inputDevices = await api.listInputDevices();
    } catch (e) {
      this.inputDevices = [];
      this.#fail(e);
    }
  }
  startShare = (spec: ShareSpec, label: string) => api.share(spec, label);
  async stopShare(id: number) {
    try {
      await api.stopShare(id);
    } catch (e) {
      this.#fail(e);
      return;
    }
    const r = this.#record(id);
    r.live = false;
    r.gone = false;
    r.reason = "by you";
  }
}

export const store = new RoomStore();

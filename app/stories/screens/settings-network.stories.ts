// Settings, open at Network, as the app fills it in.
import type { Meta } from "@storybook/svelte-vite";
import type { Hearing, NetworkNow } from "../../src/lib/network";
import type { Settings } from "../../src/lib/settings";
import { resumed, room } from "../fixtures/room";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, drive, press, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/Network settings" } satisfies Meta<typeof Screen>;
export default meta;

const open = click("settings-button", "settings-tab-network");

/** Once the room shows, since the lobby before it has a gear of its own. */
const openInRoom = drive(async (page, user) => {
  await page.findByTestId("leave-button", {}, { timeout: 5000 });
  await press(page, user, ["settings-button", "settings-tab-network"]);
});

/** In a room with my own app share on stage, or a friend's. */
const inRoom = (stage: "mine" | "theirs", hearing: Hearing, settings: Partial<Settings>, now?: NetworkNow) =>
  screen(() => {
    const world = defaultWorld();
    const view = room(stage === "mine" ? { stage: [[0, 0]] } : { me: now ? 2 : 0 });
    return { ...world, settings: { ...world.settings, ...settings }, room: { ...resumed(view), hearing }, joinRoom: view, events: now ? { "room://network": now } : {} };
  }, openInRoom);

const on = (os: string) =>
  screen(() => {
    const world = defaultWorld();
    return { ...world, info: { ...world.info, os } };
  }, open);

export const InTheLobby = on("linux");
export const HearingMyShareWithTheRoom = inRoom("mine", { kind: "on", heardMs: 370, atFloor: false }, { hearWithRoom: true, nudgeMs: 50 });
/** It comes back by itself when the Discord share ends. The switch still works, so the user can turn it off. */
export const DiscordShareLive = inRoom("mine", { kind: "blocked", why: "discordShare" }, { hearWithRoom: true });
/** A listener on Smooth whose nudge asks for earlier than its buffer. */
export const ListeningAtTheFloor = inRoom("theirs", { kind: "idle" }, { buffer: "smooth", nudgeMs: -50 });
/** A guest on a relay with Bluetooth headphones. */
export const RightNowOverARelay = inRoom("theirs", { kind: "idle" }, {}, {
  trip: { kind: "relay", rttMs: 184, name: "euw1-1.relay.n0.iroh.link" },
  heard: { loss: { lostPct: 2.4, latePct: 11.8 }, bufferMs: 188, targetMs: 200 },
  outputMs: 160,
  wireless: true,
});
export const OnWindows = on("windows");
export const OnAMac = on("macos");

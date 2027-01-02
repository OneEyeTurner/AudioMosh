// Settings, open at Network, as the app fills it in.
import type { Meta } from "@storybook/svelte-vite";
import type { Hearing } from "../../src/lib/network";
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
const inRoom = (stage: "mine" | "theirs", hearing: Hearing, settings: Partial<Settings>) =>
  screen(() => {
    const world = defaultWorld();
    const view = room(stage === "mine" ? { stage: [[0, 0]] } : {});
    return { ...world, settings: { ...world.settings, ...settings }, room: { ...resumed(view), hearing }, joinRoom: view };
  }, openInRoom);

const on = (os: string) =>
  screen(() => {
    const world = defaultWorld();
    return { ...world, info: { ...world.info, os } };
  }, open);

export const InTheLobby = on("linux");
export const HearingMyShareWithTheRoom = inRoom("mine", { kind: "on", heardMs: 370, atFloor: false }, { hearWithRoom: true, nudgeMs: 50 });
/** The switch still works, so the user can turn it off, or off and on once the Discord share ends. */
export const DiscordShareLive = inRoom("mine", { kind: "blocked", why: "discordShare" }, { hearWithRoom: true });
/** A listener on Smooth whose nudge asks for earlier than its buffer. */
export const ListeningAtTheFloor = inRoom("theirs", { kind: "idle" }, { buffer: "smooth", nudgeMs: -50 });
export const OnWindows = on("windows");
export const OnAMac = on("macos");

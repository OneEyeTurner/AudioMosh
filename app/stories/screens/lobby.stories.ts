import type { Meta } from "@storybook/svelte-vite";
import { updater } from "../../src/lib/updater.svelte";
import { bix, friendInvite, miro } from "../fixtures/friendInvites";
import { defaultWorld, favorites, library, recentRooms, type World } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, drive, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/Lobby" } satisfies Meta<typeof Screen>;
export default meta;

const world = (change: Partial<World> = {}) => () => ({ ...defaultWorld(), ...change });

export const FirstRun = screen(world());
export const RecentRooms = screen(world({ recent: recentRooms() }));
export const InviteLink = screen(world({ inbox: { pending: { id: 1, host: "H4XM-2QPD", atMs: Date.now(), lapsesInMs: 600_000 }, offered: null, version: 1 } }));
export const WaitingToBeLetIn = screen(
  world({ join: "knock" }),
  drive(async (page, user) => {
    await user.type(await page.findByTestId("ticket-input"), "not-a-real-ticket");
    await user.click(page.getByTestId("join-button"));
    await page.findByTestId("own-device");
  }),
);
export const UpdateReady = screen(world({ update: "1.1.0" }), async () => {
  // The app's first check waits ten seconds. This one runs as soon as the updater may check.
  while (updater.state.allowed.kind !== "yes") await new Promise((done) => setTimeout(done, 50));
  await updater.check(true);
});
export const Settings = screen(world(), click("settings-button"));
export const DiscordSettings = screen(world(), click("settings-button", "settings-tab-discord"));
export const Library = screen(world({ library: library() }), click("library-button"));
export const Favorites = screen(world({ favorites: favorites() }), click("favorites-button"));
const prompt = (name: string, ...invites: ReturnType<typeof friendInvite>[]) => ({
  ...screen(world({ events: { "friends://invites": invites } })),
  name: `Invite prompt: ${name}`,
});

export const Invited = prompt("Lobby, host invite", friendInvite(bix, 5, 16));
export const MemberInvited = prompt("Lobby, member invite", friendInvite(bix, 3, 16, { kind: "member", host: null }));
export const TwoInvites = prompt("Lobby, two invites", friendInvite(bix, 5, 16), friendInvite({ ...miro, picture: null }, 2, 8, { kind: "member", host: "Ada" }));

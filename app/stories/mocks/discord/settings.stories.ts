// A design to comment on, not shipped UI: no sign-in code exists. Each story opens the real Settings
// at Discord and mounts the mock there.
import type { Meta } from "@storybook/svelte-vite";
import DiscordSettings from "./DiscordSettings.svelte";
import type { Account } from "./friends";
import Placed from "./Placed.svelte";
import { placed } from "./placed";

const meta = { title: "Mocks/Discord/Settings", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const ada = { kind: "signedIn", name: "Ada", handle: "ada.static" } as const;
const story = (account: Account) =>
  placed(DiscordSettings, { account }, { into: '[data-testid="settings-panel-discord"]', at: "start", replace: account.kind === "signedIn" }, ["settings-button", "settings-tab-discord"]);

/** Today's two boxes stay below the new Account part. */
export const SignedOut = story({ kind: "signedOut" });
export const SignedIn = story({ ...ada, friends: { total: 37, onAudioMosh: 4, live: false } });
export const LiveStatusOn = story({ ...ada, friends: { total: 37, onAudioMosh: 4, live: true } });
/** Discord gave the profile and no friends list. */
export const ProfileOnly = story({ ...ada, friends: null });

// Settings, open at Discord, for each thing the Account group can show.
import type { Meta } from "@storybook/svelte-vite";
import type { DiscordAccount } from "../../src/lib/account";
import type { Settings } from "../../src/lib/settings";
import { signedIn } from "../fixtures/discord";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/Discord settings" } satisfies Meta<typeof Screen>;
export default meta;

const story = (discord: DiscordAccount, settings: Partial<Settings> = {}) =>
  screen(() => {
    const world = defaultWorld();
    return { ...world, settings: { ...world.settings, ...settings }, discord };
  }, click("settings-button", "settings-tab-discord"));

export const SignedOut = story({ kind: "signedOut" });
export const SigningIn = story({ kind: "signingIn" });
export const SignedIn = story(signedIn());
/** "List this device for Discord friends" off. */
export const SignedInNotListed = story(signedIn(), { friendsFindMe: false });
export const SignedInNoPicture = story(signedIn({ name: "Bix", handle: "bix.wav", picture: null, friends: 1 }));
/** Discord gave the profile and no friends list. */
export const ProfileOnly = story(signedIn({ friends: null }));
export const PassNotice = story(signedIn({ pass: false, notice: "AudioMosh's sign-in service is not reachable right now. AudioMosh will try again." }));
/** Both boxes are on, and Discord refused the Join button. */
export const JoinRefused = screen(
  () => {
    const w = defaultWorld();
    return { ...w, discord: signedIn(), joinRefused: true, settings: { ...w.settings, discordPresence: true } };
  },
  click("settings-button", "settings-tab-discord"),
);

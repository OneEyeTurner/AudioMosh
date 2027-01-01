// Settings, open at Discord, for each thing the Account group can show.
import type { Meta } from "@storybook/svelte-vite";
import type { DiscordAccount } from "../../src/lib/account";
import type { Settings } from "../../src/lib/settings";
import { signedIn } from "../fixtures/discord";
import { bix, juno } from "../fixtures/friendInvites";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, drive, press, screen, screenMeta } from "./screen";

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
/** Two friends' invites muted, each with Unmute. */
export const MutedInvites = screen(
  () => ({ ...defaultWorld(), discord: signedIn(), muted: [bix, juno] }),
  drive(async (page, user) => {
    await press(page, user, ["settings-button", "settings-tab-discord"]);
    (await page.findByTestId("unmute-juno")).scrollIntoView();
  }),
);
export const PassNotice = story(signedIn({ pass: false, notice: "AudioMosh's sign-in service is not reachable right now. AudioMosh will try again." }));
/** The members' box in view, which is the last of the category. */
const membersBox = (settings: Partial<Settings>) =>
  screen(
    () => {
      const w = defaultWorld();
      return { ...w, discord: signedIn(), settings: { ...w.settings, discordPresence: true, ...settings } };
    },
    drive(async (page, user) => {
      await press(page, user, ["settings-button", "settings-tab-discord"]);
      (await page.findByTestId("presence-members-toggle")).scrollIntoView();
    }),
  );

export const JoinShared = membersBox({});
/** Its own Join is on, and members may not show it. */
export const JoinNotShared = membersBox({ discordJoinMembers: false });
/** With its own Join off, the members' box is disabled and says why. */
export const JoinOff = membersBox({ discordJoin: false, discordJoinSet: true });
/** Its own boxes are on, and Discord refused the Join button. */
export const JoinRefused = screen(
  () => {
    const w = defaultWorld();
    return { ...w, discord: signedIn(), joinRefused: true, settings: { ...w.settings, discordPresence: true } };
  },
  click("settings-button", "settings-tab-discord"),
);

import type { Meta } from "@storybook/svelte-vite";
import type { FriendsView } from "../../src/lib/friends";
import { closedRoom, friends, nobodyInARoom } from "../fixtures/friends";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { drive, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/Lobby friends" } satisfies Meta<typeof Screen>;
export default meta;

/** The lobby with `view` from Rust, after clicking each rail button named in `names`. */
const story = (view: FriendsView, ...names: RegExp[]) =>
  screen(
    () => ({ ...defaultWorld(), friends: view }),
    drive(async (page, user) => {
      for (const name of names) await user.click(await page.findByRole("button", { name }, { timeout: 5000 }));
    }),
  );

export const RoomsAndFriends = story(friends());
export const RoomCard = story(friends(), /^Bix's room/);
export const HostNotAFriend = story(friends(), /^A room with Miro/);
export const FullRoom = story(friends(), /^Dot's room/);
export const RoomThatNeedsALink = story(closedRoom(), /^Bix's room/);
export const FriendCard = story(friends(), /^Echo$/);
export const ManyFriends = story(friends(12));
export const ManyFriendsExpanded = story(friends(12), /^Show 8 more friends$/);
export const NobodyInARoom = story(nobodyInARoom(), /^No friend is in a room$/);
export const Off = story({ kind: "off" });

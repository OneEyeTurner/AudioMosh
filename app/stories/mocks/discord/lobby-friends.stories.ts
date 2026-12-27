// A design to comment on, not shipped UI. Each story is the real lobby with the mock list mounted
// beside the form.
import type { Meta } from "@storybook/svelte-vite";
import FriendsRail from "./FriendsRail.svelte";
import { friends, nobodyInARoom, type FriendsView } from "./friends";
import Placed from "./Placed.svelte";
import { placed } from "./placed";

const meta = { title: "Mocks/Discord/Lobby friends", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const story = (view: FriendsView) => placed(FriendsRail, { view }, { into: ".lobby .mid", at: "end" });

export const SignedOut = story({ kind: "signedOut" });
export const WithoutLiveStatus = story(friends(false));
export const WithLiveStatus = story(friends(true));
export const NobodyInARoom = story(nobodyInARoom(false));

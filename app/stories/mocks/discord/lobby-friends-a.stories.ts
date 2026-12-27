// A design to comment on, not shipped UI. Each story is the real lobby with the mock list mounted
// beside the form. List A is one column: a row per room, then a row per friend.
import type { Meta } from "@storybook/svelte-vite";
import FriendsGrouped from "./FriendsGrouped.svelte";
import { listStories } from "./lobby";
import Placed from "./Placed.svelte";

const meta = { title: "Mocks/Discord/Lobby friends/A Grouped list", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const stories = listStories(FriendsGrouped, (view) => ({ view }));
export const WithoutLiveStatus = stories.WithoutLiveStatus;
export const WithLiveStatus = stories.WithLiveStatus;
export const NobodyInARoom = stories.NobodyInARoom;
export const SignedOut = stories.SignedOut;

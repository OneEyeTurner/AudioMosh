// A design to comment on, not shipped UI. Each story is the real lobby with the mock list mounted
// beside the form. List C is a strip of faces. Each story starts
// with one card open, as a click leaves it.
import type { Meta } from "@storybook/svelte-vite";
import FriendsSlim from "./FriendsSlim.svelte";
import { listStories } from "./lobby";
import Placed from "./Placed.svelte";

const meta = { title: "Mocks/Discord/Lobby friends/C Slim rail", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const stories = listStories(FriendsSlim, (view) => ({ view, open: view.kind === "signedOut" ? "signin" : view.live ? "Echo" : (view.rooms[0]?.host ?? "none") }));
export const WithoutLiveStatus = stories.WithoutLiveStatus;
export const WithLiveStatus = stories.WithLiveStatus;
export const NobodyInARoom = stories.NobodyInARoom;
export const SignedOut = stories.SignedOut;

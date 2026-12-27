// A design to comment on, not shipped UI. Each story is the real lobby with the mock list mounted
// beside the form. List B is a card per room with one large Join, then a strip of faces.
import type { Meta } from "@storybook/svelte-vite";
import FriendsCards from "./FriendsCards.svelte";
import { listStories } from "./lobby";
import Placed from "./Placed.svelte";

const meta = { title: "Mocks/Discord/Lobby friends/B Room cards", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const stories = listStories(FriendsCards, (view) => ({ view }));
export const WithoutLiveStatus = stories.WithoutLiveStatus;
export const WithLiveStatus = stories.WithLiveStatus;
export const NobodyInARoom = stories.NobodyInARoom;
export const SignedOut = stories.SignedOut;

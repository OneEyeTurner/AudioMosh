// A design to comment on, not shipped UI. Each story is the real lobby with the mock friends rail
// mounted at the window's edge. Some start with one card open, as a click leaves it.
import type { Meta } from "@storybook/svelte-vite";
import { friends, nobodyInARoom, type FriendsView } from "./friends";
import FriendsRail from "./FriendsRail.svelte";
import Placed from "./Placed.svelte";
import { placed, spot } from "./placed";

const meta = { title: "Mocks/Discord/Lobby friends", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

const story = (view: FriendsView, rail: { open?: string; expanded?: boolean } = {}) => placed([spot(FriendsRail, { view, ...rail }, { into: ".lobby .mid", at: "end" })]);

/** As many friends in no room as the rail shows, so it has no chip. */
export const FewFriends = story(friends(false), { open: "Bix" });
export const FewFriendsLiveStatus = story(friends(true), { open: "Echo" });

/** Twelve friends in no room: four faces, then a chip that shows the rest. */
export const ManyFriends = story(friends(false, 12));
export const ManyFriendsLiveStatus = story(friends(true, 12), { open: "Pax" });
/** After the chip. The rail is longer than the window, so it scrolls inside itself. */
export const ManyFriendsExpanded = story(friends(false, 12), { expanded: true });
export const ManyFriendsExpandedLiveStatus = story(friends(true, 12), { expanded: true, open: "Kit" });

export const NobodyInARoom = story(nobodyInARoom(false), { open: "none" });
export const SignedOut = story({ kind: "signedOut" }, { open: "signin" });

/** For a window 800 wide: the rail stays at the edge, clear of the form, and a card opens only on a click. */
export const NarrowWindow = story(friends(true, 12));

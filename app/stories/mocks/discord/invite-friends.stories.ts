// A design to comment on, not shipped UI. The room stories are the real room Ada hosts, with the
// mock section mounted at the top of the invite panel. The lobby story is the friend's side.
import type { Meta } from "@storybook/svelte-vite";
import { resumed, room } from "../../fixtures/room";
import { defaultWorld } from "../../fixtures/world";
import { friends, invitable, type FriendsView, type InviteView } from "./friends";
import FriendsRail from "./FriendsRail.svelte";
import InviteCard from "./InviteCard.svelte";
import InviteFriends from "./InviteFriends.svelte";
import Placed from "./Placed.svelte";
import { placed, spot } from "./placed";

const meta = { title: "Mocks/Discord/Invite friends", component: Placed, parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;

function hosting() {
  const view = room();
  return { ...defaultWorld(), room: resumed(view), joinRoom: view };
}

const story = (view: InviteView) =>
  placed([spot(InviteFriends, { view }, { into: '[data-testid="invite-panel"] .body', at: { before: "section" } })], { open: ["invite-menu", "invite-panel-open"], world: hosting });

export const Default = story(invitable());
export const OneInvited = story(invitable(["Juno"]));
export const RoomFull = story(invitable([], true));
export const NoFriendsAvailable = story({ friends: [], full: false });

const list = friends(false) as Extract<FriendsView, { kind: "friends" }>;
/** The lobby of a friend Bix invited, with the friends list at the window's edge. */
export const InvitedInTheLobby = placed([
  spot(InviteCard, { room: list.rooms[0] }, { into: ".lobby .panel", at: { before: ":scope > label.field" } }),
  spot(FriendsRail, { view: list }, { into: ".lobby .mid", at: "end" }),
]);

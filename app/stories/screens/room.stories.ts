import type { Meta } from "@storybook/svelte-vite";
import type { InviteFriendsView } from "../../src/lib/friendInvites";
import { QUEUE_SOURCE } from "../../src/lib/util";
import { echo, invitable, inviteView, miro, pax } from "../fixtures/friendInvites";
import { members, queue, resumed, room, turns, type RoomSpec } from "../fixtures/room";
import { defaultWorld, favorites, type World } from "../fixtures/world";
import { emit } from "../tauri/backend";
import Screen from "./Screen.svelte";
import { drive, press, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/Room" } satisfies Meta<typeof Screen>;
export default meta;

/** A world that loads straight into the room `spec` describes. */
function inRoom(spec: RoomSpec = {}, change: Partial<World> = {}) {
  return () => {
    const view = room(spec);
    return { ...defaultWorld(), room: resumed(view), joinRoom: view, favorites: favorites(), ...change };
  };
}

/** `click` once the room is up. Until then the page shows the lobby, which has a gear of its own. */
const inRoomClick = (...ids: string[]) =>
  drive(async (page, user) => {
    await page.findByTestId("status-bar");
    await press(page, user, ids);
  });

export const Open = screen(inRoom());

export const AsGuest = screen(inRoom({ me: 2 }));

export const Elected = screen(
  inRoom({
    mode: { kind: "elected" },
    members: members().map((m) => ({ ...m, vote: m.idx === 0 || m.idx === 2 ? { member: 1, source: 0 } : m.idx === 3 ? { member: 3, source: 0 } : null })),
  }),
);

export const RoundRobin = screen(
  inRoom({ mode: { kind: "roundRobin", turnMs: 60_000 }, stage: [[1, QUEUE_SOURCE]], over: { turns: turns() } }),
);

export const Queue = screen(inRoom({ mode: { kind: "queue" }, stage: [[1, QUEUE_SOURCE]], over: { queueNext: { member: 2, source: QUEUE_SOURCE } } }));

export const Multi = screen(
  inRoom({
    mode: { kind: "multi" },
    stage: [
      [1, 0],
      [0, 0],
      [3, 0],
    ],
  }),
);

export const StageFree = screen(inRoom({ stage: [], queue: [] }));

export const Knock = screen(
  inRoom(
    {},
    {
      gate: {
        invites: [{ id: 1, label: "Friday crew", createdMs: Date.now() - 600_000, expiresMs: Date.now() + 3_000_000, onePerson: false, uses: 3, approval: true }],
        knocks: [{ id: 1, name: "Echo", device: "P9QD-3LRT", invite: 1, friend: null, inviteLabel: "Friday crew", inviteCreatedMs: Date.now() - 600_000, kickedBefore: false, sameName: false }],
        known: 3,
      },
    },
  ),
);

export const KnockFromFriend = screen(
  inRoom(
    {},
    {
      gate: {
        invites: [],
        knocks: [{ id: 1, name: "Echo", device: "P9QD-3LRT", invite: null, friend: "Echo Park", inviteLabel: null, inviteCreatedMs: null, kickedBefore: false, sameName: false }],
        known: 3,
      },
    },
  ),
);

/** Bubbles, a reaction, each guest's delay, and a friend whose alien is busy in a menu. */
export const Chatting = screen(
  inRoom(
    {},
    {
      events: {
        "room://latency": [
          { member: 1, heardMs: 60, level: "good", networkMs: 20, ownMs: 40 },
          { member: 2, heardMs: 180, level: "fair", networkMs: 90, ownMs: 90 },
          { member: 3, heardMs: 420, level: "poor", networkMs: 320, ownMs: 100 },
        ],
        "room://busy": [{ member: 2, menu: "library" }],
      },
    },
  ),
  drive(async (page) => {
    await page.findByTestId("status-bar");
    emit("room://bubble", { id: 1, from: 1, auto: false, feeling: "excited", kind: "words", text: "this drop is huge" });
    emit("room://bubble", { id: 2, from: 3, auto: true, feeling: "chill", kind: "quip", text: "Antennae are vibing." });
    emit("room://bubble", { id: 3, from: 2, auto: false, feeling: "plain", kind: "react", reaction: "headbang" });
  }),
);

export const Settings = screen(inRoom(), inRoomClick("settings-button", "settings-tab-appearance"));
export const ShareSheet = screen(inRoom(), inRoomClick("audio-toggle", "share-button"));
export const InviteLinks = screen(
  inRoom(
    {},
    {
      gate: {
        invites: [
          { id: 1, label: "Friday crew", createdMs: Date.now() - 600_000, expiresMs: Date.now() + 3_000_000, onePerson: false, uses: 3, approval: true },
          { id: 2, label: null, createdMs: Date.now() - 60_000, expiresMs: null, onePerson: true, uses: 0, approval: false },
        ],
        knocks: [],
        known: 2,
      },
    },
  ),
  inRoomClick("invite-menu", "invite-panel-open"),
);
export const ModeMenu = screen(inRoom(), inRoomClick("room-mode"));
export const Crew = screen(inRoom(), inRoomClick("crew-button"));
/** Ada and Cleo signed in with Discord, and the host checked their passes. Bix and Dot did not. Cleo's name is cut short and keeps its mark. */
export const CrewVerified = screen(
  inRoom({ members: members().map((m) => ({ ...m, verified: m.idx % 2 === 0, name: m.idx === 2 ? "Cleo of the Velvet Orbit Fan Club" : m.name })) }),
  inRoomClick("crew-button"),
);

/** The invite panel of a host who signed in with Discord. */
function invitePanel(view: InviteFriendsView, ...then: string[]) {
  return screen(inRoom({}, { events: { "friends://invitable": view } }), inRoomClick("invite-menu", "invite-panel-open", ...then));
}

export const InviteFriendsDefault = { ...invitePanel(inviteView()), name: "Invite friends: Default" };
export const InviteFriendsOneInvited = { ...invitePanel(inviteView(), "invite-friend-btn-juno"), name: "Invite friends: One Invited" };
export const InviteFriendsRoomFull = { ...invitePanel(inviteView({ full: true })), name: "Invite friends: Room Full" };
export const InviteFriendsNoFriendsAvailable = { ...invitePanel(inviteView({ friends: [] })), name: "Invite friends: No Friends Available" };
export const InviteFriendsInAnotherRoom = {
  ...invitePanel(inviteView({ friends: [invitable(miro, { inRoom: "Miro" }), invitable(pax, { inRoom: "Kit", invited: true }), invitable({ ...echo, picture: null }, { inRoom: "Fern" })] })),
  name: "Invite friends: In Another Room",
};

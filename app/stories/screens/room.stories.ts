import type { Meta } from "@storybook/svelte-vite";
import type { InviteFriendsView, InviteTo } from "../../src/lib/friendInvites";
import { QUEUE_SOURCE } from "../../src/lib/util";
import { bix, echo, friendInvite, inviteView, juno, longView, miro, online, pax, wren } from "../fixtures/friendInvites";
import { members, queue, resumed, room, turns, type RoomSpec } from "../fixtures/room";
import { defaultWorld, favorites, type World } from "../fixtures/world";
import { emit } from "../tauri/backend";
import Screen from "./Screen.svelte";
import { drive, press, screen, screenMeta, type Page, type User } from "./screen";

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

const knockGate = () => ({
  invites: [{ id: 1, label: "Friday crew", createdMs: Date.now() - 600_000, expiresMs: Date.now() + 3_000_000, onePerson: false, uses: 3, approval: true }],
  knocks: [{ id: 1, name: "Echo", device: "P9QD-3LRT", invite: 1, friend: null, inviteLabel: "Friday crew", inviteCreatedMs: Date.now() - 600_000, kickedBefore: false, sameName: false }],
  known: 3,
});

export const Knock = screen(inRoom({}, { gate: knockGate() }));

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

/** The host's picker, with the lock off and on. */
export const ModeUnlockedHost = { ...screen(inRoom(), inRoomClick("mode-chip")), name: "Mode: Host, Unlocked" };
export const ModeLockedHost = { ...screen(inRoom({ over: { modeLocked: true } }), inRoomClick("mode-chip")), name: "Mode: Host, Locked" };
export const ModeUnlockedMember = { ...screen(inRoom({ me: 2, over: { modeBy: 1 } }), inRoomClick("mode-chip")), name: "Mode: Member, Unlocked" };
export const ModeLockedMember = { ...screen(inRoom({ me: 2, over: { modeLocked: true, modeBy: 0 } }), inRoomClick("mode-label")), name: "Mode: Member, Locked" };
/** A host on an older build has no lock: only it changes the mode. */
export const ModeOlderHostMember = { ...screen(inRoom({ me: 2, over: { hostSpeaks: 35, modeLocked: true } }), inRoomClick("mode-label")), name: "Mode: Member, Older Host" };
/** Bix switches the room to Queue while Cleo watches. */
export const ModeNotice = {
  ...screen(
    inRoom({ me: 2 }),
    drive(async (page) => {
      await page.findByTestId("status-bar");
      emit("room://state", room({ me: 2, mode: { kind: "queue" }, over: { modeBy: 1, epoch: 2 } }));
      await page.findByText(/changed the mode to Queue/);
    }),
  ),
  name: "Mode: Someone Changed It",
};

/** The fullest bar a host has: the invite link, its menu and the open-link chip. The smoke run checks it stays one row at 1100 px. */
export const HostOpenLink = screen(
  inRoom({}, { gate: { invites: [{ id: 2, label: null, createdMs: Date.now() - 60_000, expiresMs: null, onePerson: false, uses: 0, approval: false }], knocks: [], known: 2 } }),
);
export const Crew = screen(inRoom(), inRoomClick("crew-button"));
/** Ada and Cleo signed in with Discord, and the host checked their passes. Bix and Dot did not. Cleo's name is cut short and keeps its mark. */
export const CrewVerified = screen(
  inRoom({ members: members().map((m) => ({ ...m, verified: m.idx % 2 === 0, name: m.idx === 2 ? "Cleo of the Velvet Orbit Fan Club" : m.name })) }),
  inRoomClick("crew-button"),
);

/** The Invite friends modal. `me` 0 hosts. */
function modal(name: string, view: InviteFriendsView, me = 0, then?: (page: Page, user: User) => Promise<void>) {
  const play = drive(async (page, user) => {
    await page.findByTestId("status-bar");
    await press(page, user, ["invite-friends-open"]);
    await then?.(page, user);
  });
  return { ...screen(inRoom({ me }, { events: { "friends://invitable": view } }), play), name: `Invite friends: ${name}` };
}

export const InviteFriendsHost = modal("Host default", inviteView());
export const InviteFriendsMember = modal("Member default", inviteView(), 2);
export const InviteFriendsOneInvited = modal("One invited", inviteView(), 0, (page, user) => press(page, user, ["invite-friend-btn-juno"]));
export const InviteFriendsNeedsUpdate = modal("Needs an update", inviteView({ online: [online(echo), online(juno, { offer: "update" }), online(pax, { offer: "invited" })] }), 2);
export const InviteFriendsInAnotherRoom = modal(
  "In another room",
  inviteView({
    online: [
      online(miro, { where: { kind: "room", host: "Miro" } }),
      online(pax, { where: { kind: "room", host: "Kit" }, offer: "invited" }),
      online({ ...wren, picture: null }, { where: { kind: "room", host: null } }),
    ],
  }),
);
export const InviteFriendsLongList = modal("Long list folded", longView());
export const InviteFriendsSearch = modal("Search", longView(), 0, async (page, user) => {
  await user.type(await page.findByTestId("invite-friends-search"), "ec");
});
export const InviteFriendsRoomFull = modal("Room full", inviteView({ blocked: "full" }));
export const InviteFriendsHostOff = modal("Host has not let members invite", inviteView({ blocked: "host" }), 2);
export const InviteFriendsSignedOut = modal("Signed out", { kind: "signedOut" });
export const InviteFriendsNoneOnline = modal("No friends online", inviteView({ online: [] }));
export const InviteFriendsLooking = modal("Looking", inviteView({ online: [], looking: true }));

const invited = (to: InviteTo = { kind: "own" }) => ({ "friends://invites": [friendInvite(bix, 3, 16, to)] });

export const InvitePromptGuest = { ...screen(inRoom({ me: 2 }, { events: invited() })), name: "Invite prompt: In a room as a guest" };
export const InvitePromptHostConfirm = {
  ...screen(
    inRoom({ members: members().slice(0, 3) }, { events: invited({ kind: "member", host: "Miro" }) }),
    drive(async (page, user) => {
      await page.findByTestId("status-bar");
      // The store ignores a press just after the cards move, and this one only asks.
      await press(page, user, ["friend-invite-join-bix"]);
    }),
  ),
  name: "Invite prompt: Host after one press on Join",
};
export const InvitePromptMany = {
  ...screen(inRoom({ me: 2 }, { events: { "friends://invites": [bix, echo, juno, miro].map((from) => friendInvite(from, 3, 16, { kind: "own" })) } })),
  name: "Invite prompt: Four at once, two shown",
};
export const InvitePromptWithKnock = { ...screen(inRoom({}, { gate: knockGate(), events: invited({ kind: "member", host: null }) })), name: "Invite prompt: With a knock card" };

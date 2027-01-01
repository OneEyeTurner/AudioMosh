// Discord friends for the invite stories. Every name is made up, and each picture is a small
// drawing in a data URI, as the app's CSP lets no remote image in.
import type { FriendSeen } from "../../src/lib/friends";
import type { FriendInviteView, InviteFriendsView, InviteTo, OnlineFriend } from "../../src/lib/friendInvites";

const uri = (body: string) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">${body}</svg>`)}`;

const PICTURES = {
  bix: uri(
    `<rect width="64" height="64" fill="#fde68a"/><path d="M13 30l2-19 13 9zM51 30l-2-19-13 9z" fill="#44403c"/><ellipse cx="32" cy="37" rx="21" ry="18" fill="#57534e"/><circle cx="24" cy="34" r="3.5" fill="#fde68a"/><circle cx="40" cy="34" r="3.5" fill="#fde68a"/><path d="M29 42l3 3 3-3z" fill="#fda4af"/>`,
  ),
  echo: uri(
    `<rect width="64" height="64" fill="#0f172a"/><circle cx="24" cy="38" r="26" fill="#0ea5e9"/><circle cx="24" cy="38" r="18" fill="#0f172a"/><circle cx="24" cy="38" r="11" fill="#f97316"/><circle cx="24" cy="38" r="4" fill="#0f172a"/>`,
  ),
  juno: uri(
    `<rect width="64" height="64" fill="#ecfccb"/><path d="M32 44c-14-2-18-12-17-22 10 1 17 8 17 22zM32 44c14-2 18-12 17-22-10 1-17 8-17 22zM32 40c-5-10-4-20 0-28 4 8 5 18 0 28z" fill="#15803d"/><path d="M21 42h22l-3 16H24z" fill="#c2410c"/>`,
  ),
  pax: uri(
    `<rect width="64" height="64" fill="#bae6fd"/><circle cx="47" cy="16" r="6" fill="#fff"/><path d="M0 56l20-30 12 16 10-12 22 26v8H0z" fill="#334155"/><path d="M20 26l6 8-6 2-5-2z" fill="#f8fafc"/>`,
  ),
  wren: uri(
    `<rect width="64" height="64" fill="#fde68a"/><path d="M8 64c0-13 10-20 24-20s24 7 24 20z" fill="#7c2d12"/><rect x="27" y="36" width="10" height="11" rx="4" fill="#c98f62"/><circle cx="32" cy="27" r="12" fill="#c98f62"/><path d="M19 26c-1-10 5-15 13-15 9 0 14 6 13 15-2-4-5-6-8-6H27c-3 0-6 2-8 6z" fill="#f8fafc"/>`,
  ),
  miro: uri(
    `<rect width="64" height="64" fill="#a7f3d0"/><path d="M8 64c0-13 10-20 24-20s24 7 24 20z" fill="#065f46"/><rect x="27" y="36" width="10" height="11" rx="4" fill="#f1c9a5"/><circle cx="32" cy="27" r="12" fill="#f1c9a5"/><path d="M19 26c-1-10 5-15 13-15 9 0 14 6 13 15-2-4-5-6-8-6H27c-3 0-6 2-8 6z" fill="#b45309"/>`,
  ),
};

const face = (id: keyof typeof PICTURES, name: string, handle: string): FriendSeen => ({ key: id, name, handle, picture: PICTURES[id] });

export const echo = face("echo", "Echo", "echo.fm");
export const juno = face("juno", "Juno", "junebug");
export const pax = face("pax", "Pax", "pax.pax");
export const wren = face("wren", "Wren", "wrenly");
export const miro = face("miro", "Miro", "miro_ok");
export const bix = face("bix", "Bix", "bix.wav");

const NAMES = [
  "Ash", "Bo", "Cass", "Dara", "Eli", "Fern", "Gus", "Hollis", "Ines", "Jude", "Kit", "Lior",
  "Mads", "Nico", "Odette", "Priya", "Quill", "Remy", "Sable", "Tamsin", "Umi", "Vesper",
];
const FILLS = ["#7c3aed", "#0e7490", "#be185d", "#b45309", "#3b7d4f", "#5865f2"];

/** `n` more made-up friends. Every fourth has no picture. */
function crowd(n: number): FriendSeen[] {
  return NAMES.slice(0, n).map((name, i) => ({
    key: name.toLowerCase(),
    name,
    handle: `${name.toLowerCase()}.${["wav", "fm", "ogg"][i % 3]}`,
    picture: i % 4 === 3 ? null : uri(`<rect width="64" height="64" fill="${FILLS[i % FILLS.length]}"/><circle cx="${20 + (i % 3) * 12}" cy="${22 + (i % 2) * 16}" r="${14 + (i % 4) * 3}" fill="#fde68a"/>`),
  }));
}

export const online = (f: FriendSeen, over: Partial<OnlineFriend> = {}): OnlineFriend => ({ ...f, where: { kind: "open" }, offer: "invite", ...over });

type Friends = Extract<InviteFriendsView, { kind: "friends" }>;

/** Four friends in no room and one in another, and two who are not online. */
export function inviteView(over: Partial<Friends> = {}): InviteFriendsView {
  return {
    kind: "friends",
    online: [echo, juno, miro, pax, wren].map((f) => online(f, f === miro ? { where: { kind: "room", host: "Miro" } } : {})),
    offline: crowd(2),
    blocked: null,
    looking: false,
    ...over,
  };
}

/** Enough friends that both sections fold. */
export function longView(): InviteFriendsView {
  const more = crowd(NAMES.length);
  return inviteView({ online: [...[echo, juno, miro, pax, wren], ...more.slice(0, 7)].map((f) => online(f)), offline: more.slice(7) });
}

export const friendInvite = (from: FriendSeen, count: number, cap: number, to: InviteTo = { kind: "own" }): FriendInviteView => ({ from, to, count, cap, expiresMs: Date.now() + 600_000 });

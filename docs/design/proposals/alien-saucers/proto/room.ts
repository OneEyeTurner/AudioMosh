// The sample room: up to 16 members, each with an alien and, for most, a saucer of their own.
// Two of them never picked a saucer, as after an update from 0.4.0: they fly `fromAlien`.
import type { Avatar } from "../../../../../app/src/lib/avatar";
import type { MemberView, NowPlayingView, RoomView, SongView } from "../../../../../app/src/lib/api";
import type { Saucer } from "./saucer";

const art = (a: string, b: string, mark: string) =>
  "data:image/svg+xml," +
  encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs><rect width="40" height="40" fill="url(#g)"/><circle cx="20" cy="20" r="9" fill="none" stroke="#fff" stroke-opacity=".7" stroke-width="2"/><text x="20" y="25" font-size="13" text-anchor="middle" fill="#fff" fill-opacity=".85" font-family="sans-serif">${mark}</text></svg>`,
  );

const alien = (a: Partial<Avatar>): Avatar => ({
  head: "round", eyes: "two", look: "googly", mouth: "smile", top: "antennae", extra: "plain", skin: "lime", backdrop: "night", ...a,
});

interface Seat { name: string; avatar: Avatar; saucer: Saucer | null; sources?: MemberView["sources"]; away?: boolean }

const SEATS: Seat[] = [
  { name: "ada", avatar: alien({ head: "egg", look: "starry", mouth: "grin", top: "antenna", skin: "lilac", backdrop: "nebula" }), saucer: { hull: "classic", paint: "cobalt", lights: "rainbow", dome: "clear", trim: "stars" }, sources: [{ id: 1, label: "Spotify", kind: "apps" }] },
  { name: "bo", avatar: alien({ head: "bean", eyes: "three", mouth: "tongue", top: "pointyEars", extra: "freckles", skin: "tangerine", backdrop: "deep" }), saucer: { hull: "flat", paint: "silver", lights: "cyan", dome: "mint", trim: "flames" }, sources: [{ id: 1, label: "Cider", kind: "apps" }] },
  { name: "cy", avatar: alien({ head: "bulb", eyes: "one", mouth: "ooh", top: "fins", extra: "spots", skin: "aqua", backdrop: "plum" }), saucer: { hull: "ringed", paint: "gold", lights: "pink", dome: "violet", trim: "plain" }, sources: [{ id: 1, label: "Firefox", kind: "apps" }] },
  { name: "dee", avatar: alien({ head: "square", eyes: "four", look: "dot", mouth: "zigzag", top: "roundEars", extra: "blush", skin: "bubblegum", backdrop: "cream" }), saucer: { hull: "pod", paint: "mint", lights: "lemon", dome: "open", trim: "checks" } },
  { name: "eli", avatar: alien({ head: "blob", look: "sleepy", mouth: "fangs", top: "bare", extra: "horn", skin: "mint", backdrop: "forest" }), saucer: null, sources: [{ id: 1, label: "Turntable", kind: "device" }] },
  { name: "fen", avatar: alien({ look: "spiral", skin: "coral", backdrop: "ice" }), saucer: { hull: "classic", paint: "cherry", lights: "white", dome: "rose", trim: "stripe" }, sources: [{ id: 1, label: "Spotify", kind: "apps" }] },
  { name: "gus", avatar: alien({ head: "egg", eyes: "three", look: "dot", mouth: "grin", top: "antenna", extra: "spots", skin: "lemon", backdrop: "rose" }), saucer: { hull: "flat", paint: "lilac", lights: "lime", dome: "amber", trim: "stars" } },
  { name: "hana", avatar: alien({ head: "bean", eyes: "one", look: "starry", mouth: "tongue", top: "fins", extra: "blush", skin: "sky", backdrop: "sand" }), saucer: { hull: "ringed", paint: "sea", lights: "rainbow", dome: "clear", trim: "plain" }, sources: [{ id: 1, label: "mpv", kind: "apps" }] },
  { name: "Maximilian the Magnificent", avatar: alien({ head: "square", mouth: "ooh", top: "pointyEars", extra: "freckles", skin: "silver", backdrop: "dawn" }), saucer: null, away: true },
  { name: "io", avatar: alien({ head: "round", eyes: "four", look: "googly", mouth: "smile", top: "roundEars", skin: "periwinkle" }), saucer: { hull: "pod", paint: "peach", lights: "cyan", dome: "violet", trim: "flames" } },
  { name: "jo", avatar: alien({ head: "blob", eyes: "two", look: "starry", mouth: "grin", top: "fins", skin: "orchid", backdrop: "forest" }), saucer: { hull: "classic", paint: "snow", lights: "pink", dome: "mint", trim: "checks" } },
  { name: "kai", avatar: alien({ head: "bulb", eyes: "three", look: "spiral", mouth: "zigzag", top: "antennae", skin: "lime", backdrop: "deep" }), saucer: { hull: "flat", paint: "steel", lights: "lemon", dome: "clear", trim: "stripe" } },
  { name: "lu", avatar: alien({ head: "egg", eyes: "one", look: "dot", mouth: "fangs", top: "antenna", extra: "horn", skin: "coral", backdrop: "night" }), saucer: { hull: "ringed", paint: "cherry", lights: "white", dome: "rose", trim: "stars" } },
  { name: "mo", avatar: alien({ head: "square", eyes: "two", look: "sleepy", mouth: "tongue", top: "bare", skin: "lemon", backdrop: "plum" }), saucer: { hull: "pod", paint: "cobalt", lights: "lime", dome: "open", trim: "plain" } },
  { name: "nia", avatar: alien({ head: "round", eyes: "three", look: "googly", mouth: "smile", top: "pointyEars", extra: "blush", skin: "bubblegum", backdrop: "ice" }), saucer: { hull: "classic", paint: "gold", lights: "rainbow", dome: "amber", trim: "flames" } },
  { name: "oz", avatar: alien({ head: "bean", eyes: "four", look: "starry", mouth: "ooh", top: "roundEars", extra: "spots", skin: "aqua", backdrop: "sand" }), saucer: { hull: "flat", paint: "mint", lights: "cyan", dome: "violet", trim: "checks" } },
];

export const MAX_SEATS = SEATS.length;

export function members(n: number): MemberView[] {
  return SEATS.slice(0, n).map((s, idx) => ({ idx, name: s.name, peerShort: `peer${idx}`, sources: s.sources ?? [], vote: null, away: !!s.away, avatar: s.avatar, lovesCurrent: false }));
}

/** Each member's own saucer, or null for a peer that sends none. */
export const saucers = (): (Saucer | null)[] => SEATS.map((s) => s.saucer);

export const SONGS: SongView[] = [
  { member: 0, source: 1, title: "Tone Loop 122", artist: "Mosh Test", art: art("#7c3aed", "#0891b2", "TL"), paused: false },
  { member: 1, source: 1, title: "Hum Study 2", artist: "Mosh Test", art: art("#f97316", "#7c2d12", "◐"), paused: true },
  { member: 5, source: 1, title: "Sweep 440", artist: "Test Pattern", art: art("#0ea5e9", "#14532d", "✦"), paused: false },
  { member: 7, source: 1, title: "Pad Drift", artist: "Test Pattern", art: art("#e11d48", "#1e1b4b", "●"), paused: false },
];

const NOW: NowPlayingView = {
  key: { member: 0, source: 1 }, kind: "live", role: "owner", title: "Spotify", sourceKind: "apps", entry: null, play: 0, durationMs: null,
  repeat: { kind: "off" }, effects: { speed: 100, pitch: null, bassDb: 0, reverb: 0 },
  can: { skip: false, volume: true, repeat: false, effects: false, next: true, previous: true, playPause: true },
};

export function roomView(n: number): RoomView {
  return {
    me: 0, host: 0, nextHost: n > 1 ? 1 : null, heir: null, term: 1, epoch: 1, mode: { kind: "open" },
    stage: { member: 0, source: 1 }, members: members(n), queue: [], nowPlaying: NOW, stageLink: null,
  };
}

/** What the prototype's aliens say when they talk. */
export const LINES = ["this drop!!", "who picked this, 10/10", "turn it up", "brb snacks", "👽👽👽", "ok this one slaps", "saucer race after this song?", "ada your lights are sick"];

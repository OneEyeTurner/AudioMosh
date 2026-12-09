// This module has no Svelte or Tauri imports, so `node --test` runs `saucer.test.ts`.
import { OPTIONS as ALIEN, type Avatar } from "./avatar.ts";
import {
  CLASSIC, color, nearestClassic, randomizeSide, validColor,
  type Part, type ShapeOption, type Side, type Worn,
} from "./look.ts";

/** Every option of each part of #153's saucer, in the order `mosh-core` numbers them on the wire (bytes 1 to 5 of `Looks`). */
export const SAUCER = {
  hull: ["classic", "flat", "ringed", "pod"],
  paint: ["silver", "steel", "cobalt", "mint", "lilac", "peach", "cherry", "gold", "sea", "snow"],
  lights: ["lemon", "cyan", "pink", "lime", "white", "rainbow"],
  dome: ["clear", "mint", "rose", "amber", "violet", "open"],
  trim: ["plain", "stripe", "checks", "flames", "stars"],
} as const;

export type SaucerPart = keyof typeof SAUCER;
export type Saucer = { [P in SaucerPart]: (typeof SAUCER)[P][number] };

const PARTS = Object.keys(SAUCER) as SaucerPart[];

/** The domes a derived saucer picks from: every dome but `open`. */
const CLOSED_DOMES = SAUCER.dome.filter((d) => d !== "open");

export const RAINBOW: readonly string[] = ["#f87171", "#fb923c", "#fde047", "#4ade80", "#60a5fa", "#c084fc"];

const pick = <T>(all: readonly T[], i: number): T => all[i % all.length];

/** The saucer of a member who never picked one: drawn from its alien, the same on every screen.
 * `Saucer::from_alien` in `mosh-core` does the same sum. */
export function fromAlien(a: Avatar): Saucer {
  const at = (f: keyof Avatar) => (ALIEN[f] as readonly string[]).indexOf(a[f]);
  return {
    hull: pick(SAUCER.hull, at("head")),
    paint: pick(SAUCER.paint, at("skin") + 3),
    lights: pick(SAUCER.lights, at("backdrop")),
    dome: pick(CLOSED_DOMES, at("eyes")),
    trim: pick(SAUCER.trim, at("extra")),
  };
}

/** The saucer with every part the app does not know, or that is missing, taken from `fromAlien`:
 * what `Looks::saucer` does in Rust. */
export function safeSaucer(saucer: unknown, avatar: Avatar): Saucer {
  const given = (saucer && typeof saucer === "object" ? saucer : {}) as Record<string, unknown>;
  const out = fromAlien(avatar) as Record<SaucerPart, string>;
  for (const p of PARTS) {
    const v = given[p];
    if (typeof v === "string" && (SAUCER[p] as readonly string[]).includes(v)) out[p] = v;
  }
  return out as Saucer;
}

export const SAUCER_SHAPE_SLOTS = ["hull", "dome", "rim", "lights", "trail", "pattern", "decal"] as const;
export const SAUCER_COLOR_SLOTS = ["paint", "domeTint", "lightColor", "trailColor", "patternColor", "decalColor"] as const;
export type SaucerShapeSlot = (typeof SAUCER_SHAPE_SLOTS)[number];
export type SaucerColorSlot = (typeof SAUCER_COLOR_SLOTS)[number];
/** The 13 slots in byte order: Looks bytes 25 to 37. */
export const SAUCER_SLOTS = [...SAUCER_SHAPE_SLOTS, ...SAUCER_COLOR_SLOTS] as const;

/** What a member's saucer wears: a shape option's id for each shape slot, a color byte (see `look.ts`) for each color. */
export type SaucerLook = Worn<SaucerShapeSlot, SaucerColorSlot>;

const o = (id: string, label: string, old?: string): ShapeOption => ({ id, label, old });

/** Each list starts with #153's options in its order. `old` names the #153 option that stands in for a new one in bytes 1 to 5. */
export const SAUCER_SHAPES: Record<SaucerShapeSlot, readonly ShapeOption[]> = {
  hull: [o("classic", "Classic"), o("flat", "Flat disc"), o("ringed", "Ringed"), o("pod", "Pod"),
    o("bell", "Bell", "classic"), o("stacked", "Stacked", "classic"), o("wedge", "Wedge", "flat"), o("teacup", "Teacup", "pod"), o("jelly", "Jelly", "pod"), o("orb", "Orb", "ringed")],
  dome: [o("bubble", "Bubble"), o("open", "Open top"), o("tall", "Tall", "bubble"), o("faceted", "Faceted", "bubble"), o("fishbowl", "Fishbowl", "bubble"), o("cage", "Cage", "bubble")],
  rim: [o("smooth", "Smooth"), o("ridged", "Ridged"), o("studs", "Studs"), o("scalloped", "Scalloped"), o("double", "Double"), o("spikes", "Spikes")],
  lights: [o("chasers", "Chasers"), o("portholes", "Portholes"), o("strip", "Glow strip"), o("blinkers", "Blinkers"), o("runway", "Runway"), o("none", "None")],
  trail: [o("none", "Nothing"), o("sparkles", "Sparkles"), o("puffs", "Puffs"), o("rainbow", "Rainbow"), o("stars", "Stars"), o("bubbles", "Bubbles"), o("comet", "Comet"), o("notes", "Notes"), o("hearts", "Hearts"), o("bolts", "Bolts")],
  pattern: [o("none", "Nothing"), o("stripe", "Stripe"), o("checks", "Checks"), o("dots", "Dots", "checks"), o("zigzag", "Zigzag", "stripe"), o("waves", "Waves", "stripe"), o("panels", "Panels", "checks")],
  decal: [o("none", "Nothing"), o("flames", "Flames"), o("stars", "Stars"), o("bolt", "Bolt", "flames"), o("heart", "Heart", "flames"), o("planet", "Planet", "stars"), o("eye", "Eye", "stars"), o("moon", "Moon", "stars")],
};

const optionOf = (slot: SaucerShapeSlot, id: string) => SAUCER_SHAPES[slot].find((x) => x.id === id) ?? SAUCER_SHAPES[slot][0];
const isShape = (slot: string): slot is SaucerShapeSlot => (SAUCER_SHAPE_SLOTS as readonly string[]).includes(slot);

/** The color role of a saucer color slot, in `look.ts`'s one registry. */
export const saucerRole = (slot: SaucerColorSlot) => `saucer.${slot}` as const;

export type SaucerPartKey = SaucerShapeSlot;

/** The maker's parts of the saucer, each one lock over its shape and its color. Each part is named for its shape. */
export const SAUCER_PARTS: readonly Part<SaucerPartKey, SaucerShapeSlot, SaucerColorSlot>[] = [
  { key: "hull", label: "Hull", noun: "hull", shapes: ["hull"], color: "paint", colorLabel: "Paint" },
  { key: "dome", label: "Dome", noun: "dome", shapes: ["dome"], color: "domeTint", colorLabel: "Tint" },
  { key: "rim", label: "Rim", noun: "rim", shapes: ["rim"] },
  { key: "lights", label: "Lights", noun: "lights", shapes: ["lights"], color: "lightColor", colorLabel: "Color" },
  { key: "trail", label: "Trail", noun: "trail", shapes: ["trail"], color: "trailColor", colorLabel: "Color" },
  { key: "pattern", label: "Pattern", noun: "pattern", shapes: ["pattern"], color: "patternColor", colorLabel: "Color" },
  { key: "decal", label: "Decal", noun: "decal", shapes: ["decal"], color: "decalColor", colorLabel: "Color" },
];

export const SAUCER_SIDE: Side<SaucerPartKey, SaucerShapeSlot, SaucerColorSlot> = {
  parts: SAUCER_PARTS,
  shapes: SAUCER_SHAPES,
  role: saucerRole,
  nothing: { trail: 0.5, pattern: 0.5, decal: 0.5 },
};

/** A #153 saucer as a look: the same saucer, nothing new worn. Exact. `SaucerLook::from_old` in `mosh-core` does the same. */
export function fromOld(saucer: Saucer): SaucerLook {
  const open = saucer.dome === "open";
  return {
    hull: saucer.hull,
    dome: open ? "open" : "bubble",
    rim: "smooth",
    lights: "chasers",
    trail: "none",
    pattern: saucer.trim === "stripe" || saucer.trim === "checks" ? saucer.trim : "none",
    decal: saucer.trim === "flames" || saucer.trim === "stars" ? saucer.trim : "none",
    paint: CLASSIC + SAUCER.paint.indexOf(saucer.paint),
    domeTint: CLASSIC + (open ? 0 : SAUCER.dome.indexOf(saucer.dome)),
    lightColor: CLASSIC + SAUCER.lights.indexOf(saucer.lights),
    trailColor: CLASSIC,
    patternColor: CLASSIC,
    decalColor: CLASSIC,
  };
}

/**
 * The nearest #153 saucer: what a build before the saucer look draws, and what `saucer` in settings
 * keeps. Each shape #153 has stays, each new one stands in as the old option its entry names, a
 * decal wins over a pattern as the trim, and the paint, dome tint and light color are the nearest
 * #153 ones by OKLab distance. `fromOld` of any #153 saucer comes back exactly.
 */
export function nearestOldSaucer(look: SaucerLook): Saucer {
  const old = (slot: SaucerShapeSlot) => {
    const op = optionOf(slot, look[slot]);
    return op.old ?? op.id;
  };
  const trim = look.decal !== "none" ? old("decal") : look.pattern !== "none" ? old("pattern") : "plain";
  return {
    hull: old("hull") as Saucer["hull"],
    paint: SAUCER.paint[nearestClassic("saucer.paint", look.paint)],
    lights: SAUCER.lights[nearestClassic("saucer.lightColor", look.lightColor)],
    dome: look.dome === "open" ? "open" : (SAUCER.dome[nearestClassic("saucer.domeTint", look.domeTint)] as Saucer["dome"]),
    trim: trim as Saucer["trim"],
  };
}

export function encode(look: SaucerLook): number[] {
  return SAUCER_SLOTS.map((slot) =>
    isShape(slot) ? Math.max(0, SAUCER_SHAPES[slot].findIndex((x) => x.id === look[slot])) : look[slot],
  );
}

/** The most bytes a peer or a file may send. */
export const MAX_SAUCER_BYTES = 64;

/**
 * Bytes parsed over `saucer`'s own look, as `mosh_core::saucer::SaucerLook::parse` does: null when
 * there are more than 64, else each byte that names an option of its slot replaces the base's, and
 * a missing byte, one that names nothing, or one past the 13th changes nothing.
 */
export function parse(bytes: unknown, saucer: Saucer): SaucerLook | null {
  if (!Array.isArray(bytes) || bytes.length > MAX_SAUCER_BYTES) return null;
  const look: Record<string, string | number> = { ...fromOld(saucer) };
  SAUCER_SLOTS.forEach((slot, i) => {
    const b = bytes[i];
    if (isShape(slot)) {
      if (Number.isInteger(b) && b >= 0 && b < SAUCER_SHAPES[slot].length) look[slot] = SAUCER_SHAPES[slot][b].id;
    } else if (validColor(saucerRole(slot), b)) look[slot] = b;
  });
  return look as SaucerLook;
}

/** A member's saucer look from the bytes they sent and their #153 saucer: that saucer as it was when the bytes are refused. */
export const decode = (bytes: unknown, saucer: Saucer): SaucerLook => parse(bytes, saucer) ?? fromOld(saucer);

/** The look with `slot` set to option `id`, as its tile shows it. */
export const tileLook = (look: SaucerLook, slot: SaucerShapeSlot, id: string): SaucerLook => ({ ...look, [slot]: id });

/** A new random saucer, never the one given, that keeps every locked part (see `randomizeSide`). It leaves the trail, the pattern and the decal off about half the time. */
export const randomize = (look: SaucerLook, lockedParts: ReadonlySet<SaucerPartKey>, rand: () => number): SaucerLook =>
  randomizeSide(SAUCER_SIDE, look, lockedParts, rand);

/** The saucer in words, for screen readers: "Cobalt classic saucer, rainbow lights, clear bubble dome, stripe". */
export function describeSaucer(look: SaucerLook): string {
  const say = (slot: SaucerShapeSlot) => optionOf(slot, look[slot]).label.toLowerCase();
  const name = (slot: SaucerColorSlot) => color(saucerRole(slot), look[slot]).name.toLowerCase();
  const parts = [`${color(saucerRole("paint"), look.paint).name} ${say("hull")} saucer`];
  parts.push(look.dome === "open" ? "open top" : `${name("domeTint")} ${say("dome")} dome`);
  if (look.rim !== "smooth") parts.push(`${say("rim")} rim`);
  if (look.lights !== "none") parts.push(`${name("lightColor")} ${say("lights")}`);
  if (look.trail !== "none") parts.push(`${say("trail")} trail`);
  if (look.pattern !== "none") parts.push(say("pattern"));
  if (look.decal !== "none") parts.push(`${say("decal")} decal`);
  return parts.join(", ");
}

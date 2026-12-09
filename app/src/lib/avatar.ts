// 0.4.0's alien: eight named choices, as `mosh_core::avatar::Avatar` serializes them. Settings keep
// it beside the look as the nearest alien an older build can draw, and a member's look starts from
// it (`look.ts`). This module has no Svelte or Tauri imports, so `node --test` runs `avatar.test.ts`.

/** Every option of each feature, in the order `mosh-core` numbers them on the wire. */
export const OPTIONS = {
  head: ["round", "egg", "bean", "bulb", "blob", "square"],
  eyes: ["one", "two", "three", "four"],
  look: ["dot", "googly", "sleepy", "starry", "spiral"],
  mouth: ["smile", "grin", "ooh", "fangs", "tongue", "zigzag"],
  top: ["bare", "antennae", "antenna", "pointyEars", "roundEars", "fins"],
  extra: ["plain", "spots", "freckles", "horn", "blush"],
  skin: ["lime", "mint", "aqua", "sky", "periwinkle", "lilac", "orchid", "bubblegum", "coral", "tangerine", "lemon", "silver"],
  backdrop: ["night", "nebula", "deep", "forest", "plum", "cream", "dawn", "rose", "ice", "sand"],
} as const;

type Feature = keyof typeof OPTIONS;
export type Avatar = { [F in Feature]: (typeof OPTIONS)[F][number] };

/** `Avatar::default()`: the alien of a member that chose none, such as the `mosh` CLI. */
export const DEFAULT_AVATAR: Avatar = {
  head: "round",
  eyes: "two",
  look: "googly",
  mouth: "smile",
  top: "antennae",
  extra: "plain",
  skin: "lime",
  backdrop: "night",
};

/** What the alien is doing: `idle` blinks now and then, `cheer` hops, `dance` sways, `bob` nods
 * gently along, as an alien does when the room has won it over. */
export type Mood = "idle" | "cheer" | "dance" | "bob";

const FEATURES = Object.keys(OPTIONS) as Feature[];

/** The alien with every option the app does not know, or that is missing, put back to the default. */
export function safe(avatar: unknown): Avatar {
  const given = (avatar && typeof avatar === "object" ? avatar : {}) as Record<string, unknown>;
  const out = { ...DEFAULT_AVATAR } as Record<Feature, string>;
  for (const f of FEATURES) {
    const v = given[f];
    if (typeof v === "string" && (OPTIONS[f] as readonly string[]).includes(v)) out[f] = v;
  }
  return out as Avatar;
}

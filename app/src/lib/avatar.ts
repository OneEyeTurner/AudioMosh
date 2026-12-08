// A member's alien: eight named choices, as `mosh_core::avatar::Avatar` serializes them. The room
// sends only these choices, never an image, and the app draws the alien from them. This module
// has no Svelte or Tauri imports, so `node --test` runs `avatar.test.ts`.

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

export type Feature = keyof typeof OPTIONS;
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

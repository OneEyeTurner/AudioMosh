// The categories Settings shows, in order, and the rules for moving between them. Pure: no Svelte
// and no DOM, so the tests run under node.

export const CATEGORIES = ["profile", "audio", "rooms", "library", "appearance", "discord", "about"] as const;
export type Category = (typeof CATEGORIES)[number];

export const LABEL: Record<Category, string> = {
  profile: "Profile",
  audio: "Audio",
  rooms: "Rooms",
  library: "Library",
  appearance: "Appearance",
  discord: "Discord",
  about: "About",
};

/** The categories to list. Discord has nothing to show on some machines, and then it is not listed. */
export function shown(discord: boolean): Category[] {
  return CATEGORIES.filter((c) => discord || c !== "discord");
}

/** The category an arrow key or Home or End moves to from `at`, or null for any other key. */
export function moveTo(list: readonly Category[], at: Category, key: string): Category | null {
  if (list.length === 0) return null;
  const i = Math.max(0, list.indexOf(at));
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return list[(i + 1) % list.length];
    case "ArrowUp":
    case "ArrowLeft":
      return list[(i - 1 + list.length) % list.length];
    case "Home":
      return list[0];
    case "End":
      return list[list.length - 1];
    default:
      return null;
  }
}

/** Places that open Settings at a spot: the category, the control to focus, and the control that
 *  takes the focus back on close. Controls are data-testids. */
export const ENTRY = {
  alien: { category: "profile", focus: "avatar-randomize", opener: "lobby-alien" },
  library: { category: "library", focus: "library-keep", opener: "library-button" },
} as const;
export type Entry = keyof typeof ENTRY;

/** The category Settings opens on: the entry's, else the one the user last had, else the first. */
export function opening(entry: Entry | null, last: Category, list: readonly Category[]): Category {
  if (entry) return ENTRY[entry].category;
  return list.includes(last) ? last : list[0];
}

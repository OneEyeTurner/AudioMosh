// The categories Settings shows, in order, and the rules for moving between them. Pure: no Svelte
// and no DOM, so the tests run under node.

export const CATEGORIES = ["profile", "audio", "network", "rooms", "library", "appearance", "discord", "about"] as const;
export type Category = (typeof CATEGORIES)[number];

export const LABEL: Record<Category, string> = {
  profile: "Profile",
  audio: "Audio",
  network: "Network",
  rooms: "Rooms",
  library: "Library",
  appearance: "Appearance",
  discord: "Discord",
  about: "About",
};

/** The category an arrow key or Home or End moves to from `at`, or null for any other key. */
export function moveTo(at: Category, key: string): Category | null {
  const list = CATEGORIES;
  const i = list.indexOf(at);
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
  silencing: { category: "about", focus: "silencing-test", opener: "settings-button" },
} as const;
export type Entry = keyof typeof ENTRY;

/** The category Settings opens on: the entry's, else the one the user last had. */
export function opening(entry: Entry | null, last: Category): Category {
  return entry ? ENTRY[entry].category : last;
}

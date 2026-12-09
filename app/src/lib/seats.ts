// The Multi stage as pure rules: how the seats are laid out for the card's width, and the words the
// seats carry. `StageCard.svelte` and `SeatTile.svelte` only draw what these say, so
// `seats.test.ts` runs with `node --test`.

/** `MAX_STAGE` in `mosh-core`: the most seats on stage. */
export const MAX_STAGE = 4;
/** The card's width below which the tiles stack and Your level takes its own row. */
export const NARROW_PX = 520;
/** From this width three or four tiles stand in one row. */
export const WIDE_PX = 860;

export interface SeatLayout {
  /** One seat keeps the stage card's own layout, a cover beside the title. */
  hero: boolean;
  /** Tiles per row. */
  columns: number;
  /** The cover's side in pixels. */
  cover: number;
}

/** The seats' layout for `count` seats on a card `width` pixels wide. One seat keeps today's
 * card. Two seats stand in two columns. Three or four stand in one row on a wide card, else in two
 * columns. A narrow card stacks them. */
export function seatLayout(count: number, width: number): SeatLayout {
  if (count <= 1) return { hero: true, columns: 1, cover: width < NARROW_PX ? 76 : 112 };
  const cover = count > 2 ? 60 : 84;
  if (width < NARROW_PX) return { hero: false, columns: 1, cover };
  if (count === 2) return { hero: false, columns: 2, cover };
  return { hero: false, columns: width >= WIDE_PX ? count : 2, cover };
}

/** Your level sits beside the heading, or on its own row when the card is narrow. */
export const levelOnOwnRow = (width: number) => width < NARROW_PX;

/** The chip beside the heading: "Multi · 2 of 4". */
export const stageChip = (taken: number) => `Multi · ${taken} of ${MAX_STAGE}`;

/** "3 free seats", "1 free seat", or null when none is free. */
export function freeSeatsText(taken: number): string | null {
  const free = MAX_STAGE - taken;
  if (free <= 0) return null;
  return free === 1 ? "1 free seat" : `${free} free seats`;
}

/** Who hears a seat's level. On your own live share it sets what the others hear. */
export const seatLevelNote = (ownLive: boolean) => (ownLive ? "everyone else hears this" : "everyone hears this");

/** The tooltip of a seat level the viewer may not set. The name is a peer's: the caller isolates it. */
export const seatLevelWhy = (name: string) => `${name} or the host sets this level`;

/** The note under a seat level the host set. */
export const setByText = (name: string) => `Set by ${name}`;

/** A seat level or Your level as the slider shows it. */
export const percent = (n: number) => `${n}%`;

/** The empty stage's second line in Multi. */
export const EMPTY_MULTI = `Multi: up to ${MAX_STAGE} play at once. Join with your audio.`;

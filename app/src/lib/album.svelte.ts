// The palette of the song on stage, and the one place that reads its cover. `StageCard` points it
// at the art; `App.svelte` turns the palette into the root's tokens (see `theme.ts`).

import { paletteOf, type Palette } from "./theme";

/** The cover is drawn this many pixels square: plenty for two hues. */
const SAMPLE = 32;

let current = $state<Palette | null>(null);
// Each `follow` takes a number, and only the newest one's result is kept.
let latest = 0;
let followed: string | null = null;

export const album = {
  /** The cover's palette, or null with no cover, a cover too gray to lend one, or one that failed
   * to load or to read. */
  get palette(): Palette | null {
    return current;
  },
  /** Reads `src`, the cover as a `data:` URL, or none. A newer call drops an older pending one. The
   * old palette stays until the new one is read, so a song change fades from color to color. */
  follow(src: string | null): void {
    if (src === followed) return;
    followed = src;
    const mine = ++latest;
    if (!src) {
      current = null;
      return;
    }
    const done = (p: Palette | null) => {
      if (mine === latest) current = p;
    };
    const img = new Image();
    img.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = SAMPLE;
      const ctx = canvas.getContext("2d", { willReadFrequently: true });
      // A tainted canvas throws from `getImageData`, and `paletteOf` turns that into no palette.
      done(ctx ? (ctx.drawImage(img, 0, 0, SAMPLE, SAMPLE), paletteOf(() => ctx.getImageData(0, 0, SAMPLE, SAMPLE).data)) : null);
    };
    img.onerror = () => done(null);
    img.src = src;
  },
};

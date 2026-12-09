// What the song on stage's cover lends, and the one place that reads it. `StageCard` points it at
// the art; `App.svelte` turns it into the room's look (see `theme.ts`).

import { artFrom, type Art } from "./theme";

/** The cover is drawn this many pixels square: plenty for four swatches and two hues. */
const SAMPLE = 32;

let current = $state<Art | null>(null);
// Each `follow` takes a number, and only the newest one's result is kept.
let latest = 0;
let followed: string | null = null;

export const album = {
  /** What the cover lends, or null with no cover, or one that failed to load or to read. A gray
   * cover still lends swatches, and only its `palette` is null. */
  get art(): Art | null {
    return current;
  },
  /** Reads `src`, the cover as a `data:` URL, or none. A newer call drops an older pending one. The
   * old art stays until the new one is read, so a song change fades from ground to ground. */
  follow(src: string | null): void {
    if (src === followed) return;
    followed = src;
    const mine = ++latest;
    if (!src) {
      current = null;
      return;
    }
    const done = (a: Art | null) => {
      if (mine === latest) current = a;
    };
    const img = new Image();
    img.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = SAMPLE;
      const ctx = canvas.getContext("2d", { willReadFrequently: true });
      // A tainted canvas throws from `getImageData`, and `artFrom` turns that into no art.
      done(ctx ? (ctx.drawImage(img, 0, 0, SAMPLE, SAMPLE), artFrom(() => ctx.getImageData(0, 0, SAMPLE, SAMPLE).data)) : null);
    };
    img.onerror = () => done(null);
    img.src = src;
  },
};

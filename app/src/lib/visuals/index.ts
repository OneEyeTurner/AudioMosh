// The painter of each visual: one closure of state apiece, composed from its parts.

import { PARTS } from "../visuals.ts";
import type { Part, Visual } from "../visuals.ts";
import { aurora } from "./aurora.ts";
import { halo } from "./halo.ts";
import { moons } from "./moons.ts";
import { compose } from "./paint.ts";
import type { Painter } from "./paint.ts";
import { ribbons } from "./ribbons.ts";
import { river } from "./river.ts";
import { sparks } from "./sparks.ts";

const PART: Record<Part, () => Painter> = { ribbons, halo, moons, sparks, aurora, river };

/** A new painter for `visual`, with no state yet. */
export function painterFor(visual: Visual): Painter {
  return compose(PARTS[visual].map((p) => PART[p]()));
}

// One hash for everything that must come out the same on every screen: the showpiece schedule, the
// swarm pattern, who dances and who rushes whom. `makeRoll(seed)` turns the seed and any parts into
// a number from 0 to 1. The same seed and parts give the same number in every app, and nothing
// else is read: no clock, no random draw. This module has no Svelte or Tauri imports, so
// `node --test` runs `roll.test.ts`.

/** A number in [0, 1) from the parts it is given. */
export type Roll = (...parts: readonly (string | number)[]) => number;

/** FNV-1a over the code points of `seed|part|part...`, then a murmur3 finalizer so near parts do
 * not give near numbers. */
export function makeRoll(seed: string): Roll {
  return (...parts) => {
    let h = 0x811c9dc5;
    for (const ch of [seed, ...parts].join("|")) h = Math.imul(h ^ ch.codePointAt(0)!, 0x01000193);
    h ^= h >>> 16;
    h = Math.imul(h, 0x85ebca6b);
    h ^= h >>> 13;
    h = Math.imul(h, 0xc2b2ae35);
    h ^= h >>> 16;
    return (h >>> 0) / 2 ** 32;
  };
}

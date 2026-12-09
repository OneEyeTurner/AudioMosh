// Journey T's guests' saucers: 14 full saucer looks, each different, that between them wear every
// hull, dome, rim, light style, trail, pattern and decal, and the largest shapes (teacup, jelly,
// orb, stacked, ringed (dj, who wears a mark on stage, flies a jelly with the cage dome, spikes, a pattern, a decal and a bolts trail); spikes and double rims; the tall and cage domes; the long trails rainbow,
// comet and bolts). Each guest also gets its nearest #153 saucer, worked out here by the app's own
// `nearestOldSaucer`, since a build before the saucer look draws that and `mosh join` sends it in
// bytes 1 to 5 beside the look. Run with node, which strips the types of the app's `.ts` modules as
// `npm --prefix app test` does.
//   node saucer-looks.mjs lines   one `name look saucer` line per guest, for `mosh join`
//   node saucer-looks.mjs json    {name: {look: [13 bytes], saucer: "hull,paint,lights,dome,trim"}}, for the page script
//   node saucer-looks.mjs nearest <13 bytes>   the nearest #153 saucer of one look, `hull,paint,lights,dome,trim`
// It exits 1, and says why, when a look is not valid, two are the same, or an option goes unworn.
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const lib = resolve(dirname(fileURLToPath(import.meta.url)), "../../../../app/src/lib");
const saucer = await import(`${lib}/saucer.ts`);
const { SAUCER_SHAPES, SAUCER_SHAPE_SLOTS, parse, nearestOldSaucer, encode } = saucer;

// hull dome rim lights trail pattern decal, then the paint, dome tint, light color, trail color,
// pattern color and decal color bytes: a hue and a tone (0 to 191), a grey (192 to 199) or a classic (200 on).
const GUESTS = {
  dj: [8, 5, 5, 2, 9, 2, 1, 90, 203, 202, 30, 130, 25],
  bo: [1, 1, 2, 1, 2, 2, 2, 203, 200, 201, 52, 200, 99],
  cy: [2, 2, 3, 2, 3, 3, 3, 204, 202, 202, 200, 134, 17],
  di: [3, 3, 4, 3, 4, 4, 4, 205, 203, 203, 77, 40, 200],
  ed: [4, 4, 5, 4, 5, 5, 5, 207, 204, 204, 109, 88, 150],
  fe: [5, 5, 0, 5, 6, 6, 6, 208, 201, 205, 21, 200, 63],
  gu: [6, 0, 1, 0, 7, 0, 7, 209, 200, 200, 164, 200, 120],
  hu: [7, 2, 4, 1, 8, 1, 0, 45, 202, 201, 188, 70, 200],
  io: [0, 0, 1, 0, 1, 1, 1, 200, 200, 200, 200, 200, 200],
  ju: [9, 3, 2, 3, 6, 4, 2, 160, 204, 203, 100, 14, 180],
  ko: [5, 2, 5, 4, 3, 3, 5, 120, 201, 204, 200, 56, 91],
  lu: [7, 5, 4, 0, 9, 5, 6, 28, 200, 205, 140, 195, 8],
  mo: [8, 2, 3, 5, 3, 6, 3, 190, 202, 200, 66, 200, 105],
  rex: [9, 4, 1, 2, 0, 0, 4, 75, 203, 201, 200, 150, 37],
};

const near = (look) => { const n = nearestOldSaucer(look); return [n.hull, n.paint, n.lights, n.dome, n.trim].join(","); };
const plain = { hull: "classic", paint: "silver", lights: "lemon", dome: "clear", trim: "plain" };

if (process.argv[2] === "nearest") {
  const bytes = (process.argv[3] ?? "").split(",").map(Number);
  const look = bytes.length === 13 ? parse(bytes, plain) : null;
  if (!look || encode(look).join() !== bytes.join()) { console.error("expected 13 bytes, each naming an option"); process.exit(1); }
  console.log(near(look));
  process.exit(0);
}

const problems = [];
const rows = Object.entries(GUESTS).map(([name, bytes]) => {
  // A byte that names no option falls back to the base's, so a valid look comes back the same over two different bases.
  const over = (hull) => encode(parse(bytes, { hull, paint: "gold", lights: "pink", dome: "amber", trim: "stars" }));
  if (bytes.length !== 13 || over("classic").join() !== bytes.join() || over("pod").join() !== bytes.join()) problems.push(`${name}: not every byte names an option`);
  return { name, bytes, saucer: near(parse(bytes, plain)) };
});

const all = new Set(rows.map((r) => r.bytes.join()));
if (all.size !== rows.length) problems.push("two guests wear the same look");
SAUCER_SHAPE_SLOTS.forEach((slot, i) => {
  const worn = new Set(rows.map((r) => r.bytes[i]));
  SAUCER_SHAPES[slot].forEach((op, n) => { if (!worn.has(n)) problems.push(`no guest wears ${slot} ${op.id}`); });
});

if (problems.length) { console.error(problems.join("\n")); process.exit(1); }
const mode = process.argv[2] ?? "lines";
if (mode === "json") console.log(JSON.stringify(Object.fromEntries(rows.map((r) => [r.name, { look: r.bytes, saucer: r.saucer }]))));
else for (const r of rows) console.log(`${r.name} ${r.bytes.join(",")} ${r.saucer}`);

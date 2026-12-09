# More alien and saucer options

Status: design, waiting for the owner's sign-off. The build follows in the same PR.

The owner asked: "Start a separate session to add more saucer options, more alien options, more colors/a color picker solution." Then: "let me save up to 3 versions to quick select from."

Open `index.html` in a browser. It is one hand-written file with no outside requests. The bar at the top switches the color picker (A, B or C), the theme, reduced motion and the room size (8, 12 or 16). The page shows the maker in Settings, Profile, with every part, three saved looks and per-part locks. Beside it is a room of aliens in #153's saucers. Under both are the counts, what travels, the readability checks and 40 random aliens at 24 px. Query parameters `theme`, `motion`, `variant`, `size`, `side` and `part` open it in a given state.

The aliens use `avatar.ts`'s options and `Avatar.svelte`'s shapes, copied in. The saucers use #153's `saucer.ts` and its review page's drawing. Each list of options starts with the old ones in their wire order, so a 0.4.0 alien and a #153 saucer draw exactly as before.

## Parts

| Alien part | 0.4.0 | Proposed | Saucer part | #153 | Proposed |
|---|---|---|---|---|---|
| Head | 6 | 14 | Hull | 4 | 10 |
| Eyes, how many | 4 | 6 | Paint | 10 | 210 |
| Eye style | 5 | 12 | Dome | 5 tints and open | 6 shapes × 205 tints |
| Eye color | none | 201 | Rim | none | 6 |
| Mouth | 6 | 14 | Lights | 6 colors | 6 styles × 206 colors |
| On top | 6 | 14, × 201 colors | Trail | none | 10, × 201 colors |
| Face | 5 | 10 | Pattern | 5 trims | 7, × 201 colors |
| Pattern | none | 8, × 201 colors | Decal | in the trims | 8, × 201 colors |
| Hat | none | 12, × 201 colors | | | |
| Glasses | none | 9, × 201 frame colors | | | |
| Neck | none | 6, × 201 colors | | | |
| Skin | 12 | 212 | | | |
| Background | 10 | 210, × 5 styles | | | |
| All aliens | 2.6 million | about 10^29 | All saucers | 7,200 | about 10^19 |

The new options, by part:

- Heads: pear, heart, capsule, pill, gem, cloud, ghost, drop.
- Eyes: five in a row, and one big with one small. Styles: hearts, cat, sparkly, happy, knocked out, robot, lashes. The eye color fills the iris, the star, the heart, the cat's eye or the robot's light. Beady, dizzy, happy and knocked out have no iris and ignore it.
- Mouths: cat, buck teeth, smirk, laugh, pout, tusks, whistle, beak.
- On top: horns, springs, sprout, eye stalks, tuft, spikes, long ears, tentacles. Its color fills antenna tips, ears, horns, leaves and hair. "Same as skin" keeps today's look.
- Face: whiskers, button nose, snout, gem, plaster.
- Pattern, clipped to the head: stripes, tiger, belly, two-tone, polka dots, stars, scales. Its classic color is a shade of the skin.
- Hats: beanie, cap, top hat, party hat, crown, headphones, bow, flower, halo, propeller, wizard hat. A hat sits on each head's crown.
- Glasses: round, shades, star, heart, goggles, monocle, visor, 3D. They follow the eyes, so they fit one eye or five.
- Neck: scarf, bow tie, bandana, beads, bell collar.
- Background styles: stars, rays, rings, bubbles. They draw from 32 px up. At 24 px the disc is plain, so the face reads.
- Hulls: bell, stacked, wedge, teacup, jelly, orb.
- Domes: tall, faceted, fishbowl and cage join #153's bubble and open top. #153's five tints become the dome's classic colors.
- Rims: ridged, studs, scalloped, double, spikes.
- Lights: portholes, glow strip, blinkers, runway and none join #153's chasers. #153's six light colors, rainbow included, become the classic colors.
- Trails, drawn behind the saucer on the side it flies from: sparkles, puffs, rainbow, stars, bubbles, comet, notes, hearts, bolts. "Same as lights" is the classic color.
- Patterns: dots, zigzag, waves and panels join #153's stripe and checks. Decals: bolt, heart, planet, eye and moon join #153's flames and stars.

## Colors

One byte names every color, for every part that takes one:

| Byte | Meaning |
|---|---|
| 0 to 191 | hue × 8 + tone: 24 hues 15° apart in OKLCH, 8 tones on the part's ladder |
| 192 to 199 | a grey, 8 tones on the part's ladder |
| 200 to 231 | the part's classic list: the 0.4.0 palette for skin and background, #153's for the saucer, or a word such as "natural" or "same as skin" |
| 232 to 255 | unknown: draws the part's default, so a later build can add colors |

A ladder fixes what a tone means for one kind of part. Every byte is readable by construction, so the picker cannot offer an unreadable color and a peer cannot send one.

- The body ladder is for skin, paint and everything worn. Its 8 tones run from deep to mist. Each tone is clamped to a relative luminance of 0.30 or more. Ink features then reach 4.5:1 on it, and it stands out on every dark background.
- The sky ladder is for the background disc. It has 4 dark tones, clamped to a luminance of 0.06 or less, so every skin reaches 3:1 on them. It has 4 light tones of 0.14 or more, so the ink outline reaches 3:1. Nothing falls in between, where neither the skin nor the outline would stand out.
- A name tag takes the member's skin hue. Its lightness moves until it reaches 3:1 on the room's background, in the dark theme and in the light one.

The page checks every byte when it loads. Ink on every skin, paint and worn color: 5.83:1 at least, over 2,632 color bytes of all the parts. Every skin on every background, 44,520 pairs: 3.04:1 at least, through the skin or the outline. Name tags: 6.49:1 at least on the dark room, 3.00:1 on the light one. In the build these checks become a unit test of `avatar.ts`, like today's palette test.

The color math is OKLCH to sRGB with chroma cut to fit the gamut. It runs in TypeScript, so every screen draws the same hex from the same byte.

### The picker

The page offers three pickers behind the switch. Each shows the part's classic colors first, then the greys, and the badges that report each contrast rule for the color in use.

- A, Wheel: a ring of 24 hues around the color, and a column of 8 tones. The ring is an ARIA slider, and the tones are a radio group.
- B, Sliders: a hue slider and a tone slider, each track painted with the colors it reaches. Both are native range inputs.
- C, Chart: all 192 colors in one grid of 24 hues by 8 tones, as one radio group.

## Randomize and locks

Randomize changes the alien or the saucer, whichever tab is open, and never draws the same one twice. Each part has "Keep on Randomize", which keeps its shape and its color. A kept part shows a lock on its tab. "Unlock all" clears them. Randomize leaves a worn part off about half the time, so a random alien is not always dressed head to toe.

## Saved looks

Three slots sit under the preview. A slot holds the whole look, the alien and the saucer. Clicking a filled slot wears it. Its name is "Wear saved look 2, Party night". An empty slot saves the look in use. A slot's ⋯ menu has "Save what I'm wearing here…", which asks before it replaces the slot, "Rename…" (24 characters) and "Delete…". Escape closes the menu and gives focus back to its button. The slot that matches the look in use says "Wearing".

In the room, your own row has a Looks button that opens the three slots, so a member can change looks without opening Settings.

The slots live in settings on this computer only. Nothing about them goes on the wire. Only the look in use travels.

## Wire

#144 makes `audiomosh/21` the protocol, and a new build still speaks `audiomosh/20` to a 0.4.0 friend. The owner chose one shared `/21`-only message for everything a member wears, and #157 adds it first: `GuestMsg::Looks` and `HostMsg::Looks`, a byte string that the host relays unread. Byte 0 is #157's stage mark, and bytes 1 to 5 are #153's saucer. This proposal adds no message of its own.

- `Hello`, `SetAvatar` and `RoomState` keep the 8-byte `Avatar` unchanged. A new build sends the nearest old alien there. A 0.4.0 friend sees that alien. It is valid 0.4.0, because every new option names the old option that stands in for it, and a new color maps to the nearest classic by OKLab distance.
- Bytes 6 to 37 of `Looks` are this proposal's `Look`, 32 bytes: the alien's 11 shapes and 8 colors, then the saucer's 7 shapes and 6 colors. Bytes 1 to 5 keep the nearest #153 saucer, the same way `Avatar` keeps the nearest old alien, so a build with #153's saucer and without this look still flies a valid saucer. For a 0.4.0 alien they are #153's exact saucer.
- So `Looks` is 38 bytes, and #157 plans a cap of 32. The cap has to be 64 before `Looks` first ships in a release: once a build that refuses a `Looks` past 32 bytes ships, a longer one fails that build's frame, so the cap could then grow only with a protocol bump. A reader also has to ignore bytes past the ones it knows, not refuse them.
- `Look` is parsed at the boundary, unlike `Avatar`. A byte past a part's options draws that part's default. So does a byte that is missing. Bytes past the known slots are ignored. A later build can then add parts and options without a protocol bump.
- A member whose `Looks` stops before byte 6 draws `Look::from_old(avatar)`, and flies the saucer in bytes 1 to 5 when they came. That covers a 0.4.0 friend, a build without this look, and the `mosh` CLI. For a 0.4.0 friend it is exact: the same alien, nothing new worn, and #153's saucer for that alien.

## Settings

- `avatar` keeps the nearest old alien, so 0.4.0 reads a valid alien after a downgrade.
- A new field `look` holds the look, as option names and colors such as `"lime"`, `"h13t2"` or `"grey3"`. Unlike `avatar`, `look` ignores a key it does not know, and an unknown value takes that part's default, so later builds can add parts.
- A file without `look`, every 0.4.0 file, loads `Look::from_old(avatar)` and draws the same alien as before. If `avatar` no longer matches `look`'s nearest old alien, an older build changed it, and `avatar` wins.
- A new field `savedLooks` holds up to 3 entries of a name of at most 24 characters and a look.
- #153's `saucer` field becomes `look.saucer` before either ships in a release. No enum 0.4.0 reads gains a variant. The fixtures are written again with `MOSH_WRITE_FIXTURES=1`, and `downgrade/check.sh` must pass.

## What the build touches

- `crates/mosh-core/src/avatar.rs`: `Look`, its lenient parse, `from_old` and `nearest_old`, with tests.
- `crates/mosh-core/src/looks.rs` (#157's): bytes 6 to 37 as `Look`, and bytes 1 to 5 written from `Look`.
- `app/src-tauri/src/settings.rs` and its fixture: `look` and `savedLooks`.
- `app/src/lib/avatar.ts` with the parts, the ladders and the color byte, `colors.test.ts` with the readability checks, `Avatar.svelte`, `AvatarMaker.svelte`, #153's `saucer.ts`, `Saucer.svelte` and `SaucerMaker.svelte`.
- `ARCHITECTURE.md` (Avatars, Settings, Persisted files) and the verify skill's journeys and shots.
- It builds on #144 for `audiomosh/21`, #157 for `Looks` and #153 for the saucer. The build stacks on whichever of #153 and #157 is still open when it starts.

## Pictures

`media/` holds the pictures in the PR, taken from this page with Playwright at twice the pixel density and reduced motion. From this folder:

- `node tools/shots.cjs <dir>` takes the stills, and `python3 tools/compose.py <dir> media` makes the pictures from them.
- `node tools/check.cjs` drives the page: the three pickers by keyboard, locks over six Randomizes, every saved-look action and its focus, the room's Looks button, the tabs' arrow keys and reduced motion. It fails on a page error or an outside request.

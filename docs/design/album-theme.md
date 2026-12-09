# Room look: the colors of the album art

Status: built. On 2026-12-09 the owner picked A, Drift, with Open surfaces from the prototype in #152's first commits: "I like Drift. I like open with no panels." The music reaction waits for #150's stage levels store (see What follows).

## The problem

0.4.0 took the accent from the cover on stage and laid a faint haze of two mood colors behind the room. Everything else stayed navy cards with borders. The owner asked that the whole room take its look from the album art and move gently with the music, so it feels clean and calm. Their references were a blurred gradient that drifts and slow ribbons of sine lines: "These are very clean, look nice and move a bit in the background."

## What the user sees

- Behind the whole window, four soft fields of the cover's colors drift slowly over its heaviest color. Each field starts where its color sits on the cover. One loop of a field takes 47 s to 101 s, so the motion is felt more than seen.
- A new song's colors fade in over 2 s.
- The room has no panels and no borders. Headings, lists and controls sit on the color. A faint row marks only the things that need one: your live share, each source and the current song in the queue. Buttons, fields and switches are soft pills with no outline.
- Dialogs, menus and toasts stay solid sheets, tinted from the same colors.
- With no cover, a cover with no color, or Album art off, the window shows the default ground: the app's navy (pale gray in the light theme) with dim violet and teal fields. The lobby shows it too.
- Reduced motion shows one still frame and fades nothing. A hidden or minimized window paints nothing.
- The lobby is a top bar (the wordmark, then the library and settings buttons) over the form, centered with no card, and the version small at the bottom, as in #148's Settings prototype.

## Options the owner saw

Each was built over the same room in one prototype, on seven made-up covers, both themes and both motion settings.

| Look | What moves | Cost, % of one core (headless Chromium) |
|---|---|---|
| 0.4.0's haze | Two mood colors, 1 step a second | 7.9 |
| **A, Drift (picked)** | Four fields of the cover's colors, 12 updates a second | 15.3 |
| B, Drift and lines | A, plus three ribbons of thin lines across the lower half | 22.6 |
| C, Cover wash | The cover itself, blurred and scaled up, drifting | 16.5 |

| Surfaces | What a region looks like |
|---|---|
| **Open (picked)** | No background and no border. Text sits on the color. |
| Glass | A faint white panel with a hairline edge. |

The cost of the build in the real app is under Cost.

## How it works

`album.svelte.ts` reads the cover, `theme.ts` turns what it read into colors, `App.svelte` writes them to the root, and `Backdrop.svelte` paints the ground. Each piece of state has one owner, and the contrast tests see the exact ground that is painted.

### Reading the cover

`StageCard` points `album.follow` at the song's art. `album.svelte.ts` draws it to a 32 × 32 canvas and calls `artFrom`, which reads the pixels once per cover. A tainted canvas, a cover that fails to load, or one with no opaque pixel gives no art. A newer cover drops an older pending read, and the old art stays until the new one is read.

`artOf` returns an `Art`: up to four swatches from k-means on the pixels (k = 4), each with its weight and its place on the cover, and the palette 0.4.0 used for the accent's hue (null for a gray or dark cover). A theme switch reuses the same `Art`.

### The ground

`look(art, theme, accent)` returns a `Look`: the `Ground` the backdrop paints, the tokens the root takes, and two corner colors.

- **Band.** Each swatch is tone-mapped in OKLCH, keeping its hue, into the theme's luminance band: 0.006 to 0.06 in the dark theme, 0.62 to 0.86 in the light one. Chroma is capped at 0.11 (dark) or 0.05 (light) and cut to the sRGB gamut. A color's place in the band is half its own lightness and half its rank among the swatches, so a cover of near-equal colors still gets depth. Dark yellows turn toward amber, since a dark yellow reads as olive.
- **Placement.** The base is the heaviest swatch. The four fields sit on four anchors near the window's corners, each swatch on the anchor nearest where it sits on the cover. A field's size is 0.5 + √weight and its alpha min(1, 0.45 + 1.4 × weight). A cover with fewer swatches repeats the heaviest.
- **Default ground.** No art gives four fixed colors: navy, deep blue, teal and violet, put through the same band.

### Readability: corners and settling

The room draws translucent layers over the ground: a row, a control on a row, the grain. Any blend of the ground's colors and those layers stays, channel by channel, between two corners: `lo`, the darkest channel of every ground color and solid sheet, darkened by the dark layers, and `hi`, the lightest, lightened by the light layers. Layers stack as 1 − Π(1 − a). A text color with the needed ratio against both corners has it everywhere on the window.

`theme.ts` holds the layers' alphas in one table, and a test checks that `app.css` uses the same:

| Layer | Dark theme | Light theme |
|---|---|---|
| `--row` | white 0.07 | white 0.42 |
| `--control-hover`, a control on a row | white 0.14 | white 0.75 |
| grain | 0.025 both ways | 0.025 both ways |
| `--field`, an input | black 0.2 | white 0.5 |

Each text token keeps its hue and saturation and moves its lightness 1% at a time until it passes against both corners: `--text` 7:1, `--muted`, `--accent-text`, `--green-text`, `--red-text` and `--amber-text` 4.5:1, `--accent` and `--focus` 3:1, and white on `--accent-strong` and `--accent-deep` 4.5:1. If `--text` cannot reach 7:1, the band narrows away from the text and the ground is mapped again. The far end of the band always passes, so this ends.

With Album art on, the accent takes the cover's hue, or violet's when the cover has none. With a named accent, `app.css`'s `[data-accent]` tokens apply, and the tests check each one on the default ground.

### Painting

`Backdrop.svelte` is one fixed element behind the whole window. It paints four radial gradients over the base into a canvas about 64 × 40, and the window stretches it, so the browser blurs it for free. A loop throttled to 12 updates a second moves the fields along slow Lissajous paths (`drift.ts`). A field moves at most about 1.2 px per update on a 1280 px window. A new ground fades in over 2 s over the old one. A grain tile at 2.5% sits over the canvas to break up banding.

The loop stops while the page is hidden. Under reduced motion it draws one still frame at t = 0 and runs no loop, and a new ground replaces the old at once. `data-drift` on the element says `running`, `still` or `paused`.

`body` keeps `--bg`, the base color, so the first paint and an engine that fails to draw the canvas show the ground's base.

### Tokens for the rest of the app

`App.svelte`'s appearance effect is the only writer of the root's custom properties. Other pieces read these:

| Token | What it is |
|---|---|
| `--ground-base`, `--ground-1` to `--ground-4` | The base and the four field colors, in the theme's band |
| `--mood-1`, `--mood-2` | Two vivid colors from the cover, for bars and visuals. Registered `<color>` properties with a 2 s transition |
| `--accent`, `--accent-strong`, `--accent-deep`, `--accent-text`, `--focus` | The accent, settled against the corners |
| `--bg`, `--surface`, `--surface-2`, `--border` | The base, and the solid sheets for dialogs, menus and toasts |
| `--text`, `--muted`, `--green-text`, `--red-text`, `--amber-text` | Text, settled against the corners |
| `--row`, `--control`, `--control-hover`, `--field`, `--hairline`, `--bar`, `--art-shadow` | The Open surfaces, fixed per theme in `app.css` |

`.pane` is a region of the page with no background or border. `.card` stays the solid sheet. New pieces of the room take `.pane`, `--row` and the shared controls, and get the look without styles of their own.

`data-mood="album"` is on the root while a cover with color drives the look.

## Cost

Measured in the real app (WebKitGTK, debug build) under Xvfb on the Linux dev machine. The table is in #152's Verification section.

## Tests

- `theme.test.ts`: `artOf` on known pixel sets. `look` over generated covers in both themes, with Album art and each named accent: `contrastFails` against the corners finds nothing, `--text` has 7:1 on both corners, and every ground color is inside its band. No cover and Album art off give the default ground. `app.css`'s layer alphas match the table.
- `drift.test.ts`: t = 0 is the still frame, the fields stay on screen, and each path repeats.
- `appearance.test.ts`: every theme and accent in `app.css`.
- The verify journey D checks that each song sets its own accent and mood on the root, and that white on `--accent-strong` keeps 4.5:1.

## What follows

- **Breathe.** The fields swell a little with the bass. It needs `stageLevels` from #150's levels store, which owns the stage levels in the page.
- **#147's layout.** The top bar, the source cards and the queue bar take `.pane`, `--row` and the shared controls.

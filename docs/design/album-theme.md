# Room look: the colors of the album art

Status: built. On 2026-12-09 the owner picked A, Drift, with Open surfaces from the prototype in #152's first commits: "I like Drift. I like open with no panels." The music reaction, the prototype's "Background reacts to the music" at A little, came in #186 once #150's stage levels store had landed (see Breathe).

## The problem

0.4.0 took the accent from the cover on stage and laid a faint haze of two mood colors behind the room. Everything else stayed navy cards with borders. The owner asked that the whole room take its look from the album art and move gently with the music, so it feels clean and calm. Their references were a blurred gradient that drifts and slow ribbons of sine lines: "These are very clean, look nice and move a bit in the background."

## What the user sees

- Behind the whole window, four soft fields of the cover's colors drift slowly over its heaviest color. Each field starts where its color sits on the cover. One loop of a field takes 47 s to 101 s, so the motion is felt more than seen.
- A new song's colors fade in over 2 s.
- The room has no panels and no borders. Headings, lists and controls sit on the color. A faint row marks only the things that need one: your live share, each source and the current song in the queue. Buttons, fields and switches are soft pills with no outline.
- Dialogs, menus and toasts stay solid sheets, tinted from the same colors.
- With no cover, a cover that fails to read, or Album art off, the window shows the default ground: the app's navy (pale gray in the light theme) with dim violet and teal fields. The lobby shows it too. A gray cover gives its own gray ground under a violet accent.
- With Background reacts to the music at A little, as a new install has it, a soft glow of the cover's color rises behind the stage with the bass and fades in the song's rests. No turns it off. It needs Album art: a named accent paints no glow.
- Reduced motion shows one still frame, fades nothing and shows no glow. A hidden or minimized window paints nothing.
- The lobby is a top bar (the wordmark, then the library and settings buttons) over the form, centered with no card, and the version small at the bottom, as in #148's Settings prototype.

The same room on `main` and with this change, on three covers drawn from code in the dark theme and a pale one in the light theme, then the lobby with no cover. Each is the app's own UI build rendered in Chromium at 1100 × 720 against a stubbed room of four members; the verify gallery has the real app's window.

| Before | After |
|---|---|
| ![Amber cover on main](album-theme/before-amber.webp) | ![Amber cover: a warm brown ground](album-theme/after-amber.webp) |
| ![Neon cover on main](album-theme/before-neon.webp) | ![Neon cover: violet and deep blue fields](album-theme/after-neon.webp) |
| ![Fern cover on main](album-theme/before-fern.webp) | ![Fern cover: a deep green ground](album-theme/after-fern.webp) |
| ![Red stamp on paper, light theme, on main](album-theme/before-paper-light.webp) | ![Red stamp on paper, light theme: a pale paper ground with a faint red field](album-theme/after-paper-light.webp) |
| ![Lobby on main](album-theme/before-lobby.webp) | ![Lobby: a top bar and the form on the default ground of dim violet and teal](album-theme/after-lobby.webp) |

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

`look(art, theme)` returns a `Look`: the `Ground` the backdrop paints, the tokens the root takes, and two pairs of corner colors. `App.svelte` passes no art while Album art is off.

- **Band.** Each swatch is tone-mapped in OKLCH, keeping its hue, into the theme's luminance band: 0.006 to 0.06 in the dark theme, 0.62 to 0.86 in the light one. Chroma is capped at 0.11 (dark) or 0.05 (light) and cut to the sRGB gamut. A color's place in the band is half its own lightness and half its rank among the swatches, so a cover of near-equal colors still gets depth. Dark yellows turn toward amber, since a dark yellow reads as olive.
- **Placement.** The base is the heaviest swatch. The four fields sit on four anchors near the window's corners, each swatch on the anchor nearest where it sits on the cover. A field's size is 0.5 + √weight and its alpha min(1, 0.45 + 1.4 × weight). A cover with fewer swatches repeats the heaviest.
- **Default ground.** No art gives four fixed colors, dim violet, deep blue, teal and plum, in a narrower band: 0.006 to 0.01 dark, 0.80 to 0.88 light. Its accent is `app.css`'s own, violet under Album art or the named one, and those fixed colors keep their contrast only on a ground this deep (dark) or this pale (light).

### Readability: corners and settling

The room draws translucent layers over the ground: a row, a control on a row, the grain. Any blend of the ground's colors and those layers stays, channel by channel, between two corners: `lo`, the darkest channel of every ground color and solid sheet, darkened by the dark layers, and `hi`, the lightest, lightened by the light layers. Layers stack as 1 − Π(1 − a). A text color with the needed ratio against both corners has it everywhere those layers reach.

`look` keeps three pairs: `corners`, with a row and the grain, for text at rest; `onField`, with a field on the row as well, for muted text and the status colors; and `pressed`, with a hovered control on the row, for `--text`. A row holds at most one layer, a field, a control, a hovered control or a pressed one, and never another row: `--live-soft` marks a row in place of `--row`, the on-stage source in a member's row shows only its bar, and the chips on the queue's current song have no fill. So `pressed` is the deepest stack. Holding 7:1 there too would leave the dark theme only near-black grounds, so `--text` holds 7:1 at rest and 4.5:1, still AA, under a hovered control.

Muted text and the status colors never sit on a control's fill. A danger button is an outline of `--red` with no fill and turns solid red with white text under the pointer, a chip and the queue's count are outlines, a field keeps its fill when hovered, and muted icons and segment labels turn to `--text` on hover. A control with a fill sets its own text color, so it never takes a muted title's color from its parent. A test reads every rule in `app.css` and the components that fills with `--control` or `--control-hover`, and fails unless it, or its element's rule at rest, sets a color that is neither muted nor a status color. Even a resting control on a row adds 16% white in the dark theme, and red needs a near-black backdrop to stay red at 4.5:1 under that.

`theme.ts` holds the layers' alphas in one table, and a test checks that `app.css` uses the same:

| Layer | Dark theme | Light theme |
|---|---|---|
| `--row` | white 0.07 | white 0.42 |
| `--field`, an input | black 0.2 | white 0.42 |
| `--control-hover`, a control on a row | white 0.14 | white 0.75 |
| grain | 0.025 both ways | 0.025 both ways |

Each text token keeps its hue and saturation and moves its lightness 1% at a time until it passes: `--text` 7:1 on `corners` and 4.5:1 on `pressed`, `--muted`, `--green-text`, `--red-text` and `--amber-text` (over `--amber-bg`) 4.5:1 on `onField` with an HSL lightness from 0.2 to 0.8 (`KEPT_LIGHTNESS`), and with a cover `--accent-text` 4.5:1, `--accent` and `--focus` 3:1 on `corners`, and white on `--accent-strong` and `--accent-deep` 4.5:1. Accent text turns to `--text` on a hovered control, and the focus ring sits 2 px outside its control, on the row. A pressed control's fill is no deeper than a row, so its accent icon sits on two rows' worth, where it keeps the 3:1 an icon needs. Past 0.8 red turns pink and then white, amber turns cream, and muted text turns as light as the text; below 0.2 they turn brown or black. If a token cannot reach its contrast, `--text` its 7:1, or a muted or status token its contrast inside that lightness, the band narrows away from the text and the ground is mapped again, and once the band is closed its chroma fades out. A closed gray band always passes, so this ends.

With Album art on, the accent takes the cover's hue, or violet's when the cover has none. With no cover or a named accent, `app.css`'s `[data-accent]` tokens apply on the default ground, and the tests check each one there. Five of `app.css`'s `--accent-text` colors moved a few steps for it: dark violet, blue and rose lighter, light teal and rose darker.

### Painting

`Backdrop.svelte` is one fixed element behind the whole window. It paints four radial gradients over the base into a canvas about 64 × 40, and the window stretches it, so the browser blurs it for free. A loop throttled to 6 updates a second moves the fields along slow Lissajous paths (`drift.ts`). A field moves at most about 2.3 px per update on a 1280 × 800 window, too little to see as a step. The prototype ran at 12; each update repaints the whole window, so 6 halves the cost (see Cost). A new ground fades in over 2 s over the old one, painted every frame while it fades. A new theme changes at once, since its text colors do, and a ground that comes mid-fade fades in from whichever of the two shows more. A grain tile at 2.5% sits over the canvas to break up banding.

The loop stops while the page is hidden. Under reduced motion it draws one still frame at t = 0 and runs no loop, and a new ground replaces the old at once. `data-drift` on the element says `running`, `still` or `paused`.

`body` keeps `--bg`, the base color, so the first paint and an engine that fails to draw the canvas show the ground's base.

### Breathe

With Album art and Background reacts to the music on (`backgroundReacts`, a new bool in `settings.json`, true by default), the backdrop reads the stage's levels from `stageLevels`, as the stage card does, while motion is full and the window shows. Each update eases a glow from 0 to 1 toward the loudest bass since the last update: `bassOf` takes the mean of the two lowest bands, 0 under 0.25, 1 at 0.85, and `breathe` follows it up over 0.25 s and down over 0.6 s (`drift.ts`). The canvas paints the glow after the four fields: a radial gradient of `glowColor`, the ground's field color that stands out most from it, the lightest in the dark theme and the darkest in the light one, centered at the window's top middle (50%, 34%) with a radius of 55 vmax, at most 0.85 opaque. That is the prototype's bloom, drawn into the same canvas. A silent or paused stage sends no frames, so the glow falls back to 0. Reduced motion paints none, and a named accent turns off the reading of the stage. `data-glow` on the element says how bright it is.

The glow is painted in the same 6 updates a second as the drift, so it needs no loop of its own. The ease keeps each update's step small: in journey D's dark-theme close-up on a beat, bare ground moves at most 2 luma levels in one update and 4 over a swell. The prototype drew its bloom on every frame. With a song on stage that costs nothing measurable here either (see Cost), so it is the next step if 6 updates a second read as steps.

This record's plan read "Breathe. The fields swell a little with the bass", so larger fields were tried first. How far each choice moves the picture, measured in Chromium on the grounds `look` gives three covers and no cover, painted as `Backdrop.svelte` paints and stretched to 1100 × 720: the luma change of every 7th pixel against the same frame at rest, mean and 95th percentile, of 255.

| Change at full bass | Dark theme, covers | Light theme, covers | No cover, dark |
|---|---|---|---|
| Fields 12% larger | 1.1–1.3 / 2.4–2.8 | 1.0 / 2.2–2.4 | 0.3 / 0.7 |
| Fields 40% larger | 3.2–3.8 / 6.0–7.2 | 2.9–3.1 / 5.5–5.9 | 0.4 / 1.0 |
| The glow (built) | 6.6–6.9 / 15.2–15.8 | 2.7–3.0 / 6.5–7.1 | 0.3 / 0.7 |

Even 40% larger fields move the picture half as much as the glow, and fields that large push their colors across the window. The default ground sits in a band too narrow for anything to show, so with no cover the glow is there but hard to see.

### Tokens for the rest of the app

`App.svelte`'s appearance effect is the only writer of the root's custom properties. Other pieces read these:

| Token | What it is |
|---|---|
| `--ground-base`, `--ground-1` to `--ground-4` | The base and the four field colors, in the theme's band |
| `--mood-1`, `--mood-2` | Two vivid colors from the cover, for bars and visuals. Registered `<color>` properties with a 2 s transition |
| `--accent`, `--accent-strong`, `--accent-deep`, `--accent-text`, `--focus` | The accent, settled against the corners |
| `--bg`, `--surface`, `--surface-2`, `--border` | The base, and the solid sheets for dialogs, menus and toasts |
| `--text`, `--muted`, `--green-text`, `--red-text`, `--amber-text` | Text, settled against the corners, muted and status text at their hue |
| `--row`, `--control`, `--control-hover`, `--field`, `--hairline`, `--bar`, `--art-shadow` | The Open surfaces, fixed per theme in `app.css` |

`.pane` is a region of the page with no background or border. `.card` stays the solid sheet. New pieces of the room take `.pane`, `--row` and the shared controls, and get the look without styles of their own.

`data-mood="album"` is on the root while a cover with color drives the look.

## Cost

Measured in the real app, a debug build on WebKitGTK 2.52, under Xvfb in a cloud container with no GPU, so WebKit paints in software and GPU use could not be measured. Each number is the CPU of the app's processes and the X server in % of one core, over 20 s samples.

The build, against `main` before it, in three interleaved rounds: the median and the range, at 1100 × 720 unless named. "Drift stopped" is full motion with the backdrop's loop held, and the room is a hosted room with no audio playing.

| View | `main` | this PR | this PR, drift stopped | reduced motion |
|---|---|---|---|---|
| Lobby | 4.1 (3.9–5.0) | 10.5 (8.2–11.0) | 4.4 (3.9–4.8) | 0.0 (0.0–0.1) |
| Room, hosting | 19.9 (14.8–21.5) | 26.6 (26.0–26.9) | 18.8 (18.6–18.8) | 1.1 (1.1–1.2) |
| Lobby filling 1920 × 1080 | 4.2 (4.1–5.0) | 18.6 (16.7–18.6) | – | – |
| Lobby, minimized | – | 0.1 (0.0–0.1) | – | – |

The drift adds about 6 points in the lobby and 8 in the room, and about 14 filling a 1920 × 1080 screen. In the room `main` also pays for 0.4.0's haze, which stepped once a second.

What sets the cost is the number of updates, because each one repaints the whole window. In the 1100 × 720 lobby, where nothing else moves (4.2 with the loop stopped):

- At 12 updates a second, as in the prototype, the drift costs 18.2 to 20.2.
- A canvas shrunk to 64 × 40 CSS px costs the same, 18.6 and 18.7, and so does a 12 Hz timer in place of the animation frame, 16.0 against 16.4.
- At 12 a second, a window filling a 1920 × 1080 screen costs 32.6 and 36.3 against 4.5 stopped.
- 6 updates a second cost 10.0 and 11.5, about half.

So the build runs 6. Reduced motion and a minimized window cost 0.1 at most. A desktop with a GPU composites the page there, which should cost less; that is inferred, not measured.

### The glow

The glow moves only while a song plays on stage, and then it costs nothing measurable, at 6 updates a second or on every frame. The same setup hosted a room sharing mpv, which played journey G's beat with a cover on a loop into a null sink, in the dark theme, with the stage card in Bars. Each variant ran for 3 s, then 18 s of samples: the CPU of the app and of the X server, the page's frames a second from an animation frame counter, and how often `data-glow` was written, once per update. The 12-a-second and every-frame variants are a local build that raised the backdrop's rate while the glow was up; they were not shipped. Six interleaved rounds, median and range:

| Background reacts | Updates a second | Frames a second | App | X server |
|---|---|---|---|---|
| No | 0 | 55 (53–58) | 124.5 (121.7–126.5) | 9.4 (8.8–9.7) |
| A little, 6 a second (built) | 5.8 | 56 (53–57) | 124.5 (122.6–125.6) | 9.4 (9.2–9.6) |
| A little, 12 a second | 11.4 | 56 (54–57) | 122.8 (122.1–125.6) | 9.1 (8.9–9.4) |
| A little, every frame | 56 (54–58) | 56 (54–58) | 124.2 (122.6–125.2) | 9.4 (8.9–9.6) |

An earlier run with the stage card in Halo + Ribbons gave 121.9 to 122.8 for the app at all four variants, in the one round before its track ran out.

The page's main thread runs at 93% of one core in every variant, on the stage's own work. In the lobby each update costs about a point, because it repaints the whole window. Here 55 updates a second add nothing and cost no frames, so while a song plays the window is already repainted whole on every frame, and the backdrop's paint rides along. That is inferred from the two measurements, not traced.

## Tests

- `theme.test.ts`: `artOf` on known pixel sets. `look` over 320 generated covers (gray, near black, near white, pale, vivid one hue, two clashing hues, noise, a red stamp on paper) in both themes, and the default ground under each named accent. The test builds the stacks again from `app.css`'s own alphas, apart from `look`, so a layer `look` leaves out fails: on a row `contrastFails` finds nothing, `--text` has 7:1 and `--accent` 3:1; under a hovered control text has 4.5:1; on a field on a row muted text and the status colors have 4.5:1; red, amber and green stay at their hue with a lightness from 0.2 to 0.8, and muted text keeps 1.6:1 from the text; a pressed control's accent icon has 3:1; and every ground color is inside its band. No cover and a cover that fails to read give the default ground. `app.css`'s layer alphas and `--amber-bg` match `theme.ts`, and every control's fill sets a text color that is neither muted nor a status color.
- `drift.test.ts`: t = 0 is the still frame, the fields stay on screen, and each path repeats. `bassOf` rests under a soft bass, `breathe` rises faster than it falls, never passes its target and covers less than 0.6 of the way in one update, and `glowColor` takes the lightest field in the dark theme and the darkest in the light one.
- `appearance.test.ts`: every theme and accent in `app.css`.
- The verify journey D checks, in the real app, that each song sets its own accent, mood and ground on the root, that the backdrop drifts, that white on `--accent-strong` keeps 4.5:1, and that `--text` keeps 7:1 on the ground's base and on each of its four fields. On a third track, journey G's beat with a vivid cover, it checks that the glow rises to at least 0.5 and falls to 0.1 or less at no more than 7 changes a second, falls to 0 when the song pauses, stays at 0 at No, and drops from a live glow to 0 at once under reduced motion, and it records `d-glow-on.gif` and `d-glow-off.gif`.

## What follows

- **#147's layout.** The top bar, the source cards and the queue bar take `.pane`, `--row` and the shared controls.

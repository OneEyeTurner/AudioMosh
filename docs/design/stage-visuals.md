# Stage visuals: seven looks that play along with the song

Status: built in #150. The owner signed off on all seven on 2026-12-08 ("Stage visuals all look amazing. I like options 1-7").

## The problem

AudioMosh 0.4.0 shows seven bars under the stage title, in four styles: Bars, Mirror, Peaks and Wave. The owner found them too close to one another: "They basically took the existing bar structure and added some small flairs. The sinwave version is the closest to what I was thinking. Unique bars, effects, or animations that play along with the song was MORE what I had in mind."

The goal: visuals with presence, around the cover and across the card, that move with the song's sound and land on its beat. The four bar styles stay as choices.

## The looks

Each member picks a look for their own stage card, with the button beside the bars or in Settings, Appearance, Stage visual. A new install shows Halo + Ribbons.

| Look | What it shows | What it reads |
|---|---|---|
| Halo + Ribbons (default) | The Halo and the Ribbons together, on one canvas | Bands, beat |
| Ribbons | Four sine ribbons flow from behind the cover across the card, bass to treble. Each beat sends a swell down them | Bass, mids, treble, loudness, beat |
| Halo | A neon ring around the cover, bulging with the spectrum: bass at the bottom, treble at the top. Each beat sends a ripple out and bumps the cover up to 3% | Bands, beat |
| Moons | One moon per band orbits the cover on a tilted ring, bigger and faster when louder, passing in front of the cover on the near side | Bands |
| Sparks | A burst off the cover on each beat, embers between beats | Beat, loudness |
| Aurora | Three soft fields in the cover's colors light the card: bass, mids, treble | Bass, mids, treble |
| River | The last 6 s of the song flow out of the cover: treble outside, bass inside | Bass, mids, treble, beat |
| Bars, Mirror, Peaks, Wave | The 0.4.0 styles, unchanged | Bands |

The visuals draw in `--mood-1` and `--mood-2`, the cover's colors (see Stage theme in `ARCHITECTURE.md`), with additive light in the dark theme and plain paint in the light one. A stage that is paused rests in gray. An idle stage draws nothing.

Under reduced motion every look holds one still frame, drawn from a calm spectrum, and the page asks the backend for no levels.

## Data

Every look reads the same frames: `stage://levels`, about 30 a second while the stage sounds and the page asks.
- A frame is eight bytes: the seven bands from 0 to 255, bass first, as in 0.4.0, then a beat counter that wraps.
- The page sees a beat when the counter changes in a frame with sound in it. The first frame after the page asks again only sets the baseline.
- Loudness is the mean of the bands.

The engine finds beats on the lowest band's raw level, before attack and fall, every 10 ms block.
- A rise counts when it beats both 0.2 and the mean plus three standard deviations of the last 100 rises.
- Two beats are at least 0.27 s apart, so a kick's tail never counts twice.
- On four generated loops, tuned on three with the fourth held out, the counter caught 74 of 74 kicks at a 20 to 28 ms median lag. Beats found on the page from the 33 ms frames caught 65 of 74, about 45 ms late. They missed kicks an eighth note apart. That is why the engine sends the counter instead.

The counter stays in each app. It is not on the peer wire and not in any saved file.

One store owns the levels on the page: `levels.svelte.ts`. A reader calls `stageLevels.read()` while it shows something and calls the function it returns when it stops. Levels flow while any reader holds one, the stage sounds, the window shows, motion is allowed and Settings is closed. The stage card reads it now. The dancing aliens in their saucers (#153) and the album backdrop (#152) can read the same frames without a second listener.

## The card

- The visuals draw on two canvases over the card. The back canvas sits under the text and cover, and the front canvas over them, used only inside the cover's box (the Moons' near side). The card is open on the room's ground and has no box a member can see, so the back canvas reaches past it by the page's gutter and fades out over its own outer 32 px, except on a side that lies on the window's edge. A glow, the Moons' orbit and the Sparks then soften into the ground or run off the window instead of ending in a straight line, and the Aurora's fields are ellipses that end in their own curve.
- The back canvas is clear under every line of text the card shows, 3 px around it, and eases back in over 16 px. The room's colors give muted text 4.5:1 on the bare ground and little more, so a visual under it would drop it below AA: the Aurora at full level on a beat took muted text to 1.7:1 (dark) and 2.5:1 (light).
- A visual that rings the cover (Halo, Moons, Sparks, Halo + Ribbons) gives the row 10 px more room above and below. A visual that runs under the title (Ribbons, River, Halo + Ribbons) moves the title up.
- With no cover, a placeholder disc holds the cover's place while a ring visual shows.
- Nothing but the Aurora draws below the row's bottom margin, so the song's progress line under the row (#144) stays clear.

## Settings

The look is saved as two fields, so that 0.4.0 still reads the file (see Persisted files in `ARCHITECTURE.md`).
- `stageBars` keeps the bar style.
- `stageVisual` is new: `bars` means the style in `stageBars`; otherwise it names a visual.
- Picking a visual leaves `stageBars` alone, so 0.4.0 shows the bar style picked last.
- A file with no `stageVisual` gets Halo + Ribbons, unless its `stageBars` is Mirror, Peaks or Wave: a member who picked one keeps it.

## Cost

- **Engine:** the beat rule adds about 0.05 to 0.1 µs to the analyzer's 4.8 to 4.9 µs per 10 ms block with sound, and nothing in silence. Measured in a release build on a 2.3 GHz Xeon, three runs each (`cargo test -p mosh-audio --release --lib levels::tests::cost -- --ignored --nocapture`).
- **Page:** journey G plays each visual in the real app on Linux, against the generated beat, and times the JavaScript of each animation frame. Three runs in a cloud container (4 cores of a 2.3 GHz Xeon, Xvfb, software rendering, light theme) gave these. Every visual drew 62 frames a second.

| Look | JavaScript per frame, mean | CPU of the app, % of one core |
|---|---|---|
| Bars (the baseline) | none, no canvas | 68, 73, 60 |
| Halo + Ribbons | 0.55 to 0.62 ms | 81, 93, 85 |
| Ribbons | 0.33 to 0.37 ms | 73, 80, 69 |
| Halo | 0.40 to 0.41 ms | 77, 80, 78 |
| Moons | 0.36 to 0.41 ms | 76, 83, 73 |
| Sparks | 0.21 to 0.26 ms | 72, 83, 71 |
| Aurora | 0.58 to 0.60 ms | 81, 80, 77 |
| River | 0.18 to 0.25 ms | 66, 79, 64 |
| Any look, reduced motion | none, one still frame | 12, 13, 12 |

The JavaScript is the painters' own work, the mask included: under 1 ms of a 16.7 ms frame. The page's timer counts whole milliseconds, so a frame reads 0, 1 or 2 ms, and the mean over about 125 frames estimates the true cost. An earlier container measured 1.7 to 2.1 ms for Halo + Ribbons on the build before the mask, so the machine moves this figure more than the code does. Most of the CPU is WebKitGTK drawing and compositing the canvases in software at 60 frames a second. A desktop with a GPU should take most of that off the CPU; no run here measured one. That reading moved by up to 15 points between runs for the same look, and by 26 in the earlier container, so journey G gates the frame time (at most 8 ms) and reports the CPU. Halo + Ribbons, the default, costs the most: 13 to 24 points of a core over the Bars in the same run, 19 on average.

## Alternatives not taken

- **One field with all eleven looks.** It would put the bar style in two fields that can disagree, and 0.4.0 would reset a value it does not know.
- **Bars drawn on the canvas too.** The DOM bars keep journey G's check that each bar follows its band (Pearson r ≥ 0.8). Moving them would lose that check for no gain.
- **Beats found on the page.** It needs no engine change, but it misses fast kicks (65 of 74).
- **Six more bar variants.** The prototype tried the 0.4.0 Wave against six new directions, and the owner wanted the new ones.

The prototype was `docs/design/proposals/stage-visuals/index.html`, one page that ran a copy of the analyzer in JavaScript on any song. #150 removed it once the build landed. The PR's history keeps it.

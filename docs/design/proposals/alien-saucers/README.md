# Aliens in saucers

Goal: each member's alien flies its own saucer over the room. Saucers swarm together, dance to songs their aliens love, pull off showpiece moves, carry what their alien says and reacts, and show who is who. This folder is the design step. The owner signed off airspace A, the dance rules and the moves' three rarities, and asked for nine legendary moves: "keep the tiers but make 9 legendary. if that means that there need to me more normal and rare to make up for the difference then make some more of those." So there are now 19 moves: five uncommon, five rare and nine legendary.

The owner's fourth review asked for three things, and this round adds them:

- Breathing room: "They are maybe a bit too close together sometimes and they overlap so you can't see the art all the time. give them some breathing room."
- Swarm patterns: "Have them also swarm in different patterns", among them a mosh pit "where they all wanna mosh and spam the saucer rush emote and crash into eachother (more often during intense music maybe?)".
- Motion reactions: "Include 3 more motion emotes that actually animate on the character... If all the emojis were motion animations I wouldn't mind that at all."

Open `review.html` in a browser: one hand-written file, no framework and no outside requests. It shows airspace A, the seven swarm patterns with a switch to force each, the dances on a built-in loop ("Hear it" plays it out loud), who loves the song, a button for each of the 19 moves, grouped by rarity, tables of the swarms, the moves and their odds, and the reactions, the next showpiece, chat and reactions from the status bar, the saucer maker, reduced motion, a narrow window and up to 16 members. Its aliens use `avatar.ts`'s choices and `Avatar.svelte`'s shapes, copied in. `node proto/moves.cjs media` retakes its pictures on Playwright's fake clock; `ONLY=patterns,spacing` retakes just those.

`index.html` is the first round's prototype, before the sign-off: it runs the app's real `Room.svelte` with a stand-in backend and compares the three airspaces, with C as the pick. `proto/` holds its source: `node proto/build.mjs` rebuilds it, `node proto/shots.cjs media` retakes its pictures and `node proto/perf.cjs 10` measures it.

## Where the saucers fly

| | Airspace | Controls | Saucers seen |
|---|---|---|---|
| A | Over everything, click-through | Covered, still clickable | All, over the stage card |
| B | Behind the panels | Never covered | Only in the gaps between panels |
| C | A sky band between the header and the panels | Never covered | All |

The owner picked A: "It looks cool and the aliens all swarming together is in the spirit of the mosh." Open sky between the panels at 8 members, measured on the real layout, is 16% of the window at 1100 x 720, 15% at 1440 x 900, 34% at 1920 x 1080 and none at 860 x 720, so in A the saucers spend most of their time over panels. These rules keep the room usable under them:

- The sky takes no pointer events: every click and tap reaches the control under a saucer.
- The room flies in one of seven swarm patterns (below). The drifting ones circle a middle that moves from gap to gap, open sky first.
- No saucer covers another's art or name tag (below).
- A saucer steers off the focused control, the control under the pointer and any open popup, and fades to 12% while it is still on one. Measured with 16 members and the swarm parked on the stage's Next button: three saucers sat on it; 0.4 s after Next took focus, two were left, both at 12%; after 3 s, none.
- Over a panel a saucer drops to 50%, so the text under it stays readable. A saucer in a showpiece stays at 95% for its 2 to 4 seconds.
- The picker and the chat history open above the saucers.
- Reduced motion parks the saucers still: in open sky when there is some, else in rows over the room's body, no two overlapping while there is room.

### Breathing room

Each saucer has a footprint: the box around its art and its name tag, 5 px of padding included. No two footprints overlap. Inside the padding a gentle push parts two saucers; past it a hard one does. A performer's footprint grows by 40%, and a performer and its crew are ten times as heavy as anyone else, so the room makes space for a showpiece. Only a crash in the mosh pit lets two saucers touch, for 300 ms. Every pattern lays the room out in footprint units, and a saucer takes the nearest free slot when a pattern starts, so nobody has to fly through anyone to get there.

Measured on the review page with Playwright's fake clock: the share of each saucer's art and tag that other saucers hide, sampled every 100 ms (`overlap.cjs`, 30 to 60 s a run).

| Room | Before | After |
|---|---|---|
| 16 members, 1280 x 860 | 49% | 0.6% |
| 16 members, narrow window | 46% | 0.7% |
| 8 members, 1280 x 860 | 34% | 0.5% |
| 16 members, narrow, reduced motion | 37% | 0% |

The "after" rows let the page pick its own patterns over 60 s, mosh pit included. Forced one at a time with 16 members in the narrow window, each pattern hides 0.1% or less, except the mosh pit, whose crashes hide 2.0%. Before, a saucer was more than half hidden in 39% to 47% of samples with 16 members; after, in 0.1% or less.

![Sixteen members in a narrow window, 20 s in, before and after: 51% and 0% hidden in that frame](media/spacing.webp)

### Swarm patterns

Every 8 bars the room rolls a pattern from the section's number, and rolls again when the music turns calm or loud. Like the showpieces, it uses only what every app holds: the room id, the play, the section, the mood and how many members love the song. A page that joined 30 s into the song agreed with one there from the start on every one of 43 shared bars, in rooms of 8, 16 and 4 with a few, all and no lovers. Who rushes whom in the mosh pit is the same on every screen too. Where saucers meet and crash depends on each window's layout.

| Swarm | Calm | Loud | What it does |
|---|---|---|---|
| ☁️ Drift | 27.6% | 7.62% | A loose cloud around a middle that drifts from gap to gap |
| 🌊 Stadium wave | 13.8% | 22.9% | Rows across the room. A wave runs along them, one saucer a beat, higher the louder the song, and turns round every four bars |
| 💞 Fan club | 13.8% | 15.2% | Whoever loves the song crowds the middle and bounces; everyone else hangs back along the edges. Never picked when nobody loves the song |
| 🤘 Mosh pit | 3.45% | 23.8% | A tight circle pit. On the beat, saucers rush at each other with the flyby's speed lines and crash: more often the louder the song. Likelier the more members love it |
| 🪐 Orbit | 13.8% | 7.62% | One member, a lover first, holds the middle; the rest circle it in rings that turn opposite ways |
| 🐍 Conga | 13.8% | 15.2% | One line, nose to tail, snaking round the room |
| 🦆 V flock | 13.8% | 7.62% | A V like geese, swaying across the sky with a lover at the front. A narrow window flies several small Vs, one behind another |

The odds are for 8 members, 3 of whom love the song; the review page's table shows them for its own room. The pattern's weights are 4, 2, 2, ½, 2, 2, 2 in a calm part and 1, 3, 2, 2 + 3 × the share of lovers, 1, 2, 1 in a loud part. In the mosh pit a saucer rushes on 5% of beats in a quiet part, 12% in a loud one and 30% after the drop. One that just rushed sits out the next beat, so on the beats it may rush its chance is r / (1 - r): over 20,000 beats of the review page's rule the shares came out at 4.99%, 12.02% and 30.09%. Without that, the beat it sits out held them to 4.76%, 10.72% and 23.1%. A rush that reaches its mark is a crash: both bounce off, wobble and see stars, and cry "bonk!", "zorp!" or "wheee" and "oof", "hey!" or "eep!". Reduced motion parks everyone in rows instead: no pattern, no rushes, no crashes.

![The seven swarm patterns with sixteen members, each 12 s after the switch](media/patterns.webp)

![The same in a narrow window](media/patterns-narrow.webp)

![The mosh pit with sixteen members in a loud part: rushes with speed lines, crashes and cries](media/mosh.webp)

## Sizes

| Place | Today | Proposed |
|---|---|---|
| Member list | 32 px | Owned by #147 (source cards) |
| Stage owner line | 16 px | Unchanged |
| Lobby | 44 px in a 48 px button | Unchanged |
| Maker preview | 112 px | Unchanged, with a 132 px saucer preview below |
| Saucer in the sky | none | 96 px wide with a 46 px alien up to 6 members, 82 and 39 up to 10, 70 and 34 up to 16 |
| Chat history line | none | 20 px |

## Saucer maker

A "Your saucer" section in `AvatarMaker.svelte`, under the alien. Five choices, like the alien's eight:

- Saucer shape: classic, flat disc, ringed, pod (a stepper).
- Paint: 10 colors (swatches).
- Lights: lemon, cyan, pink, lime, white, rainbow (swatches).
- Dome: clear, mint, rose, amber, violet, open top (swatches).
- Trim: nothing, stripe, checks, flames, stars (a stepper).

Randomize saucer sits beside the preview. The controls follow the alien maker's: radio groups of named swatches and labeled steppers, one change saved at once, a polite live region that names the new choice. A settings file with no saucer flies `fromAlien`: a saucer drawn from the alien's colors and parts, the same on every screen.

## Chat

Words pop out of the speaker's saucer, above it, or beside it near the top of the window. The chat box leaves the member card for the right end of the status bar, so it stays in one place for everyone. It is the app's own `SayBox`: its hints open upward. A Chat button with an unread count opens the last 50 lines, each with its alien, name, words and time, in an `ol` with `role="log"`. A polite live region reads each new line, as the member list's does today, and the log itself stays quiet, so nothing is read twice. Escape closes the history and returns focus to the button. There is no single-key shortcut: Tab reaches the chat box like every other control, and nothing needs a setting to turn it off (WCAG 2.1.4).

### Reactions

The reactions move with the chat box. The React button (👽) sits right of Say, and `ReactionPicker.svelte` opens upward from it: a toolbar of 13 buttons in three rows, arrows to move, Home and End to jump, Escape to close and return to React. All ten reactions stay and three are new. Each comes out of the sender's saucer, wherever it flies, and every emoji reaction is now a motion: the alien and its saucer act it out for 2.6 s, with the emoji as a small badge by the dome.

| Reaction | Today, on the member card | Now |
|---|---|---|
| 👽 Alien | The emoji floats up over the alien | Stands up in its seat, lifting the dome like a hat, and waves |
| 🛸 UFO | The same | Wobbles like a spinning top, lights flashing |
| 🪐 Planet | The same | Rings spin up round the saucer, then fade |
| ☄️ Comet | The same | Hops up and over in an arc, trailing streaks |
| 🌌 Galaxy | The same | Loops two little circles, sparkling, the alien swaying |
| 👾 Space invader | The same | Marches side to side in stiff pixel steps, arms up |
| 🔭 Telescope | The same | Leans out over the rim, hand to its brow, and looks round |
| 🧪 Potion | The same | Goes wobbly like jelly, then hiccups a ring |
| 🤘 Headbang | New | Bangs its head twice a beat, horns up, the saucer dipping on every hit |
| 😵‍💫 Dizzy | New | Spins out, then wobbles about seeing stars, head lolling |
| 🙌 Hype | New | Both arms up and jumping on every beat, confetti to start |
| Tractor beam | A small saucer hangs over the alien and beams it | The sender's own saucer shines its beam for 2.6 s |
| Saucer flyby | A small saucer zips across the row | The sender's saucer dashes across the sky with a speed trail, and swings back off the edge. The mosh pit's rushes are this dash |

With reduced motion each holds a still pose for its time, with its badge: standing with the dome lifted, tilted, ringed, and so on (the review page's reactions table lists them), the beam lit, the trail beside the parked saucer. A reaction during the sender's showpiece shows only its badge. In a narrow window the picker still fits (five 34 px columns) and the chat box shrinks first. Screen readers hear "ada reacted: Headbang", as `spoken()` says it today.

The three new reactions are new variants of `Reaction`, which 0.4.0 cannot read, so they travel only on `/21` connections. The host sends a `/20` member nothing for them.

![Every reaction mid-motion, its emoji a badge by the dome](media/reacts.webp)

![Hype, Headbang, Dizzy, Alien and Potion on one saucer](media/reacts-anim.webp)

![Reduced motion: each reaction as a still pose with its badge](media/reacts-still.webp)

| Picker and reactions | Narrow window | Reduced motion |
|---|---|---|
| ![The picker open above the status bar, a planet and an alien floating out of two saucers, a flyby trail](media/reactions.webp) | ![The same at 420 px wide](media/reactions-narrow.webp) | ![Saucers parked in a row, reactions still](media/reactions-still.webp) |

## Dancing

The rules, as the owner set them: an alien dances only to a song it loves, or now and then when it is inspired. An idle alien hovers and bobs, and does not dance.

- A member who loves the song (`loves_current`) dances the whole song.
- Anyone else is inspired for two bars at a time: a 4% chance in a quiet part, 12% in a loud one, 50% after the drop.
- Dances, each on the beat: bounce, head nod, shake, spin and flip. Quiet parts get the first three; loud parts all five. A dancer keeps one for two bars. At the drop, every dancer flips, one after another.
- Arms rest, sway, wave, pump or go up as the song gets louder. The glow under a dancer pulses with the bass.
- The mood comes from the stage levels, 30 messages a second whatever the screen draws. The groove reads each message as it comes and smooths over time, not frames, so a 30 Hz screen and a 144 Hz one hear the same song. On the review page's loop, the energy, quiet, loud and the drop came out the same at 8, 30, 60 and 144 frames a second. Before, it smoothed once a frame: the loud part peaked at 0.26 at 30 frames a second and 0.32 at 144, at 8 the drop came 1.3 to 2.7 s after the loud part began instead of 0.3 to 0.6 s, and at 1 it fired once in three loops, at the wrong end of one.
- Excited aliens talk more. A dancer who loves a loud part, or anyone dancing after the drop, cries out on 7% of beats, about every 7 s; any other dancer on 0.8%. The cries come from a fixed list, never from anyone's words: "ooo", "ahh", "woo!", "wheee", "yesss", "whoa", "eep!", "zorp!". When a showpiece starts, three in ten of the other dancers go "ooo", "ahh" or "whoa". Cries are not logged, not read aloud and hidden from screen readers.
- A member who is reconnecting sits still.

In every 8 beats, about 4 s, one member may do a showpiece. First a "watch!" or "watch this!" bubble, then a beat of stillness, then the move. A song a few members love gets 17 showpieces in 3 minutes at 8 members, measured on the review page's schedule; a song nobody loves gets 7. Lovers are three times as likely to perform. A member does one every 20 s at most, and each move rests after it plays: 30 s for an uncommon move, 60 s for a rare one, 150 s for a legendary one. Moves last 2 to 4 s whatever the tempo. The buttons in `review.html` start any move on your saucer at the next beat, cooldowns aside.

A showpiece rolls its rarity first: uncommon 10 in 16, rare 5 in 16, legendary 1 in 16. Then it takes one of that rarity's moves that is not resting, each as likely as the others. So one legendary showpiece in 16, however many legendary moves there are, and each move's share is its rarity's share divided among its moves: 1 in 8 for an uncommon move, 1 in 16 for a rare one, 1 in 144 for a legendary one. The table rounds them to three figures. Rolling one move from all 19 by weight would not keep those odds: a resting move's picks went to the others, and legendary moves, which almost never rest, came out at 8.8% instead of 6.25%. Measured over 40,000 slots of the review page's schedule, rarity first: uncommon 62.8%, rare 30.9%, legendary 6.4% when a few members love the song, and 63.0%, 31.1% and 6.0% when nobody does, with each move within sampling noise of its share.

### The moves

| Move | Rarity | Share of showpieces | Length at 122 BPM | What it does | Reduced motion |
|---|---|---|---|---|---|
| ✨ Warp Hop | uncommon | 12.5% | 5 beats, 2.5 s | Blinks out, pops up a saucer away, and blinks back, in a shower of sparkles | See-through, in sparkles |
| 🎉 Dome Pop | uncommon | 12.5% | 5 beats, 2.5 s | The dome flies off like a bottle cap, the alien jumps up in confetti, and the lid lands back on | Lid up, arms up, confetti |
| 🌾 Crop Circle | uncommon | 12.5% | 6 beats, 3.0 s | Sinks low and spins twice, drawing a glowing ring underneath | Glowing ring underneath |
| 🙈 Peekaboo | uncommon | 12.5% | 5 beats, 2.5 s | Ducks down into its saucer, then pops up three times to wave, higher each time | Peeking over the rim |
| 🦘 Beam Pogo | uncommon | 12.5% | 5 beats, 2.5 s | Bounces on its own beam like a pogo stick, higher on every beat, with a flash of light at each landing | Hovering high on its beam |
| 🙃 Gravity Flip | rare | 6.25% | 5 beats, 2.5 s | Flips upside down and hangs there, arms out, then flips back | Upside down, arms out |
| 🌙 Moon Orbit | rare | 6.25% | 6 beats, 3.0 s | The alien climbs out and circles its own saucer once, like a moon, then drops back in | Alien sits beside its dome |
| 🕺 Tractor Limbo | rare | 6.25% | 7 beats, 3.4 s | Switches on its beam and leans back a little further on every beat, then snaps upright | Leaning back, beam on |
| 💥 Supernova | rare | 6.25% | 5 beats, 2.5 s | Glows brighter on every beat until it bursts in a ring of light | Ring of light around it |
| 🎢 Loop-de-Loop | rare | 6.25% | 6 beats, 3.0 s | Flies a full loop in the air, upside down at the top, in a burst of sparkles | Upside down at the top of the loop, in sparkles |
| 🐄 Cow Lift | legendary | 0.694% | 7 beats, 3.4 s | Beams up a cow, spins it once in the light, and sets it gently back down | A cow halfway up the beam |
| 🛸 Mothership | legendary | 0.694% | 7 beats, 3.4 s | Takes two: a second saucer flips over and docks hull to hull, they glow as one giant ship, then split | Both saucers glow at full |
| 🕳️ Black Hole | legendary | 0.694% | 8 beats, 3.9 s | Opens a black hole under itself, spirals in and vanishes for a beat, then bursts back out in a ring of light | Half its size, tipping into a black hole |
| 🪐 Ring World | legendary | 0.694% | 7 beats, 3.4 s | Grows a planet's glittering rings and spins inside them like a world of its own | Inside a planet's glittering rings |
| 🌠 Meteor Dodge | legendary | 0.694% | 8 beats, 3.9 s | Three meteors streak past on the beat: it hops over one, ducks under the next, hops the last, then spins in relief | Hopping over a passing meteor |
| 🪩 Disco Ball | legendary | 0.694% | 8 beats, 3.9 s | Lowers a mirror ball on a cord and sends spots of colored light sweeping round on every beat | Disco ball out, spots of light around it |
| 🧬 Triple Clone | legendary | 0.694% | 7 beats, 3.4 s | Splits into three saucers that dance in step, then snaps back into one | Three saucers side by side |
| 👽 Mega Alien | legendary | 0.694% | 7 beats, 3.4 s | The dome flies off and the alien grows to nearly three times its size, waves at the room, and shrinks back in | A giant alien waving over its saucer |
| 🚀 Hyperdrive | legendary | 0.694% | 7 beats, 3.4 s | Charges up, shaking, rockets straight out of the top of the window, then drops back in on a streak of light | Glowing at full, a streak of light under it |

In reduced motion the still pose holds for the move's length with its emote and name beside the saucer. During a move the saucer's name tag steps aside, since the cue already said who, and comes back when it ends.

![The nine legendary moves mid-move](media/moves-legendary.webp)

![The five uncommon and five rare moves mid-move](media/moves.webp)

![The 19 reduced-motion stills, each with its emote and name](media/moves-still.webp)

![Black Hole, Triple Clone and Mega Alien in a room of four, each after its "watch this!" cue](media/moves-anim.webp)

### The same dance on every screen

Nothing about the dance travels. Each app works it out from what every app already holds, through one hash (`roll` in `review.html`):

- the room id (`RoomState::id`) and the play on stage (`love::current_play`), so each new play dances differently;
- each member's id and `loves_current`, from the member list;
- the shared song position, #144's `Progress`, cut into slots.

Showpieces and swarm patterns use only those, the mood aside, so every screen shows the same move by the same member in the same slot. The slots are worked out in order from the song's start, so a cooldown counts the moves that really played and a friend who joins late gets the same list: two pages loaded 4 s apart computed the same 46 slots. When the member list or a love changes, every screen reshapes the schedule the same way.

Where it can differ:

- The beat. The review page knows its loop's tempo; the app does not. So the build cuts the shared position into fixed 4 s slots, and each app starts the move on the next beat it hears, from #150's beat counter. #150's count starts when an app starts listening, so it times a move and never seeds one. Friends see a move as far apart as they hear the stage.
- The mood. Each app measures quiet, loud and the drop from its own copy of the stage levels. A bar right on a threshold can read loud on one screen and quiet on another, so an inspired dance, a cry, a mosh-pit rush or that bar's swarm pattern can show on one screen only. Showpieces do not depend on the mood.
- A song with no shared position, such as app audio with no timeline. Then the slots count from the play's start as each app saw it: the same for everyone who heard the start, not for a late joiner.

## Who is who

A tag hangs under each saucer: the name, a crown for the host and "You" on yours. It steps aside during a move. A reconnecting member's saucer fades to gray and stays still. Screen readers get an "Aliens in the room" list with the same marks, and the sky itself is hidden from them. #147's "Everyone here" list is the full member list with its actions.

## Limits

- Reduced motion parks the saucers and runs no animation loop: a slow tick (every 120 ms) shows cues, cries, reactions and the still poses.
- A hidden window stops the loop and every CSS animation in the sky.
- Saucers shrink with the count (0.8, then 0.68 above 6, then 0.58 above 10), so 16 swarm at 1100 px.

Cost of `review.html` at 1280 x 860 over 10 s, in headless Chromium with software drawing on a 4-core container, measured with the Chrome DevTools Protocol's `Performance` metrics. Each percentage is of one core. The page before this round was measured in the same run.

| Scenario | Main thread, before | Main thread | of it script | Frames/s |
|---|---|---|---|---|
| 8 members, a few love the song | 12.6% | 12.3% | 2.0% | 60 |
| 16 members, music off, nobody dances | 13.7% | 15.1% | 2.7% | 60 |
| 16 members, everyone loves the song | 24.1% | 21.5% | 3.2% | 60 |
| 16 members, everyone loves it, mosh pit forced | | 24.7% | 3.7% | 60 |

The patterns, the footprints and the slot matching cost under a point of script. The schedule, the dances and the flight stay under 4% of a core. The rest is styling and drawing the moving SVGs, which this container does in software. Every dancer adds about half a point. Two runs of the same page differ by up to 3 points. The 19 moves cost what the 9 did, with one exception found on the way: Triple Clone's two copies are SVG `<use>` elements, which restyle along with everything they copy, the blinking lights included. Kept on every saucer they raised the main thread to 25.5%, 33.6% and 45.8%, so they exist only while the move plays. The build draws every move's props that way. The first round measured its three airspaces on the app's real room (`index.html`):

| Scenario | Main thread | of it script | of it style and layout | Renderer process | GPU process | Frames/s |
|---|---|---|---|---|---|---|
| Room, no saucers, music | 15.6% | 0.9% | 4.6% | 27.8% | 17.1% | 60 |
| Band, 8 saucers, music | 23.7% | 1.8% | 7.6% | 46.8% | 32.2% | 60 |
| Band, 16 saucers, music | 37.3% | 2.6% | 11.9% | 75.0% | 44.1% | 60 |
| Behind, 8 saucers, music | 26.1% | 2.1% | 8.5% | 49.6% | 36.8% | 60 |
| Over, 8 saucers, music | 24.7% | 2.0% | 7.8% | 47.5% | 34.8% | 60 |
| Room, no saucers, no music | 10.9% | 0.1% | 3.6% | 20.4% | 15.4% | 60 |
| Band, 8 saucers, no music | 18.7% | 1.1% | 5.8% | 31.3% | 28.3% | 60 |
| Room, no saucers, reduced motion | 1.3% | 0.4% | 0.0% | 2.7% | 1.2% | 60 |
| Band, 8 saucers, reduced motion | 1.3% | 0.4% | 0.0% | 2.7% | 1.1% | 60 |
| Band, 8 saucers, sky paused as when hidden | 14.2% | 0.8% | 3.8% | 26.7% | 14.7% | 60 |

What the numbers say:

- Eight dancing saucers add about 8 points on the main thread, 19 in the renderer and 15 in the GPU process. Sixteen add about 22, 47 and 27.
- The flight, the dance and the beat take at most 2.6% of a core. Most of the added cost is restyling and redrawing the moving SVGs, which the GPU process does in software here.
- Reduced motion and a paused sky add nothing measurable.
- The room already spends about 11% of the main thread with no music and no saucers. That is the app's own motion, outside this proposal.

Both tables are a proxy: the app draws with WebKitGTK on Linux, WKWebView on macOS and WebView2 on Windows. The build measures in the app itself. To lower the cost, it moves the arms with CSS transitions on each beat instead of rewriting them every frame, and draws a move's props only while the move plays.

## Wire and files

The saucer is five small enums: five bytes. It rides the shared protocol bump that #144, #147 and #151 use: `audiomosh/21`, where a new build also accepts `audiomosh/20` and dials offering both. #144 builds that, with each message naming the version it needs, and a connection sends only what its version speaks. A 0.4.0 friend still joins the room.

So the saucer travels in two new messages, both for `/21` only, and no message 0.4.0 knows changes:

- `GuestMsg::Saucer(Saucer)`: a member sends its saucer after `Welcome` and on each change, paced like `SetAvatar`.
- `HostMsg::Saucers`: the host keeps a saucer per member beside the room state, and sends the table to `/21` members when it changes and on join. Every `/21` member holds the table, so a host that takes over after fail-over has it too.

A member with no saucer in the table, a 0.4.0 friend or the `mosh` CLI, flies `fromAlien`: a saucer drawn from the alien's choices, the same on every screen. The 0.4.0 friend's own app shows no saucers, since 0.4.0 has none.

Settings: a new top-level `saucer` field beside `avatar`, because `avatar` refuses unknown keys. 0.4.0 reads `settings.json` field by field and ignores the new one, so the downgrade check stays green. A file without the field gets `fromAlien`. The fixtures are written again with `MOSH_WRITE_FIXTURES=1`, then `downgrade/check.sh` must pass. No enum that 0.4.0 reads gains a variant.

## What the build touches

- `crates/mosh-core`: a `saucer` module (the enums, `from_alien`, parsing at the boundary, the host's table), `wire.rs` (the two messages, for `/21` only), `chatter.rs` (the three new reactions, for `/21` only). It builds on #144's `/21` and `/20` support.
- `app/src-tauri`: `settings.rs` and its fixture, `view.rs` (the member's saucer), the command that applies the saucer to the room.
- `crates/mosh-engine`: the host keeps and sends the table, a guest sends its saucer after `Welcome`.
- `crates/mosh-cli`: sends no saucer, so it flies `from_alien`.
- `app/src/lib`: new `saucer.ts`, `flight.ts` (the footprints, the seven patterns, slot matching, rushes and crashes, and the keep-out; the patterns are a registry, one entry each with its name, odds by mood, layout and any beat action, as `review.html`'s `PATTERNS`, so a new pattern is one entry), `groove.ts` (the mood, fed each `stage://levels` message with its own time step), `dance.ts` (who dances, cries, the swarm pattern and the showpiece schedule), `moves.ts` (the 19 moves and their stills) and `reactions.ts` (each reaction's motion and still), each pure and with tests, among them that a late joiner computes the same schedule and patterns, that the mood is the same whether levels come 8 or 144 times a second, that each rarity's share over a long schedule matches its odds, and that no two footprints overlap through a long run of each pattern but for a crashed pair; `Sky.svelte`, `Saucer.svelte`, `SaucerMaker.svelte`, `ChatBar.svelte`. Changed: `Room.svelte` (the sky), `StatusBar.svelte` (the chat bar), `SayBox.svelte` and `ReactionPicker.svelte` (to the status bar, opening upward), `ReactionPop.svelte` (out of the saucer, its two scenes on the sender's own saucer), `AvatarMaker.svelte` (the saucer section), `Avatar.svelte` (a rider without its backdrop), `TalkingAlien.svelte` (bubbles move to the saucers), `store.svelte.ts` (the levels count and the chat log), `settings.ts`.
- It needs #144 (the shared song position and `/21`) and #150 (the beat counter in `stage://levels`, and `set_stage_levels` as a count of readers).
- `ARCHITECTURE.md` and the verify skill's journeys and screenshots.
- Not `Members.svelte`: #147 replaces the member cards and takes the chat box out of them.
- Colors come from the app's tokens, so the saucers fly over whatever background the album-art work gives the room.

## Not in this proposal

Other sessions own these, so #153 leaves them out: the temperament modal and speech bubble styles, more saucer and alien options and a color picker, and more dialog lines.

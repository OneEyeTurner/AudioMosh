# Room layout: one place for each fact

The owner asked for this on 2026-12-08: "some of these toasts I think could live on the 'your audio' and 'in the room' islands. Seem a bit redundant."

## Where each fact lives

| Fact | Before | Now |
|---|---|---|
| Your own live share is on stage, and you do not hear it through the room | The stage card's footer: a Live chip with the app and song, then "You are on stage. Your audio is not played back to you." | Your share in "Your audio": an On stage chip beside Live, and "Not played back to you". The stage card keeps the song, artist, art and owner. Its bar keeps the Live badge and leaves the share's label and song to "Your audio". |
| Your own queued track is on stage | The stage card's footer: "Your queued track is on stage. You hear it with the same short delay as the rest of the room." | Gone: the owner line says "(you)", and you hear your track as you hear anything on stage |
| What you hear | A Listen card: the Stage / Solo / Mix switch, then "You hear what is on stage." | No switch: since Multi (#151) the app always plays the stage, and the stage card shows what is on it. #107 had moved the switch into the stage card's heading. The `mosh` command-line tool keeps `--listen solo:<member>:<source>` and `--listen mix` for testing. |
| Solo plays one source | Twice: the Listen card's "You hear only …" and the stage card's "You are listening to something else." | Gone with Solo (#151). #107 had kept one line in the stage card: "You hear only <member> / <source>. Pick Stage to hear the room again." |
| Mix's volumes | A list in the Listen card | Gone with Mix (#151). Outside Multi, a friend's share on stage has its own volume under its row in Ready to play. In Multi, the stage card's "Stage mix" gives each seat a seat level that everyone hears, and "Your level" sets the whole stage for this device only. |
| The room's mode and what its buttons do | A mode card in the middle column (hidden in Queue mode) | The header's mode switch names the mode, as before. The first line of Ready to play, under the stage, says what it means, above the ▷ and ✓ buttons it explains. #107 put it in "In the room"; #147 moved the sources into Ready to play |
| Elected's votes | A tally card with bars, sorted | A count beside each source's vote button; the winner is the source marked on stage |
| Round robin's order | A numbered card | Ready to play shows the round as one bar of slots with Now and Next, and each row's turns (#154). #107 had listed the members in turn order in "In the room" |
| Why the stage holds a live share in Queue mode (#87) | The stage card | Unchanged: it explains the stage, so it stays on the stage card |

The room is one column today: the stage, the queue, then Ready to play. "Your audio" and "Everyone here", the members that "In the room" listed, open from the top bar.

## Listen: three layouts

History: #107 picked C. Multi (#151) removed the Listen switch, so the app shows none of these today.

Each was rendered from the app's Svelte components in Chromium with a stubbed backend, listening solo to cy's "Everything" while bo is on stage, at the three widths of `Room.svelte`.

- **A, a slim Listen card in the middle column.** It keeps a card that only holds a switch, and at one column Mix's sliders appear at the bottom of the page, far from it.
- **B, the switch in the "In the room" header.** The switch, solo buttons and sliders sit together, but the header grows to three rows, and at one column the switch and the Solo line are at the bottom of the page, far from the stage they change.
- **C, the switch in the stage card's heading (chosen).** It is at the top at every width, next to what it changes, and the Solo line replaces the stage card's own "listening to something else" line.

3 columns (1100 px):

![A, B and C at 1100 px](room-layout/listen-1100.png)

2 columns (860 px):

![A, B and C at 860 px](room-layout/listen-860.png)

1 column (640 px):

![A, B and C at 640 px](room-layout/listen-640.png)

## Layout stability

The columns below are the layout #107 shipped. "Your audio" and "In the room" have since become popovers in the top bar, so a hand-off note moves nothing outside "Your audio".

The On stage chip sits on the line that already says Live, so it moves nothing. Every live share keeps one line under its song: "Not played back to you" while it is on stage, the hand-off's note ("Spotify paused while bo is on stage") while someone else is, else nothing. The two never show at once, so at one and two columns the share's controls, and at one column "In the room" below them, stay put when the stage moves. At three columns the share's text is about 155 px wide, so a hand-off note wraps to two lines and moves only what sits below it in "Your audio". Before, the hand-off's note came and went under the share's controls. The stage bar shows whenever something is on stage, so the stage card keeps its height when the stage moves between members. Before, your own share on stage added a hint under the bar.

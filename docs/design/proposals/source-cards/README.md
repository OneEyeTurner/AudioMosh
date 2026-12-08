# Source cards: the layout and the rule changes behind the owner's calls

`index.html` is the prototype. This file writes up the layout the owner asked for on 2026-12-08 and the two room rules it needs, so the build can follow. Both rules change `mosh-core`, and both ride one protocol step, `audiomosh/21`, which #144 claimed and shares with #151.

## The layout

The owner's edits of 2026-12-08, as the prototype draws them:

- **Your audio moves to the top bar.** "The audio selection for the app should likely live in the top bar as a more dynamic bar instead of on the stage space." One bar shows the share, its song, and what the hand-off holds ("Cider paused while Bo is on stage"), with Stop beside it. Its chevron unfolds the rest of today's Your audio card: Show what's playing, "When someone else takes the stage", and Share for another source. Not sharing, the bar is the Share button. It unfolds by itself when it has news, such as the hand-off note on the first share.
- **Queue bar A.** "i like the queue bar with the dropdown." One row under the stage. Its Queue button opens the list over the cards.
- **Ready to play runs under the stage.** "ready to play might actually be better served under the stage so we can spread the information out across the row and it opens up opportunity for hidden fold mechanics." The cards wrap across a row, in member order. A queue card shows its first song and count, and its chevron unfolds the next songs. The row's chevron folds it to a strip of pucks: a cover, an alien, a name, the mode's mark and its one button. A click on a puck unfolds the row and marks its card. Below 720 px the row starts folded. The rig's "Scrolls sideways" keeps one row at any count instead.
- **Everyone here goes into the top bar.** "'everyone here' is nice but should maybe be hidden in the top bar with a little emoticon that unfolds to show the same info." An alien button with the count opens the same list, with the Host, You, Next host and Reconnecting marks and the host's actions. An amber dot means someone is reconnecting. #153 asked about a live region for what members say: the chat bar owns it, because the popover is closed most of the time.
- **The mode switch collapses.** "consolidate the mode selection to collapse and be slick." The host gets one chip, such as "Round robin · 30 s", that opens the modes with their rules and the turn length. Everyone else gets the chip as a label, with the rule in its tooltip. Multi from #151 is the fifth mode in the same list. If the owner picks #151's B instead, Multi becomes a "Stage" switch under the modes. Both are in the rig, and the split is on #151: #147 builds the chip from `MODE_LABEL`, and #151 adds `multi` to it.
- **Solo and Mix leave the cards,** because listening is now the host's call (#151). The chat box goes to the status bar (#153).

Every control keeps its accessible name, and each popover keeps a plain keyboard path: Enter or Space opens it, Tab walks it, and Escape closes it and returns the focus to its button. The fold lasts for the session, so no persisted file changes.

### What the build touches

`Header.svelte` (the chip, the bar, the alien), `YourAudio.svelte` (it becomes the bar and its panel; #149 shortens its hand-off note first), `Members.svelte` (the popover), `SourceRow.svelte` (the card and the puck), a new row component, `QueuePanel.svelte` (bar A), `Room.svelte` (one column), and the verify skill's shots. Below 720 px the bar renders after the header's buttons rather than by CSS `order`, so Tab follows the eye.

## Round robin plays queues

The owner, 2026-12-08: "Round robin should be able to play queues if its that persons turn."

### The rule

- **Whose turn plays what.** A member's turn plays their queue while it has songs, and their first live share otherwise. The prototype's "Queue first" (the pick) and "Share first" switch shows both. Queue first wins because the queue holds the songs a member chose for their time on stage, and the share fills in once the queue is empty. With Share first, a friend who leaves Spotify shared never hears their queue.
- **The turn ends mid-song.** The song finishes, then the turn passes. Three choices were weighed:
  - Cut the song. With 30 s turns, a song would never finish.
  - Pause it and resume next round. Songs come apart across rounds, and the room would need the play position on the wire.
  - Finish it (chosen). With turns shorter than songs, a queue plays one song per turn.
- **A long song.** Anyone can Skip the queue's song on stage, as in Open. If the owner's player stalls and sends no end, the turn passes anyway once the song's play length has gone by after the deadline. When the length is unknown, it passes one turn length after the deadline.
- **The queue runs out before the turn ends.** The member's share plays the rest of the turn on the same clock. A member with no share passes the turn at once, so the stage is never silent.
- **Away members** keep being skipped, as today.

### What changes in `mosh-core`

- `rr_next` takes, for each member, their queue key while `has_queued`, else their lowest live source.
- `tick` does not rotate while a queue holds the stage past `next_at_ms`, unless the stall limit above has passed.
- In `RoundRobin`, `apply` for `TrackEnded`, `Skip` or `RemoveQueued` can end the queue's song after `next_at_ms`. That rotates the stage with a fresh `next_at_ms = now_ms + turn_ms`.
- `repair` handles a queue on stage that empties before `next_at_ms`: it moves to the same member's share and keeps `next_at_ms`, and with no share it takes `rr_next` with a fresh turn.
- `current_track` returns the stage owner's first entry for a queue on stage in `RoundRobin`, as in `Open`. So `Skip` stops answering `WrongMode` there.
- A queue on stage in `RoundRobin` holds the stage before its source is published, as in `Open`. The owner's engine plays it whenever the stage is its own queue, in any mode.

### Wire and versions

The wire gets no new message or field: `Mode::RoundRobin { turn_ms, next_at_ms }` stays as it is. The rule still changes what a host computes, so it lands under the `audiomosh/21` step. With #144's two-ALPN handshake a 0.4.0 member stays in the room. It sees a queue on stage in Round robin, a state its page already draws for Open; the build checks that with the `v0.4.0` CLI. If a 0.4.0 member becomes host, its own reducer runs, and turns play shares only until a newer host takes over.

### The page

`view.rs` adds `turnLeftMs: number | null` to `ModeView::RoundRobin`. It is measured from the snapshot that started the turn. It is null until this member has seen a turn start, and null while a song runs over, when the card says "Next · after this song". There is no wire change.

### Tests

- A queue on stage never rotates mid-song.
- An end after the deadline rotates the stage.
- A stale `TrackEnded`, one for an earlier play, does nothing.
- An empty queue hands the rest of the turn to the member's share on the same clock.
- The stall limit passes the turn.
- `Skip` works in `RoundRobin`.
- A property test: every member with something to play gets a turn in member order.

## Moving a song

The owner, 2026-12-08: "The queue mode should also allow for people to drag and shuffle the order."

### Who may move what

The owner left this to the pick, so rule 2 is the build's rule. The three were:

1. **Own songs.** Everyone reorders only their own songs, inside their own slots. Every slot keeps its owner, so the rounds rule and the share limit hold by construction.
2. **Own songs, and the host moves any (the pick).** Members work as in 1. The host may move any song anywhere after the one that plays. This is the power the host already has to remove, repeat or change any song. A host's move can break a round on purpose. The next `Enqueue` and every repeat place by the rounds rule over the order as it now stands.
3. **Anyone, anything.** A shared playlist: rounds hold only for new songs and repeats, and a member can move their own songs to the front.

A move adds no song, so no rule changes a share limit. Reordering your own personal queue outside Queue mode is rule 1, in every mode.

### The intent

`Intent::MoveQueued { id: u32, to: u32 }` moves entry `id` into the place that entry `to` holds now.

- Under rule 2, the host moves `id` freely. An owner's move keeps every slot's owner: `id` and `to` must both be the sender's, and the sender's own songs reorder among the sender's slots. Anyone else gets `NotYours`.
- The song that plays (`current_track`) neither moves nor is moved before: such a move gets a new `Reject::EntryPlaying(u32)`.
- **A stale move.** Entries are named by id, never by index. When `id` or `to` is gone because a `Skip`, `TrackEnded` or removal crossed the move, the move gets `UnknownQueueEntry` and changes nothing. When `to` became the playing entry, it gets `EntryPlaying`. A move whose ids both still stand applies to the order as it stands, which is what the sender saw around those two songs.
- The page previews the drag locally and sends one intent on drop. The next snapshot wins, so a refused move snaps back.

### Wire and versions

The wire gains a new `Intent` variant and a new `Reject` variant. Both are parsed at the boundary like the rest of `Intent`. Under #144's handshake, `Message::since` names `MoveQueued` and `EntryPlaying` as `/21`: a `/20` link never carries them, and the page hides the grips while its link speaks `/20`. So a 0.4.0 member stays in the room and cannot move songs. If a dev build ships between two `/21` merges, the PR that lands second adds `audiomosh/22`, as #144 proposed.

### Tests

- Decoding `MoveQueued` and `EntryPlaying` at the frame boundary, with ids that are out of range or gone.
- `NotYours` for a guest who moves a friend's song.
- `EntryPlaying` for the head.
- `UnknownQueueEntry` after a crossing `Skip`.
- A property test: an owner's move keeps every slot's owner, and a host's move keeps the queue's entries.

## Open for the owner

Queues in Elected: may a queue with songs win the vote and play its owner's songs, as in Open? The owner has not said. The prototype's "Can win" shows it. It would be a third rule change, under the same step if it lands in time.

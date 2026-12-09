# Source cards: the layout and the rule changes behind the owner's calls

`index.html` is the prototype. This file writes up the layout the owner asked for on 2026-12-08 and the two room rules it needs, so the build can follow. Playing a friend's queue in Open mode is built in this PR and changes no wire format. Moving a song changes `mosh-core` and rides one protocol step, `audiomosh/21`, which #144 claimed and shares with #151.

## The layout

The owner's edits of 2026-12-08, as the prototype draws them:

- **Your audio moves to the top bar.** "The audio selection for the app should likely live in the top bar as a more dynamic bar instead of on the stage space." One bar shows the share, its song, and what the hand-off holds ("Cider paused while Bo is on stage"), with Stop beside it. Its chevron unfolds the rest of today's Your audio card: Show what's playing, "When someone else takes the stage", and Share for another source. Not sharing, the bar is the Share button. It unfolds by itself when it has news, such as the hand-off note on the first share.
- **Queue bar A.** "i like the queue bar with the dropdown." One row under the stage. Its Queue button opens the list over the cards.
- **Ready to play runs under the stage.** "ready to play might actually be better served under the stage so we can spread the information out across the row and it opens up opportunity for hidden fold mechanics." Then, after the owner saw the grid: "extend this down one source per row. spead the card information across the wider card body in the row". So Ready to play is a list, one source per row, in member order. Each row runs the full width, in fixed columns so the rows line up like a table:
  - who: the alien, the name, and the app or "Queue";
  - the cover, the title and the artist (a queue's first song and its length);
  - a queue's song count and total length, and its next two songs inline;
  - the mode's mark: the voters and their bar, the turn number, the place in the queue, or the seat;
  - the state: On stage, Next, Live or Paused;
  - the buttons, in two fixed columns: play (take, vote or join), then a queue's chevron.

  Round 4, the owner: "I don't like this order for it looks a bit awkward in sequence." So the play button always sits in its own column and the chevron in the next, and a row with no chevron keeps that column empty. Every play button, every chevron and every state chip lines up down the list, at every width. Multi's labels need a wider play column (120 px) for "Stage full", and Elected's needs 94 px below 720 px for the count beside the button.

  A row needs no fold for its basics. Round 3, the owner: "its not showing the 4 tracks below the fold. There is no fold for my own queue". So every queue with two or more songs has a chevron, your own included, and the open fold lists every song in order: its place, title and length, with the first marked "up first" or "playing". Closed, the row keeps its inline "Then …" preview. The place is the song's turn in the room's queue in Queue mode, and its place in its owner's queue otherwise.

  Your own fold carries your tools: a grip to reorder (drag, or Space and the arrow keys), effects, and remove. A move in a fold stays among that member's own places, because the fold shows no one else's songs. In Queue mode the host may also reorder a friend's songs in their fold; the host's moves across members stay in the queue bar's dropdown, which shows every song. The fold and the dropdown never show the same grips at once: opening one closes the other. The chevron keeps the focus and says `aria-expanded`; after a remove the focus moves to the next song's Remove, or to the row's first button when the fold closes. Below 1000 px the inline songs drop and the count stays. Below 720 px a row takes two lines: who, the mark and the state on the first, the song and the count on the second, with the buttons on the right of both. The list's chevron still folds it to a strip of pucks: a cover, an alien, a name, the mode's mark and its one button. A click on a puck unfolds the list and marks its row. Below 720 px the list starts folded.
- **Everyone here goes into the top bar.** "'everyone here' is nice but should maybe be hidden in the top bar with a little emoticon that unfolds to show the same info." An alien button with the count opens the same list, with the Host, You, Next host and Reconnecting marks and the host's actions. An amber dot means someone is reconnecting. #153 asked about a live region for what members say: the chat bar owns it, because the popover is closed most of the time.
- **The mode switch collapses.** "consolidate the mode selection to collapse and be slick." The host gets one chip, such as "Round robin · 30 s", that opens the modes with their rules and the turn length. Everyone else gets the chip as a label, with the rule in its tooltip. The open chip groups the modes: Open, Elected, Round robin and Queue under "One at a time", and #151's Multi alone under "Everyone at once". #147 builds the chip from `MODE_LABEL`, and #151 adds `multi` to it. Under Round robin the chip holds the turn controls of the "Round robin turns that follow the song" session, in a slot this file keeps for them.
- **Multi (#151) on the cards.** On your own share or queue the card's one button is Join, Swap in when your other source holds your seat, Leave once seated, or Stage full, disabled. A friend's seated card shows On stage and has no button. Your audio's bar says "Seat 2 of 4", offers Join, or says "Stage full". Everyone here marks each seated member. The card takes its action as a prop, `{ kind: "take" | "vote" | "join" | "swap" | "leave" | "full" }`, so #151 passes `store.joinStage` and `store.leaveStage` without touching the card's markup.
- **Solo and Mix leave the cards,** because listening is now the host's call (#151). The chat box goes to the status bar (#153).

Every control keeps its accessible name, and each popover keeps a plain keyboard path: Enter or Space opens it, Tab walks it, and Escape closes it and returns the focus to its button. The fold lasts for the session, so no persisted file changes.

### What the build touches

`Header.svelte` (the chip, the bar, the alien), `YourAudio.svelte` (it becomes the bar and its panel; #149 shortens its hand-off note first), `Members.svelte` (the popover), `SourceRow.svelte` (the row and the puck), a new list component, `QueuePanel.svelte` (bar A), `Room.svelte` (one column), and the verify skill's shots. Below 720 px the bar renders after the header's buttons rather than by CSS `order`, so Tab follows the eye.

## Round robin turns

The owner asked for turns that end with the song, for swap patterns such as ABAB, ABBA and AAABBB, and for cadences set in Settings. #154 ("Round robin turns that follow the song") owns those rules, including the earlier "Round robin plays a member's queue on their turn". Its spec is `docs/design/proposals/round-robin-turns/README.md` on its branch. This proposal keeps only the page's side:

- Turns go by member, and `ModeView::RoundRobin` sends `order` (member indices), `at`, `next`, `skipped`, `song`, `songsLeft`, `turnLeftMs` and `overtime`. Both of a member's cards carry the member's number. `nextSource` names the card that plays first on the next turn, so the page puts Next on it without repeating #154's queue-first rule. "song 2 of 3" goes on the stage's card.
- In Round robin the row's header line hosts #154's `TurnStrip.svelte`: this round's turns with the one on stage marked and the skipped ones struck, then the next round faded. It sits beside the line "Round 3 · Cy's turn, song 2 of 3 · Next: Eli" and wraps under it when the row is narrow. "Skipped · nothing to play" shows in the strip, and on a card only if that member still has one.
- With Songs turns the card on stage says "song 2 of 3" and has no draining bar, and the next card says "Next · in 2 songs", then "Next · after this song" on the last song. With Time turns the card keeps the bar and "Next · 0:24", then "Next · after this song" while `overtime`.
- #154 owns the whole sub-row under Round robin in the open mode chip: the order (ABAB, ABBA, Shuffle), "Turn ends after" Songs or Time, a letter preview, "Applies from the next turn", and Pass for the host. The collapsed chip names the order and the turn: "Round robin · ABBA · 2 songs", or "Round robin · ABAB · 30 s" for Time turns. The sub-row is 272 px tall, so the open menu ends at 661 px in an 800 px window; below that height the menu scrolls inside its own `max-height`. Below 1000 px it drops the turn length, and below 720 px it shows the mode's name only; screen readers always hear the whole text.

The prototype fakes one order to show where these sit.

## Playing a friend's queue

Round 4, the owner: "why are the other playlists not able to be played on open?" Before this PR, `TakeStage` of another member's queue got `NotYours`. Now every queue row in Open mode has a play button, named "Put Cy's queue on stage" on a friend's and "Take the stage with your queue" on your own.

- **The rule.** In Open mode any member may `TakeStage` any member's queue while it has songs and its owner is here. An empty queue, or one whose owner is away, gets `UnknownStream`. The button is off for an away owner, titled "Cy is away".
- **Who starts it.** The owner's app, as when the owner takes the stage with their own queue: its queue task plays the owner's first song whenever the stage is the owner's queue, whoever put it there. 0.4.0 does the same, so a 0.4.0 owner's queue starts too. The row and the stage say "Starting…" until the owner's app publishes the queue source.
- **When it does not start.** The host gives the owner's app 5 s (`START_WAIT_MS`). The host keeps the wait beside the room state, on its own clock, and never sends it. When it runs out, the stage goes back to what held it before the pick while that is still live, and a stage that was free to claim stays free. The member who picked gets the toast "That queue could not start." (`Rejected(UnknownStream)` for the queue). Going back beats moving to the lowest live share: the room hears what it heard before the pick.
- **No wire change.** The room state keeps its shape and no message changes, so 0.4.0 peers stay in the room. A 0.4.0 host still answers `NotYours`, which the picker sees as a toast.
- **Elected and round robin are separate.** Elected's open question below, and #154's rules for turns, do not change.

The prototype shows it: pick Cy's or Fen's queue in Open mode. `?nostart=2&startwait=1` makes Cy's app miss the start, and `?away=2` marks Cy away.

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

## Queues in Elected

The owner, asked whether a queue may win the vote: "yes. If the queue runs out move to the second most and so on, if no queue the votes are not worth anything."

- **Votes.** In Elected a member may `Vote` for any member's queue with songs, as for a live share. Every queue row shows its count and a vote button, named "Vote for Cy's queue".
- **Winning.** A queue with songs can win the plurality, with today's tie rules. Its owner's app plays it as in Open: `current_track` in Elected becomes the owner's first song while their queue holds the stage.
- **Running out.** A vote for an empty queue counts for nothing, so when the winning queue runs out the stage falls to the next most voted source that can play, and so on. The vote stays while its owner is in the room, and counts again once they queue songs. So a queue that refills can take the stage back.
- **A queue that does not start.** The host's 5 s wait from Open covers Elected too. In Elected it clears the votes for that queue, so the stage falls to the next most voted, and the member whose vote put the queue on stage gets "That queue could not start."

The prototype shows it: in Elected, press **Friends vote for Cy's queue**, **Cy's queue runs out**, then **Cy queues a song**.

### Wire and versions

This rule rides `audiomosh/21`. A 0.4.0 guest refuses a room state that holds a vote for an unpublished stream, or an Elected stage on an unpublished queue (`validate_state`). A queue sits unpublished until it wins, and its votes stay while it is empty. #144's handshake drops whole messages a link's version lacks. The host also sends a `/20` link the room state without what 0.4.0 refuses (`wire::state_for`): votes for unpublished queues become no vote, and an Elected stage on an unpublished queue becomes an empty stage until the queue starts. 0.4.0's `current_track` plays nothing in Elected, so the host refuses a vote for the queue of a member whose link speaks `/20` (`UnknownStream`).

### What the build changed

`room.rs` (`Vote`, the stale-vote rule in `repair`, the tally in `elect`, `current_track`, `Skip`), `wire.rs` (`validate_state` for `/21`, and the `/20` view of the state), `host.rs` (the vote check by version, and the start wait on any move of the stage), `spotlight.ts` (`queueRow` in Elected), `SourceRow.svelte`, and ARCHITECTURE.md's Elected rule. It builds on #144's handshake, so this PR stacks on #144.

### Tests

- A queue with songs wins the vote, and its owner's first song is the current track.
- The winning queue runs out: the stage falls to the second most voted, then the third.
- A vote for an empty queue is left out of the tally, and is still there.
- That vote counts again once its owner queues a song.
- A vote for a queue goes when its owner leaves, and counts for nothing while they are away.
- A queue that does not start in Elected loses its votes.
- A property test: every state the reducer makes, in its `/20` view, passes 0.4.0's checks.
- An engine test: two votes put a guest's queue on stage in Elected, the guest's app plays it, and the share with one vote takes the stage when it runs out.

# Round robin turns that follow the song

The owner asked on 2026-12-08: "can you add a feature to the round robin that switches after the song playing (queue or open) finishes and then it swaps to a differnt person. Include differerent swap patterns and cadences that we can set in the settings (ABBA AAABBB, stuff like that)".

On 2026-12-09, after the first prototype, they asked for a sequencer: "Could we make it so that the user is basically given the option to 'sequence' the round robin, This opens a menu to let the user drag the tiles like this into a sequence like a beatmachine. they can then set multipliers for how many slots that portion of the sequence is taking up. have it generate the sequence letters so the user can know what scheme they're making. I really like the symbols for showing how the last pattern played out, could we include those as the sequence is going?"

Today a round robin turn is a timer. Every `turn_ms` the stage moves to the next member in `MemberIdx` order, even mid-song. In this design the host builds a sequence of member tiles, each tile plays a number of songs, and the stage moves when those songs end. Everyone sees the sequence as letters, and each slot gets a mark as it plays.

This folder is a proposal. Nothing here is built yet.

**The prototype.** Open `index.html` in a browser. Its dashed top bar sets 2 to 6 members, who views the room (the host, a member, or a member on 0.4.0), the theme and the motion. The bar and the status line show the owner's picks (questions 14 to 16). Its event buttons end, skip or pause a song, stop a share, empty a queue, add or remove a member, drop a connection, pass a turn, and move the clock. The room, the mode chip's menu, the sequencer, Settings (the gear) and the timeline follow the rules below. The timeline keeps every round so a reviewer can follow a session; the app shows this round in Ready to play and keeps the 3 before it in the sequencer. `shots/` holds its screenshots and a tour. Every member, song and artist in it is made up.

## Words

- A **slot** is one song, or one stretch of time when the host picks time slots.
- A **block** is one member's tile in the sequence, with a count of slots, ×1 to ×9. A **turn** is one block playing.
- The **sequence** is the row of blocks the host builds. Its **letters** spell it: A×3, B×1, C×2 is "AAA B CC".
- A **round** is one pass through the sequence. Then the sequence starts again.
- A member is **ready** when they have a song in their queue or a live share, and their connection is up.

Members are lettered by join order: A joined first, then B, then C.

## The sequence

The host drags member tiles into a row, as on a step sequencer, and sets each tile's count. A member can have several blocks: "AA B A C" gives A two turns a round. The row holds at most 64 slots in all, and the letters show beside it as the host edits.

**Presets** fill the row. The host can then edit it.

| Preset | Fills the row with | 3 members, ×1 | 3 members, ×2 |
|---|---|---|---|
| **In turn** (ABAB) | each member once, in join order | A B C | AA BB CC |
| **Snake** (ABBA) | join order, then the same reversed | A B C C B A | AA BB CC CC BB AA |
| **Shuffle** | In turn, with "Shuffle each round" on | A B C, in a new order each round | AA BB CC, in a new order each round |

Choosing a preset also sets the switch below: In turn and Snake turn it off, Shuffle turns it on.

A preset never leaves a member out to fit 64 slots. It lowers its count to the largest that fits: Snake for 6 members at ×9 plays ×5, 60 slots, and the editor says "×5 each, the most that fits 64 slots". The count's + stops there. When friends join past the fit, the count drops at the next rebuild. The host's count is kept, so it comes back when the room shrinks again.

A preset **follows the room** until the host edits a tile. While it follows, the row is rebuilt from the members in the room at the start of each round, so a friend who joins gets their place in both halves of a Snake. The preset's count, "each ×2", keeps it following. Any edit to a tile makes the sequence **Custom**, which stays as the host made it. The editor names which one it is: "Snake · follows the room" or "Custom".

**Shuffle each round** is a switch, not a sequence. A fixed row cannot say "a new order every round", so the switch plays the row's blocks in a new random order each round, each keeping its count. It works on any sequence, Custom included. The block that ended the last round never starts the next one when another member's block could. The order is drawn from a seed the host draws once and the round number, so a new host continues the same rounds. The editor shows the row as the host wrote it, and the live lanes show the order each round drew.

Not proposed: **Fewest songs first**, where the member who has played the fewest songs goes next. A Custom sequence can already give a late friend more slots. And that order changes whenever a song is skipped, so nobody could tell who is next.

## Slots

- **Songs** (the default): a block of ×3 plays 3 songs.
- **Time**: each slot is a stretch of 10 seconds to 60 minutes. A block of ×3 with 1-minute slots plays 3 minutes. When the time is up, the song that plays finishes first, then the stage moves. "Cut the song when time is up" turns that off. In turn, ×1, 30-second slots and the cut give exactly today's turns. A queued song that a cut stops stays first in its owner's queue and starts over on their next turn.

**The long-song limit.** A song that has played for **10 minutes** ends the block there, so a 40-minute mix gives up the stage after 10 minutes. It does not count the mix as several songs. The limit is a setting, "A long song ends after": 5, 8, 10, 15, 20 or 30 minutes. It applies to song slots, and to any song in time slots while the cut is off.

A share that tells the room no song, such as "Everything", a device, or a player that reports nothing, counts one song every **4 minutes**. Time slots treat it as today: the stage moves when the time is up.

## When a song is over

The host decides. It counts a song once.

| Source on stage | The song is over when |
|---|---|
| A song from the member's queue | Its owner sends `TrackEnded`, anyone presses Skip, or its owner or the host removes it. Each play of a repeating song counts as one song. |
| A live share with song progress (#144) | The progress reaches the end, plus 0.25 s for the audio still on its way. A song change that comes sooner is a skip and ends it then. A song that starts over in the player's repeat counts again. |
| A live share with only the song's title (no progress) | The title or the artist changes. |
| A share with no song | Every 4 minutes. |

Pressing Next on the player, from the player itself or from the room's media keys, changes the song, so it counts as a skip.

## When a turn ends

A turn, one block playing, ends at the first of these:

1. Its slots are over: its songs, or its time and then the song that plays.
2. A song has played for the long-song limit, or the time is up and the cut is on.
3. The stage's player has been paused for **30 seconds**. The stage hand-off plays a member's player when their turn starts, so a pause that lasts is the member's own.
4. The member has nothing left to play. When their queue runs out, their live share plays the rest of the block, and a member with neither passes the turn at once.
5. The member stops their share, leaves, or their connection drops.
6. The member on turn, or the host, presses **Pass**. A queued song that Pass stops stays first in its owner's queue and starts over on their next turn, as with the cut.

A turn plays the member's queue first while it has songs, then their first live share. A member who queues during their own turn gets the new song in the same turn, if the block has slots left.

## Marks

Each slot gets a mark when it ends. The marks are the symbols of the first prototype's timeline, which the owner liked:

| Mark | Means |
|---|---|
| ✓ | The song ended. |
| ⏭ | The song was skipped. |
| ⦸ | The member was skipped: nothing to play, or away. |
| ⏸ | The player stayed paused 30 s. |
| ✂ | Cut when the time was up. |
| ⌛ | Cut at the long-song limit. |
| ⇥ | Passed. |
| ⏹ | The share stopped. |
| ⚡ | The connection dropped. |
| ⏏ | The member left. |

When a turn ends early, its remaining slots take the mark of what ended it: A×3 with one song and then Pass reads ✓ ⇥ ⇥.

With time slots, each slot gets ✓ as its time passes, or ⏭ when a skip happened in it. After the time is up, the last slot stays Now while the song finishes, and gets ✂ when the cut ends it. The slot that plays shows **Now** and pulses, with a still outline under reduced motion. The slots still to come are blank. Ready to play shows this round only. The sequencer keeps the 3 rounds before it, each in a lane with its marks, so the host sees how the last patterns played out.

## Who goes next

- The next block in this round's order. When its member is not ready, the block is marked ⦸ and skipped, and the member keeps their blocks for the next round.
- When the round runs out, the next round starts: the row again, rebuilt if a preset follows the room, and shuffled if the switch is on.
- When nobody in the sequence is ready, the stage stays empty. The first of them to share or queue starts a turn.

## Members who join, leave, drop or sit out

- **Joining.** While a preset follows the room, the new member gets a block at the end of this round with the preset's count, cut to the slots left of 64, and their places from the next round's rebuild. When this round is already full, they play from the next round. In a Custom sequence, a block ×1 goes at the end of the sequence, so they play before this round ends and in every round after. The host can move it, change it or remove it. When the sequence is full at 64 slots, the new member waits outside it, and the host's editor says so.
- **Sitting out.** A member the host takes out of the sequence gets no turns until the host adds them back. Their rows in Ready to play say "Not in the sequence". The editor's tray lists them first.
- **Leaving.** The member's blocks leave the sequence at once, because the room gives a member's index to the next friend who joins. In this round and the 3 kept before it, their slots turn grey with no name. The slots they played keep their marks, and the slots they had still to play get ⏏. When it was their turn, the next block starts at once.
- **A dropped connection.** The member is away, as today. Their blocks are marked ⦸ while away, and they keep them. If they come back before their block, they play.
- **An empty sequence.** The editor does not save an empty row: Save stays off with "Add at least one member." When every member in the sequence leaves, the sequence goes back to In turn with the members in the room, and the host gets a toast.
- **A new host.** The new host keeps the sequence, the round, its order, the turn, and the marks of this round and the 3 before it. The turn's clock restarts, as `promote` restarts it today, because the old deadline was on the old host's clock.

## The sequencer

The host opens it with **Sequence** in the Ready to play header. It edits this room's sequence. A saved change plays from the next round, so the round on stage keeps its order and marks, and Pass ends a turn now when the host wants it sooner. The chip shows the saved sequence at once, and the status line adds "The saved sequence plays from the next round."

From the top:

1. The letters, large and live: "AAA B CC D · 7 of 64 slots".
2. The presets (In turn, Snake, Shuffle), "each ×2" while a preset follows the room, and the "Shuffle each round" switch.
3. **Slots:** Songs or Time with its length, "Cut the song when time is up" under Time, and "A long song ends after" with Songs, and with Time while the cut is off. They save with the sequence and play from the next round.
4. The tray: one tile per member, avatar and letter, with members outside the sequence first. A click or Enter adds a block ×1 at the end. A tile can also be dragged into the row at any place.
5. The row, drawn as a step sequencer: bars of 16 slots, at most 4 bars. Each block spans its slots and carries a grip, the avatar and letter, its count with − and +, and a remove button. Those small buttons are for the mouse and stay out of the Tab order; the keys below do the same.
6. Lanes under the row, read-only: **This round**, in the order it plays, with its marks and Now, then the 3 rounds before it, newest first, each with its marks. Only the sequencer shows the letters and the past rounds.
7. "Changes play from the next round.", Cancel and Save.

**Keyboard and screen readers.** Every block is a button in a list named "Sequence". Space picks a block up, the arrow keys move it, Space drops it, and Escape puts it back. + and − change its count, and Delete removes it. Each move is announced: "Picked up Cy, 2 songs, place 3 of 5.", "Cy, place 4 of 5.", "Dropped Cy at place 4 of 5." Each slot in the lanes reads its member, place and state: "Slot 5 of 9, Cy, passed." The editor is a modal dialog that keeps focus inside, closes on Escape and gives focus back to the Sequence button.

## Where the host sets it

- **Settings, Rooms, Hosting** (#148, layout A) holds the defaults for rooms the member hosts. The sequencer's Slots row sets the same things for one room. It holds the mode, and under Round robin: the preset a room starts with, its count, slots by song or by time, "Cut the song when time is up", the long-song limit, and the letters the preset gives 4 members. A Custom sequence belongs to one room, because it names that room's members, so Settings keeps only the preset.
- **The room's mode chip** (#147) opens the mode menu, which only picks a mode: Round robin is one row with its line and the check, like the others. The owner asked on 2026-12-09 that the menu stay clean.
- **The Ready to play header** holds the rest: the status line, **Sequence** and **Pass** at its right, and the round bar under them. Sequence is the host's alone and opens the sequencer. Pass shows for the member on turn and the host, and nowhere else: the stage card keeps only Skip.
- **Everyone else** gets the chip as a label, whose popover says the rule in one sentence, and the same header without Sequence.

## What everyone sees

- **The mode chip:** "Round robin · ABAB · 1 song", "Round robin · ABBA · 2 songs", "Round robin · Shuffle · 1 song", "Round robin · ABAB · 30 s", or, for a Custom sequence, its letters while they fit 14 characters, "Round robin · AAA B CC A D", else "Round robin · Custom". The owner likes the scheme beside the mode. Clicking the chip opens the mode menu, never the sequencer, so the chip keeps one job.
- **Ready to play** (#147's list, one source per row): its header holds the status line, Sequence for the host and Pass for whoever may pass, and under them the round bar. Each row's mark column shows when the member plays this round, "Turn 3", or "Turns 2, 5" for a member with two blocks. The count skips the blocks of members who left. The rows stay in member order, and the marks show the pattern. Both rows of a member with a queue and a share carry the same turns. The state column says "song 2 of 3" on the row on stage, and "Next · after this song" or "Next · in 2 songs" on the row that plays first on the next turn: the queue if it has songs, else the first share. "Not in the sequence" marks a member who sits out.
- **The status line** keeps every word of "Round 3 · Cy's turn, song 2 of 3 · Next: Eli" and dresses it (the owner's pick B): a Round badge, then a **Now** pill with the member's alien in their colour, "Cy's turn", "song 2 of 3" and one pip per slot of the turn, filled as its songs end, with the song on stage ringed, or a thin bar of the turn's time with time slots; then a **Next** pill with the next member's alien and name. It stays on one line: a name past 8em ends in an ellipsis, and when the line is still too long, the saved-sequence note and then Next's name give way first. Screen readers hear it as one sentence.
- **The header's layout** is a grid, so its height never depends on this turn's words or on whether Pass shows: "Ready to play", the count, the status line, then Sequence and Pass on one row at 900 px and wider; below 900 px the status line takes a row of its own under them. Each row keeps its height while songs end, turns pass, and Pass comes and goes.
- **The round bar** under the header: this round's slots in play order, 2 to 64, in one row of fixed width (the owner's pick), so the segments narrow as the round grows and the header keeps its height. Each slot is a tile with a 1 px gap the card shows through (the owner's pick: "the lines as they are be the gaps"). At the app's 640 px minimum a slot is about 9 px wide, and all 63 gaps show at 1× and 2×. Each segment takes its member's alien colour. A played slot fills solid with its mark's symbol, the slot on stage pulses with the stage symbol, and the slots to come are faint. A member who left turns grey. It shows no letters and no avatars: the letters stay in the sequencer, and the scheme on the chip. The bar is a group named for the round, "Round 4, 64 slots, slot 1 of 64, Ada now, Bo next.", with a list per row and words for every slot: "Slot 5 of 9, Cy, passed."
- **The stage card:** "Cy's turn · song 2 of 3". With time slots, the time left in the turn, then "Next · after this song" once the time is up and the song finishes.
- **A toast** to the member whose turn starts: "Your turn: your queue plays now." or "Your turn: Spotify is on stage."

## In `mosh-core`

A new module, `turns.rs`, holds the rules as a small state machine. `room.rs` calls it where it calls `rr_next` today. Time is `now_ms`, and the random value is an argument.

```rust
pub struct Block { pub member: MemberIdx, pub slots: u8 }   // 1 to MAX_BLOCK_SLOTS
pub enum Preset { InTurn, Snake }
pub struct Sequence {
	pub blocks: Vec<Block>,          // at most MAX_SEQUENCE_SLOTS slots in all
	pub follows: Option<Preset>,     // Some while unedited: rebuilt from the room at each round's start
	pub each: u8,                    // the preset's count, 1 to MAX_BLOCK_SLOTS
	pub shuffle: bool,               // play the blocks in a new order each round
}
pub enum Slot { Song, Time { ms: u64, cut: bool } }   // MIN_TURN_MS to MAX_TURN_MS
pub struct TurnRule { pub sequence: Sequence, pub slot: Slot, pub long_song_ms: u32 }   // 5 to 30 minutes
pub enum Mark { Ended, Skipped, Absent, Paused, Cut, Limit, Passed, Stopped, Dropped, Left }
pub struct Played { pub member: Option<MemberIdx>, pub slots: u8, pub marks: Vec<Mark> }   // a block as it plays; None once its member left
pub struct Turns {
	pub rule: TurnRule,
	pub seed: u64,          // the host's random value for Shuffle, drawn when it sets the rule
	pub round: u32,         // rounds since round robin started, shown as "Round 3"
	pub now: Vec<Played>,   // this round's blocks in play order, with their marks so far
	pub at: u8,             // the block in `now` on stage
	pub past: Vec<Vec<Played>>,  // up to MAX_PAST_ROUNDS (3) rounds before this one, oldest first, for the sequencer
}
pub enum Mode { Open, Elected, RoundRobin { turn_ms: u64, next_at_ms: u64, turns: Turns }, Queue }

pub fn fill(preset: Preset, members: &[MemberIdx], each: u8) -> Vec<Block>;   // lowers `each` for this build only, to the most that fits
pub fn round_blocks(sequence: &Sequence, members: &[MemberIdx], round: u32, seed: u64, last: Option<MemberIdx>) -> Vec<Block>;
pub fn song_over(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool;   // the host saw a song end on stage
pub fn stalled(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool;     // the stage's player stayed paused
pub struct SongWatch;   // the host's view of the song on stage: progress, title, pauses; says when a song is over
```

- `turn_ms` stays the turn's time limit and `next_at_ms` its deadline on the host's clock: the block's slots × the long-song limit for song slots, or × the slot's time, at most 60 minutes. `tick` passes the turn at the deadline, as today.
- `apply` counts `TrackEnded`, `Skip` and `RemoveQueued` for the queue song on stage. `current_track` returns the stage owner's first entry for a queue on stage in round robin, as in Open, so `Skip` works there instead of answering `WrongMode`.
- `SongWatch` is pure. The host's engine feeds it the stage share's `Playing` and #144's `Progress` with `now_ms`, and calls `song_over` or `stalled` when it says so. It reuses #144's progress board and builds no second reader.
- `Intent::SetTurns { rule, seed }` sets the rule, Sequence and all, and enters round robin. Only the host may send it, and its engine draws `seed`. A sequence that the room no longer fits, such as a block for a member who left while the host edited, is trimmed when the next round starts. `Intent::PassTurn` ends the turn, from the member on turn or the host, else `NotYours`. `SetMode(RoundRobin { turn_ms })` stays and means In turn, ×1, time slots of `turn_ms`, cut on: today's turns.
- The app spells the letters (`letters(blocks)`) and runs the editor's drag. Saving sends one `SetTurns`.

Tests:

- Unit tests for each row of the song table, each way a turn ends and its marks, the join, leave, sit-out and away rules, an empty sequence, a saved change mid-round, and a round's end, which keeps the 3 rounds before it.
- A property test: every member in the sequence who stays ready plays all their blocks within one round.
- A property test: a Snake preset in a fixed room gives every member the same number of slots each round.
- A property test: a preset for 1 to 16 members fits 64 slots and gives every member in the room a block.
- A property test: every Shuffle round plays exactly the row's blocks, and no member plays both the last block of a round and the first of the next when another member could start.
- A property test: a turn never holds more songs than its slots, every played slot has one mark, and no turn runs past its deadline by more than one host tick.

## Wire, limits and 0.4.0

The change lands in the shared `audiomosh/21` step: #144 adds the two-ALPN handshake, and #151 the `/20` shapes of `RoomState`.

- On `/21`, `Mode::RoundRobin` carries `turns`, and `Intent` gains `SetTurns` and `PassTurn` at its end.
- Limits, checked when a frame is parsed and added to ARCHITECTURE.md's limits in the build: `MAX_SEQUENCE_SLOTS` is 64 slots in a sequence and in each round; `MAX_BLOCK_SLOTS` is 9 slots a block, and every block holds at least 1; `each` is 1 to 9; a block's member is in the room; a `Played` member is in the room or `None`, and its marks are at most its slots; `at` is at most the length of `now`; `past` holds at most 3 rounds, each checked as `now` is; the slot time and the long-song limit keep their ranges. Anything else refuses the frame.
- 64 and not 32: Snake for 8 members at ×2 needs 32 slots, and In turn for a full room of 16 at ×4 needs 64. A round of 64 blocks ×1 is 321 bytes of postcard and a full sequence 129, so `turns` with 3 kept rounds stays under 1.5 KB of a control frame's 256 KiB.
- On `/20`, the host sends 0.4.0's `Mode::RoundRobin { turn_ms, next_at_ms }`, with `turn_ms` the current turn's time limit. A 0.4.0 member sees a plain round robin and the member on stage. Its room card says "Every 10 min the stage moves to the next member down this list." Its stage follows the host, so only that sentence is off.
- A 0.4.0 member who becomes host runs its own reducer: time turns in member order, with the last `turn_ms`, until a newer host takes over. The newer host starts again from its own Settings.
- A new member who joins a 0.4.0 host reads that host's time turns and shows them as In turn with time slots.

## `settings.json`

New fields only, each with a default, so v0.4.0 reads the file and ignores them. `hostMode` and `turnSec` keep their meaning: `turnSec` is the length of a time slot.

| Field | Values | Default |
|---|---|---|
| `rrPreset` | `"inTurn"`, `"snake"`, `"shuffle"` | `"inTurn"` |
| `rrEach` | 1 to 9 | 1 |
| `rrSlot` | `"song"`, `"time"` | `"song"` |
| `rrLongSongMin` | 5, 8, 10, 15, 20, 30 | 10 |
| `rrCut` | `true`, `false` | `false` |

A file without `rrSlot`, which every older build writes, gets song slots. So a host who saved round robin before gets song turns.

## Coordination

- **#147** keeps the list, the header and the mode chip. This design gives it the round robin parts: the scheme after the mode's name on the chip, each row's turn marks, Next and "Not in the sequence", the status line, Sequence and Pass in the list's header, and `RoundBar.svelte` under it. Its mode menu gets nothing new. The rule "a turn plays the member's queue" moved here from #147. The sequencer is a dialog of its own, opened with Sequence, and the only part that reads `past`.
- **#144** adds `/21` and its handshake first, and its progress board is the song data `SongWatch` reads.
- **#148** owns Settings' layout. The round robin defaults go in its Rooms category, in `HostSettings.svelte`.
- **#151** may add Multi. Round robin's rules stay in `turns.rs`, apart from Multi's.
- **#150** holds `downgrade/fixtures/settings.json`. The new fields go in after it merges.

## For the owner to decide

The sequencer replaces the first round's question 1, letter chips against two choices. The owner left the rest to my picks, so those stand, except where the sequencer changed them: the join rule and time turns, marked below.

1. **Joining:** does a new friend get a block at the end of the sequence on their own, or wait until the host adds them? Pick: on their own, ×1 at the end of a Custom sequence. Before the sequencer, they went last in the round only.
2. **Presets follow the room** until the host edits a tile, so a Snake stays a Snake when friends come and go? Pick: yes.
3. **Shuffle** is a switch that works on any sequence, Custom included? Pick: yes.
4. **The cap:** 64 slots, ×9 at most per block? Pick: 64, not 32, so a full room of 16 fits In turn at ×4.
5. **A saved change** plays from the next round? Pick: yes, with Pass for now.
6. **Time turns** become time slots: a block of ×3 with 1-minute slots plays 3 minutes, and the song finishes unless "Cut the song when time is up" is on? Pick: yes. Before the sequencer, time was a turn length beside the order.
7. **The default:** In turn, ×1, song slots. Pick: yes, unchanged.
8. **A long song or a mix** ends the turn after 10 minutes, 5 to 30 in Settings. Pick: 10 minutes, unchanged.
9. **A share with no song** counts a song every 4 minutes. Pick: unchanged.
10. **A paused player** passes the turn after 30 seconds. Pick: unchanged.
11. **Pass** for the member on turn and the host. Pick: unchanged.
12. **Fewest songs first.** Pick: leave it out, unchanged.
13. **A host who saved round robin before** gets song turns. Pick: unchanged.

The owner's round 4 review (2026-12-09) asked for one bar in place of the strip and the scheme, with options. They picked on 2026-12-09, and kept my picks for questions 1 to 13:

14. **The bar's ticks:** Lines, Gaps, Blocks, Dots or Beats of 4. **Decided: Lines, drawn as 1 px gaps** the card shows through. My pick was Blocks.
15. **The bar's rows:** 1, 2 or 4. **Decided: 1.**
16. **The status line:** A, a compact pill with pips; B, Now and Next pills; C, a sentence with pips; D, a progress ring. **Decided: B.** My pick was A.

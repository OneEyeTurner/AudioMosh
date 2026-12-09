# Round robin turns that follow the song

The owner asked on 2026-12-08: "can you add a feature to the round robin that switches after the song playing (queue or open) finishes and then it swaps to a differnt person. Include differerent swap patterns and cadences that we can set in the settings (ABBA AAABBB, stuff like that)".

Today a round robin turn is a timer. Every `turn_ms` the stage moves to the next member in `MemberIdx` order, even mid-song. This design ends a turn when its songs end, adds three orders and two kinds of turn length, and shows everyone the order of turns. The prototype is `index.html` in this folder, one self-contained page. Every member, song and artist in it is made up.

This folder is a proposal. Nothing here is built yet.

**The prototype.** Open `index.html` in a browser. Its dashed top bar sets 2 to 6 members, who views the room (the host, a member, or a member on 0.4.0), layout A or B for the host's controls, the theme and the motion. Its event buttons end, skip or pause a song, stop a share, empty a queue, add or remove a member, drop a connection, pass a turn, and move the clock. The room, the mode chip's menu, Settings (the gear) and the timeline of turns follow the rules below. `shots/` holds its screenshots and a 22-second tour.

## Words

- A **turn** is one member's time on stage.
- A **round** gives every member with something to play one turn.
- The **order** decides who goes when within a round. The host picks it.
- The **turn length** decides when a turn ends: after a number of songs, or after a time. The host picks it.
- A member is **ready** when they have a song in their queue or a live share, and their connection is up.

Members are lettered by join order in the examples: A joined first, then B, then C.

## Orders

| Order | 1 song a turn, 3 members | 2 members | What it is for |
|---|---|---|---|
| **In turn** (ABAB) | A B C · A B C | A B · A B | The same order every round. Today's order. |
| **Snake** (ABBA) | A B C · C B A | A B · B A | The order reverses each round. The last member of a round goes first in the next, so nobody waits a full round twice. Over two rounds every member gets the same number of turns and the same average place. |
| **Shuffle** | B C A · A C B | B A · B A | A new random order each round. A member never goes twice in a row across a round's end, so with 2 members the first round's order repeats. |

Snake runs the members in join order and reverses it every other round, counted from the round the host picked Snake. A switch to Snake can therefore put the member who just went last first again, as every Snake round's end does.

The next round shows as a plan. A join, a leave or a skip at a round's end can change it, and for Shuffle it is drawn again from the member who went last.

**Songs a turn** multiplies each letter. In turn with 3 songs a turn is AAA BBB CCC, the owner's AAABBB. Snake with 2 songs a turn is AA BB CC · CC BB AA.

Not proposed: **Fewest songs first**, where the member who has played the fewest songs goes next. It mostly helps a friend who joins late, and the join rule below already gives them a turn in the round they join. Its order also changes whenever a song is skipped, so nobody could tell who is next.

## Turn length

- **Songs** (the default): 1 to 9 songs a turn, 1 by default.
- **Time**: 10 seconds to 60 minutes, as today. When the time is up, the song that plays finishes first, then the stage moves. "Cut the song when time is up" turns that off and gives exactly today's turns. A queued song that a cut stops stays first in its owner's queue and starts over on their next turn.

**The long-song limit.** A song that has played for **10 minutes** ends the turn there, so a 40-minute mix gives up the stage after 10 minutes. It does not count the mix as several songs. The limit is a setting, "A long song ends after": 5, 8, 10, 15, 20 or 30 minutes. It applies to Songs, and to Time while the cut is off, where it bounds the song that finishes after the time is up. A Songs turn therefore lasts at most songs × the limit, and Settings shows that product.

A share that tells the room no song, such as "Everything", a device, or a player that reports nothing, counts one song every **4 minutes**. Time turns treat it as today: the stage moves when the time is up.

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

A turn ends at the first of these:

1. Its songs are over: the songs-a-turn count with Songs, or the time and then the song that plays with Time.
2. A song has played for the long-song limit, or the time is up and the cut is on.
3. The stage's player has been paused for **30 seconds**. The stage hand-off plays a member's player when their turn starts, so a pause that lasts is the member's own.
4. The member has nothing left to play. When their queue runs out, their live share plays the rest of the turn on the same count, and a member with neither passes the turn at once.
5. The member stops their share, leaves, or their connection drops.
6. The member on turn, or the host, presses **Pass**. A queued song that Pass stops stays first in its owner's queue and starts over on their next turn, as with the cut.

A turn plays the member's queue first while it has songs, then their first live share. A member who queues during their own turn gets the new song in the same turn, if the turn has songs left.

## Who goes next

- The next ready member in this round's order. A member who is not ready is skipped for this round and keeps their place in the next.
- When the round runs out, the next round starts, in the order the pattern gives the members who are in the room then.
- When nobody is ready, the stage stays empty. The first member to share or queue starts a turn.

## Members who join, leave or drop

- **Joining mid-round.** The new member goes last in this round, so they play before the round ends. From the next round they take the place the order gives them.
- **Leaving.** The member leaves the order. When it was their turn, the next turn starts at once.
- **A dropped connection.** The member is away, as today, and is skipped while away. If they come back before their place in the round, they play.
- **A new host.** The new host keeps the round, the order, the turn and its song count. The turn's clock restarts, as `promote` restarts it today, because the old deadline was on the old host's clock.

## Changing the rules in a room

The host changes the order or the turn length from the room's mode chip. A new turn length applies from the next turn, and a new order from the next round, so the turn on stage and the order everyone sees do not jump. Pass ends a turn now when the host wants it sooner.

## Where the host sets it

- **Settings, Rooms, Hosting** (#148, layout A) holds the defaults for rooms the member hosts: the mode, and under Round robin the order, the turn length, "Cut the song when time is up" for Time, the long-song limit, and a preview of the letters for 4 members.
- **The room's mode chip** (#147) opens the mode menu, 300 px wide. In the sub-row under Round robin the host gets the same controls, a preview with the room's own members, and a Pass button. A change here is for this room only. Settings keeps its defaults.
- **Everyone else** gets the chip as a label, "Round robin · ABBA · 2 songs", and its menu shows the rule in one sentence, read-only.

The prototype shows two layouts for the host's controls behind its switcher:

- **A, letter chips.** One row of chips labelled with letters: ABAB, ABBA, AABB, Shuffle, Timer. AABB opens a songs-a-turn stepper.
- **B, two choices (my pick).** Order: ABAB (in turn), ABBA (snake), Shuffle, each button showing its letters over its name. Turn length: Songs with a stepper, or Time with a field. A strip of letters under them shows the order the choice gives, with the room's avatars.

B wins because order and turn length are separate choices. A gives Snake with 3 songs a turn no chip of its own, and B shows the owner's letters in the strip anyway.

## What everyone sees

- **The mode chip:** "Round robin · ABAB · 1 song", "Round robin · ABBA · 2 songs", "Round robin · Shuffle · 1 song" or "Round robin · ABAB · 30 s". The letters are the owner's, agreed with #147.
- **Ready to play** (#147's list, one source per row since 2026-12-09): its header reads "Round 3 · Cy's turn, song 2 of 3 · Next: Eli", then the turn strip. Each row's mark column shows the member's place in this round, "Turn 3", not their place in the member list, so the rows stay in member order and the marks show the pattern. Both rows of a member with a queue and a share carry the same turn. The state column on the right says "song 2 of 3" on the row on stage, and "Next · after this song" or "Next · in 2 songs" on the row that plays first on the next turn: the queue if it has songs, else the first share. A member skipped this round shows "Skipped · nothing to play" on a row they still have, and in the strip. The prototype draws #147's earlier cards, which carry the same marks.
- **The turn strip** under the row's header: this round's turns as small avatars, the one on stage marked, the past ones dimmed, then the next round, faded. In Snake and Shuffle the strip is how members see the order change.
- **The stage card:** "Cy's turn · song 2 of 3". With Time, the time left in the turn, then "Next · after this song" once the time is up and the song finishes.
- **A toast** to the member whose turn starts: "Your turn: your queue plays now." or "Your turn: Spotify is on stage."

## In `mosh-core`

A new module, `turns.rs`, holds the rules as a small state machine. `room.rs` calls it where it calls `rr_next` today. Time is `now_ms`, and the random value is an argument.

```rust
pub struct TurnRule { pub order: Order, pub length: TurnLength, pub long_song_ms: u32 }   // 5 to 30 minutes
pub enum Order { InTurn, Snake, Shuffle }
pub enum TurnLength {
	Songs { per_turn: u8 },                       // 1 to 9
	Time { turn_ms: u64, cut: bool },             // MIN_TURN_MS to MAX_TURN_MS
}
pub struct Turns {
	pub rule: TurnRule,
	pub seed: u64,              // the host's random value for Shuffle, drawn when it sets the rule
	pub round: u32,             // rounds since round robin started, shown as "Round 3"
	pub since: u32,             // the round the order was picked; Snake reverses when round - since is odd
	pub order: Vec<MemberIdx>,  // this round's turns; a member who joins goes at the end
	pub at: u8,                 // the turn in `order` that holds the stage
	pub songs: u8,              // songs over in this turn
}
pub enum Mode { Open, Elected, RoundRobin { turn_ms: u64, next_at_ms: u64, turns: Turns }, Queue }

pub fn round_order(rule: &TurnRule, members: &[MemberIdx], round: u32, seed: u64, last: Option<MemberIdx>) -> Vec<MemberIdx>;
pub fn song_over(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool;   // the host saw a song end on stage
pub fn stalled(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool;     // the stage's player stayed paused
pub struct SongWatch;   // the host's view of the song on stage: progress, title, pauses; says when a song is over
```

- `turn_ms` stays the turn's time limit and `next_at_ms` its deadline on the host's clock. With Songs the limit is songs a turn × the long-song limit, at most 60 minutes. `tick` passes the turn at the deadline, as today.
- `apply` counts `TrackEnded`, `Skip` and `RemoveQueued` for the queue song on stage. `current_track` returns the stage owner's first entry for a queue on stage in round robin, as in Open, so `Skip` works there instead of answering `WrongMode`.
- `SongWatch` is pure. The host's engine feeds it the stage share's `Playing` and #144's `Progress` with `now_ms`, and calls `song_over` or `stalled` when it says so. It reuses #144's progress board and builds no second reader.
- Shuffle orders round `r` from `seed` and `r`, so a new host continues the same rounds and every member can show the next round.
- `Intent::SetTurns { rule, seed }` sets the rule and enters round robin. Only the host may send it, and its engine draws `seed`. `Intent::PassTurn` ends the turn, from the member on turn or the host, else `NotYours`. `SetMode(RoundRobin { turn_ms })` stays and means Time turns, In turn, as today.

Tests:

- Unit tests for each row of the song table, each way a turn ends, the join, leave and away rules, and a change of rule mid-round.
- A property test: in any room, every member who stays ready gets a turn within one round of becoming ready.
- A property test: with Snake and a fixed room, every member plays the same number of songs over any two whole rounds.
- A property test: every Shuffle round is an order of the ready members, with no member twice in a row across a round's end.
- A property test: a turn never holds more songs than its count, nor runs past its deadline by more than one host tick.

## Wire and 0.4.0

The change lands in the shared `audiomosh/21` step (#144 adds the two-ALPN handshake, #151 the `/20` shapes of `RoomState`).

- On `/21`, `Mode::RoundRobin` carries `turns`, and `Intent` gains `SetTurns` and `PassTurn` at its end. Parse limits: `order` holds at most 16 members, each in the room, none twice; `at` is at most its length; `songs` and `per_turn` are at most 9; the times keep today's ranges.
- On `/20`, the host sends 0.4.0's `Mode::RoundRobin { turn_ms, next_at_ms }`, with `turn_ms` the current turn's time limit. A 0.4.0 member sees round robin and the member on stage, and its room card says "Every 10 min the stage moves to the next member down this list." Its stage follows the host, so only that sentence is off.
- A 0.4.0 member who becomes host runs its own reducer: time turns in member order, with the last `turn_ms`, until a newer host takes over. The newer host starts the rule from its own settings again.
- A new member who joins a 0.4.0 host reads that host's time turns and shows them as Time, In turn.

## `settings.json`

New fields only, each with a default, so v0.4.0 reads the file and ignores them. `hostMode` and `turnSec` keep their meaning: `turnSec` is the Time turn length.

| Field | Values | Default |
|---|---|---|
| `rrOrder` | `"inTurn"`, `"snake"`, `"shuffle"` | `"inTurn"` |
| `rrBy` | `"songs"`, `"time"` | `"songs"` |
| `rrSongs` | 1 to 9 | 1 |
| `rrLongSongMin` | 5, 8, 10, 15, 20, 30 | 10 |
| `rrCut` | `true`, `false` | `false` |

A file without `rrBy`, which every older build writes, gets Songs. So a host who saved round robin before gets song turns.

## Coordination

- **#147** keeps the cards, the row and the mode chip. This design gives it the round robin parts: the controls under Round robin in the chip's menu, each card's place number, Next and Skipped, the row's header line and the turn strip. The rule "a turn plays the member's queue" moved here from #147.
- **#144** adds `/21` and its handshake first, and its progress board is the song data `SongWatch` reads.
- **#148** owns Settings' layout. The round robin defaults go in its Rooms category, in `HostSettings.svelte`.
- **#151** may add Multi. Round robin's rules stay in `turns.rs`, apart from Multi's.
- **#150** holds `downgrade/fixtures/settings.json`. The new fields go in after it merges.

## For the owner to decide

Each question has my pick.

1. **The host's controls:** A, letter chips, or B, order and turn length as two choices with a letter preview? Pick: B.
2. **The default:** Songs, 1 song a turn, In turn? Pick: yes.
3. **A long song or a mix:** is it over after 10 minutes, with 5 to 30 minutes in Settings? Pick: 10 minutes.
4. **A share that shows no song,** such as Everything: does it count a song every 4 minutes? Pick: yes.
5. **A paused player:** does the turn pass after 30 seconds paused? Pick: 30 seconds.
6. **A friend who joins mid-round:** do they go last in this round? Pick: yes.
7. **Time turns:** does the song finish first, with "Cut the song when time is up" for today's turns? Pick: yes.
8. **Pass:** do the member on turn and the host get a Pass button? Pick: yes.
9. **Fewest songs first** as a fourth order? Pick: leave it out.
10. **A host who saved round robin before:** do they get song turns? Pick: yes, it is what the owner asked for.

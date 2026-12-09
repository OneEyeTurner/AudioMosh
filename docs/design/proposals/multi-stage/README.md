# Host listening and a Multi stage

The owner asked on 2026-12-08: "I think that the listening mode should be a host only privilege and exist as a toast to the selected mode for non clients. Solo doesn't really make sense anymore. Mix could be handy but maybe we rename it to 'multi' and let anyone join the stage."

The owner signed off on 2026-12-09: "I like this with multi as a 5th mode." Four seats, a new share takes a free seat, and members see the mode as a chip, as proposed. The owner added two layers of volume:

> "Can we make it so that the stage in multi mode has a double layer volume container. People in the stage get a volume control. That volume is for the mix ON the stage this is shared for everyone. The stage itself has its own level that is for the group of players together that way we can mix what is all together and then set a general level for our listening on device."

[Volume](#volume-the-seat-level-and-your-level) has the design. Nothing is built yet.

The layout follows the owner's call of 2026-12-08, which #147 designs: the room mode becomes one compact control in the header, "Your audio" becomes a compact bar in the header, the member list becomes a header popover, and Ready to play lists the sources under the stage, one per row. This proposal puts Multi inside that mode control, puts Join on those rows, and draws the stage card for a full-width page. #147 drew its side at `230e58f` on its branch, and agreed every text below. The prototype copies #147's stills for those parts, marks them with a dashed amber tag, and draws them only far enough to show where Multi goes.

`index.html` beside it is the prototype: one page with no external requests. Its top bar, which is not part of the app, switches who you are (Ada the host, Bo a member, or Cy on 0.4.0), how many are on stage, motion, theme and width. Its buttons make Eve start a share, make a friend leave the stage or set their seat level, and, when you are not the host, make the host switch modes, set your seat level or take you off the stage. `index.html?tour=1` plays the tour in `shots/tour.webp`. Covers are drawn from numbers and every song is made up.

## The pick

Multi is a fifth room mode. The host picks it in the header's mode chip, in a group of its own below Open, Elected, Round robin and Queue. Up to four members are on stage at once, one seat each, and everyone hears every seat. Solo and Mix go away, and so does the Listen switch on the stage card. A member who is not the host sees the mode as a name, and a toast tells them when the host changes it: "Multi: up to four play at once."

## Options

| | A. Multi is a fifth mode (pick) | B. A Listening choice beside the four modes |
|---|---|---|
| Host's controls | One menu: Open, Elected, Round robin and Queue under "One at a time", Multi under "Everyone at once" | One menu with two parts: Listening (Stage or Multi) on top, then the four modes |
| New rules | One set: who sits in Multi | Four sets: how each mode fills four seats |
| Open | Multi is Open with four seats | Anyone joins, up to four |
| Elected | Not combined | The four most-voted shares play. With one vote each, any share that gets a vote plays |
| Round robin | Not combined | Seats rotate only when more than four members share. With four or fewer, everyone plays and nothing turns |
| Queue | Not combined. Queues are personal in Multi, as in Open | The queue's head takes one seat, live shares join the other three |
| Settings' start mode | Needs a new field, because `hostMode` must not gain a value 0.4.0 cannot read | Same |

A wins, and the owner picked it on 2026-12-09. Elected and Round robin each pick one stream, so with four seats they mostly let everyone play, and the rules read as noise for rooms of two to eight. Queue plus Multi is the one combination with a use, a playlist with friends layered over it, and a member gets the same in A by joining with a queue next to the live shares. B doubles the rules and the tests for that one case.

## The host's mode control and the toast

- #147's mode chip is a button in the header: the mode's icon and name, "Multi ▾", which a screen reader hears as "Room mode: Multi". It opens a menu. Each item is the mode's icon, name and rule. The four modes sit in a group headed "One at a time" and Multi in one headed "Everyone at once", so the menu says what Multi changes before the host picks it. No confirm: switching in adds nothing to the stage, and switching out keeps the first seat.
- Other members see the same face as a label with no menu. Its tooltip, and its screen-reader text, is the mode's rule.
- The rules live in one map beside the mode names, `MODE_RULE` in #147's chip. The menu, the tooltip and the toast all read it.
- When the mode changes, every member but the host gets an info toast, gone after 7 s like other info toasts. Its text is the mode's name and rule:
  - "Open: anyone puts a share on stage."
  - "Elected: the most votes hold the stage."
  - "Round robin: each member plays in turn."
  - "Queue: queued songs play in turn, one each."
  - "Multi: up to four play at once."
- A screen reader hears the toast once, through the room's one live region. #153 proposes that region in its status bar. The toast itself is not a live region.
- A member with a live share or queued tracks gets the Multi toast with a **Join with Spotify** button (the share's label, else "your queue") while a seat is free. A toast with a button stays until it is used, dismissed, or the seat fills, like the spotlight toast.

## Multi's rules

- **Seats.** At most `MAX_STAGE` (4) streams are on stage, one per member, in the order they joined. The first seat keeps the stage when the host switches to another mode, and its cover colors the room.
- **Join.** `TakeStage(key)` with a member's own live share, or its own queue while it has tracks. A member with a seat swaps it in place. A fifth member gets `StageFull`. Another member's stream gets `WrongMode`: in Multi everyone joins with their own audio.
- **A new share joins on its own** when its member has no seat and a seat is free, as an Open stage goes to a friend who starts sharing in an empty room. A share that is already live never jumps on.
- **Leave.** `LeaveStage(key)` from the seat's member, or from the host for any seat. Stopping the share, a queue that runs out, or leaving the room also frees the seat. A freed seat stays free. Members who could join get the toast "A seat on stage is free." with **Join with …**, except the member who left.
- **Switching modes.** Into Multi, the stream on stage takes the first seat, and a queue on stage plays on. Out of Multi, the first seat stays and the new mode's rules run from it: Open keeps it, Elected keeps it until votes say otherwise, Round robin keeps a live share, and Queue follows its head with a live first seat as the fallback. The other seats leave the stage.
- **Queues.** A queue is personal in Multi, as in Open. A seated queue plays its owner's tracks in order, so up to four tracks play at once, one per seated queue. `Skip(id)` ends any track that plays, and `TrackEnded` ends the sender's own. The room-wide rounds of Queue mode apply only in Queue mode, and `Enqueue` works in every mode.
- **Away members** keep their seat for the 20 s grace, as the stage stays on an away member today.
- **Hand-off.** A share with no seat counts as off stage while another seat plays, so "When someone else takes the stage" pauses or mutes it as today.

## What everyone hears

Every member hears every seat, except its own live share. A member's own queue is the one exception, as today (`StreamKey::audible_to`). The subscription set is the stage, so nothing changes on the wire for it, and the host still forwards what each member subscribes to.

## Volume: the seat level and your level

In Multi the stage card is a container with two layers. Inside it, the **Stage mix** holds the seats, and each seat has a **seat level** that everyone shares. On the card around it sits **Your level**, which turns the whole mix up or down on your device only.

| | Seat level | Your level |
|---|---|---|
| How many | One per seat | One per listener |
| Who hears it | Everyone: it sets the mix | Only you |
| Who sets it | The seat's member, and the host | You |
| Range | 0 to 100%, starting at 100% | 0 to 200%, starting at the Starting volume setting, as today |
| Where it lives | `RoomState`, relayed by the host | The listener's session, never on the wire |
| Label | "Seat level · everyone hears this" (on your own share: "everyone else hears this") | "Your level · Only you, on this device" |

- **Who may set a seat level.** The owner said "People in the stage get a volume control", so a seat's member sets its own. The host may set any seat's level, as it may take any seat off. Others see the slider disabled, with "Name or the host sets this level" as its tooltip. When the host sets someone's level, the seat shows "Set by Ada" until its member sets it again.
- **What a seat keeps.** Swap in keeps the seat, its number and its level. Leaving drops the level, and a new seat starts at 100%. Out of Multi, the seat that stays goes back to 100%, and the stage plays at each listener's own volume as today.
- **Why seat levels only cut.** Four seats at 100% already sum past full scale, and a seat set above its source would clip sooner. So a seat level runs 0 to 100%, and the listener's mix goes through a peak limiter. To bring a quiet seat forward, turn the others down and raise your level.
- **What a listener plays.** Each seat it hears, times the seat's level, times its own level, summed, then the limiter. A gain change ramps over 20 ms. A member's own live share is not played back to it, but its level still sets what everyone else hears.
- **Dragging.** The app sends a seat level at most every 100 ms while the slider moves, then once on release. The host runs each through the reducer and sends the new state, so every member's slider follows.
- **No private volume per seat.** Today's per-stream volume does not apply in Multi. A second, private slider beside each shared one would make it unclear which one moves the mix, and the owner asked for one shared mix. Your level covers "too loud for me". A listener who wants one seat quieter asks its member or the host. Outside Multi, the stage keeps today's per-stream volume.
- **0.4.0.** Seat levels do not reach a 0.4.0 member. It plays each source at its own volume, as today.

## The stage card

The stage card spans the page above the row of source cards. It keeps its height for one seat, and grows for more.

- **One seat.** Today's card: the cover, the title, the owner, the bars, the stage bar. A strip below it says "3 free seats" with **Join** for a member who could join.
- **Two seats.** Two columns, each a tile with an 84 px cover.
- **Three or four seats.** One row of three or four tiles with a 60 px cover when the card is at least 860 px wide, else a 2 by 2 grid.
- **Under 520 px of card width,** the tiles stack as rows.
- **Each tile** has its cover, or its owner's alien when there is no cover, the title, the owner, a Live or Queued badge, its own bars, its seat level, the heart, the media keys and Skip where `can` allows them, and **Leave** for its owner and the host. #144's progress line goes under a tile's title.
- **The heading** reads "Stage" with a chip, "Multi · 2 of 4", and Your level sits at its right. Under it, the cyan Stage mix box holds the seats and the free-seat strip. Under 520 px Your level takes its own row.
- **Empty.** "Nothing on stage" and "Multi: up to 4 play at once. Join with your audio."
- **Motion.** A tile that joins grows in over 180 ms and one that leaves shrinks out. With reduced motion the tiles appear and go at once, and the new tile gets an outline for 1.5 s.

## Joining from the row and the header

In #147's Ready to play list, one source per row with its button pinned right, Multi gives a member's own share or queue a **Join** button, which becomes **Leave** with an "On stage" badge once seated. A member's other card reads **Swap in** while it holds a seat. With four seats taken it reads "Stage full" and is disabled. A seated row shows "Seat 2 of 4" in the row's mark column. A friend's row shows "On stage" when seated and no button. The rows take an action, `join`, `swap`, `leave` or `full`, beside #147's `take` and `vote`, and call `store.joinStage(member, source)` and `store.leaveStage(key)`. The cards' note reads "Up to four play at once. Join with your own share or queue."

#147's Your audio bar shows the share's state on its second line:

- Seated: "Seat 2 of 4 · not played back to you".
- A seat free: **Join** beside Stop, or **Swap in** while the member's queue holds its seat. Swap in keeps the seat's number.
- No seat while other seats play: the hand-off holds the share, as off stage today. The line reads "Cider paused while others are on stage", or "Cider paused · Stage full" when no seat is free, with "muted" for a muted app. With the hand-off off it reads "Live", or "Live · Stage full".

#147's member popover, "Everyone here", gives each seated member a small badge of eq bars, read as "On stage". It marks whoever holds the stage in the other modes too.

## How many seats

Four, as `MAX_STAGE`. The host forwards every seat to every member but its owner. A 128 kbps Opus stream costs about 150 kbps with overhead, so four seats to 7 listeners need about 4.2 Mbps of the host's upload (the figure in `ARCHITECTURE.md`, Topology), and four seats to 15 listeners about 9 Mbps. Four is also about as many songs as anyone can follow at once. The host's download stays one stream per seat.

## Rules and wire

`mosh-core` changes, the smallest form that holds a set:

```rust
pub enum Mode { Open, Elected, RoundRobin { turn_ms: u64, next_at_ms: u64 }, Queue, Multi }   // Multi appended
pub enum ModeKind { Open, Elected, RoundRobin { turn_ms: u64 }, Queue, Multi }
pub struct RoomState {
	// ...
	pub stage: Vec<Seat>,   // was Option<StreamKey>: the seats in join order, at most one outside Multi
	// ...
}
pub struct Seat { pub key: StreamKey, pub level: u8 }   // level in percent, 0..=100
pub enum Intent { /* ... */ LeaveStage(StreamKey), SetSeatLevel(StreamKey, u8) }   // appended
pub enum Reject { /* ... */ StageFull, NotSeated }   // appended
pub const MAX_STAGE: usize = 4;
pub const MAX_SEAT_LEVEL: u8 = 100;
impl RoomState {
	pub fn first_seat(&self) -> Option<StreamKey>;
	pub fn on_stage(&self, key: StreamKey) -> bool;
	pub fn playing_track(&self, owner: MemberIdx) -> Option<&QueueEntry>;   // replaces current_track
}
```

- `validate_state` adds: at most one seat outside Multi and at most four in Multi, no two seats of one member, each seat published, or a queue with a track in Open or Multi, and each level at most 100, and 100 outside Multi.
- `SetSeatLevel(key, level)` clamps the level to 100. It answers `WrongMode` outside Multi, `NotSeated` for a stream with no seat, and `NotYours` unless the sender is the seat's member or the host. The host stamps the sender from the connection, never from the message. `NotYours` keeps its variant and widens its text to "only its owner or the host may change that".
- `repair` in Multi drops the seats whose stream is gone and fills none.
- `controls::stage_controls` returns one `StageControls` per seat and gains `leave`. `love`, `remote::may_press`, `handoff::Stage::of` and the presence text read "a seat" where they read "the stage".
- `session::subscription_set` for `Listen::Stage` is every seat audible to the member. The app drops `set_listen`, `ListenControl` and `ListenNote`. The `mosh` CLI keeps `--listen solo` and `--listen mix` as test levers.
- `RoomView.stage` becomes a list and `nowPlaying` one entry per seat.

### One protocol bump

Three open designs change the wire: song progress (#144, `Progress` messages), source cards (#147, `Intent::MoveQueued`), and this one. All three append variants, and only this one changes `RoomState`. They share one bump, `audiomosh/21`, which #144 claimed:

1. The first of the three to land adds the two-ALPN handshake #144 measured: a new build accepts and dials `/21` and `/20`, and each connection records which one it speaks.
2. Each PR after it adds its own variants to `/21`. No release ships between them, so 0.5.0 speaks `/21` and `/20`.
3. Dev builds from between two of the merges can fail to read each other's frames. Testers update together.

On a `/20` connection the host sends 0.4.0's shapes. Every old variant keeps its bytes, so a `/20` guest's messages decode as they are. The host changes three things it sends to that guest:

- `RoomState` goes out in 0.4.0's layout. Multi shows as Open. The one stage is the guest's own seat if it has one, else the first seat. Seat levels are left out. A `/20` guest cannot send `SetSeatLevel`.
- `Reject::StageFull` goes out as `WrongMode`.
- #144's `Progress` is not sent.

A new build that joins a 0.4.0 host reads 0.4.0's state as a stage of at most one seat.

### What a 0.4.0 member sees in a Multi room

- The header says Open, and the stage card shows one source: its own seat, so its own hand-off keeps its player playing, else the first seat.
- With its Listen on Stage it hears that one source. Picking Mix hears every seat. It plays each at its own volume, since seat levels do not reach it.
- A share it starts joins when a seat is free. Its Put on stage button joins with its own share, and gets "not allowed in the current mode" on anyone else's. It cannot leave the stage except by stopping its share.
- If it becomes the host, the room becomes Open with one stage for everyone, because its own reducer runs.

## Building it

After sign-off, this PR becomes `feat(room): ...` and adds:

- `crates/mosh-core`: `room.rs` (the mode, the seats, the rules), `wire.rs` (`/21`, the `/20` shapes, the limits), `controls.rs`, `handoff.rs`, `love.rs`, `remote.rs`.
- `crates/mosh-engine`: `net.rs`, `host.rs` and `guest.rs` for the handshake and the `/20` shapes if #144 has not landed them, `session.rs` and `session/queue.rs` for subscriptions, seated queues, the seat levels from each state and `Session::set_stage_gain`, and `handoff/`.
- `crates/mosh-audio`: an analyzer per seat for the bars, and the Multi mix: each seat times its level times the listener's level, ramped, then the peak limiter from `effects.rs`.
- `crates/mosh-cli`: `--mode multi`, joining and leaving the stage, and setting a seat level.
- `app/src-tauri/src`: `view.rs`, `commands.rs`, `levels.rs`, and the presence text.
- `app/src/lib`: `StageCard.svelte` (the seats, the Stage mix box, the seat levels and Your level), `VolumeSlider.svelte` (a shared and a local look), #147's mode chip (the Multi group and its rule), `store.svelte.ts` and `spotlight.ts` (the toasts), and the removal of `ListenControl.svelte`, `ListenNote.svelte` and the solo buttons. Join, Swap in, Leave and Stage full land in #147's row cards and Your audio bar, agreed with that session.
- `ARCHITECTURE.md`, and `docs/design/multi-stage.md` in place of this folder.
- Tests: the reducer's seat-level rules (the clamp, who may set one, `NotSeated`, `WrongMode`, a swap that keeps the level, a leave that drops it, a switch out of Multi that resets it), an engine test where a guest sets another member's level and gets `NotYours` whatever its `member` byte says, a mixer test that four seats at full level stay under the limiter's ceiling, the `/21` and `/20` parse limits for the seats and their levels, a property test that every room keeps its seat rules through the reducer, an engine test with a `/20` guest in a Multi room, a run of the 0.4.0 `mosh` CLI from the `v0.4.0` tag against the new host, and verify journeys with one, two and four seats.

## Decided on 2026-12-09

1. A: Multi is a fifth mode.
2. Four seats.
3. A new share takes a free seat on its own.
4. Members who are not the host see the mode as a chip with no menu.
5. Two layers of volume: a shared seat level, and your own level for the whole stage.

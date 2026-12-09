# Action lasers

When a member's click changes the room, their alien shoots a laser at the thing that changed, on every screen, and the spot is left with a scorch mark that fades in 1.6 s. A click that changes nothing shared fires nothing. While a member works in a menu that covers the room, such as Settings or the Library, their alien hovers at the menu's edge and scans it.

This folder is the design step. Nothing in the app changes yet.

- `index.html` is the prototype. Open it in a browser. It is one hand-written file and makes no requests.
- `shots.cjs` retakes every image in `media/` on Playwright's fake clock and writes `media/numbers.json`. Run `node shots.cjs` from this folder.

The saucers and aliens in the prototype are copied from #153's review page. The build draws each laser from where #153 puts the shooter's saucer on that screen.

## Try it

The top bar holds the review switches:

- Style: A Bolt, B Beam, C Zap.
- Reach: Swoop (the saucer closes in before it fires) or Still.
- 6, 10 or 16 members.
- Light theme, Reduced motion, Narrow window, My own laser.
- The table: every action and whether it shoots.
- The picks: the rules below, in short.

The bar under it fires actions as any member:

- One action as anyone, or a random valid one.
- Bursts: ten quick seeks, six songs from the Library, all 16 pressing Skip, everyone mashing for 4 s.
- A rejected action and a local one, which fire nothing.
- Hidden targets: a row scrolled out of the list, a row Open mode does not show, a card below the window.
- Menus opening and closing, a member whose app crashes in a menu, and a menu change.

You are ada, the host. Clicks in the room work too: Skip, Loop, the song line, the mode switch.

## Which actions shoot

A shot means the host changed the room because a member asked. The host's `room::apply` returned `Ok` and the epoch moved, or the host passed on a change it checked, such as a media key the sharer answered `Done`. A rejected action, or one that changes nothing, fires nothing.

| Action | Where | Shot | Target id | Feel |
|---|---|---|---|---|
| Switch the mode, change Round robin's turn length | Header mode switch (host) | shot | `mode` | tap; turn length drags |
| Put a source or your queue on stage, Take the stage | Source row, queue header, spotlight toast | shot | `stage` | tap |
| Vote, or take a vote back | Source row (Elected) | shot | `source:<member>/<source>` | tap |
| Skip | Stage bar, queue header | shot | `skip` | tap |
| Loop on stage | Stage bar (owner, host) | shot | `repeat:<entry>` | tap |
| Play again − / + / Loop on a row | Queue row (owner, host) | shot | `repeat:<entry>` | drag |
| Effects: a preset, a slider, the pitch box | Effects panel (owner, host) | shot | `effects:<entry>` | drag |
| Remove from the queue | Queue row ✕ (owner, host) | shot | `queue-row:<entry>` | tap |
| Add files, drop files, add a link, Queue in the Library | Queue card, window, Library | shot at the last row added | `queue-row:<entry>` | drag |
| Previous, Play/Pause, Next | Stage bar keys | shot once the sharer answers `Done` | `key:previous`, `key:play-pause`, `key:next` | tap |
| Seek (#144) | The song line (the track's owner) | shot | `seek:<permille>` | drag |
| Share | Share sheet | shot | `source:<member>/<source>` | tap |
| Stop sharing | Your audio | shot where it was | `source:<member>/<source>` | tap |
| Make next host | Member card (host) | shot | `member:<idx>` | tap |
| Kick, confirmed | Member card (host) | shot where they were | `member:<idx>` | tap |
| Admit a knock | Knock card (host) | shot | `member:<idx>` | tap |
| Make host now (#155) | Host menu (host) | shot | `member:<idx>` | tap |
| Join, Swap in, Leave a seat, take someone off (#151) | Seat tile, source row (Multi) | shot | `seat:<n>` | tap |
| Seat level (#151) | Seat tile slider | shot | `seat:<n>` | drag |
| Save the sequence, Pass (#154) | Sequencer, Ready to play | shot | `turns` | tap |

These are shared, but fire no shot, because the change already shows on the member's own alien or in a message:

- Change your alien, Randomize, Reset settings, Temperament (#160), the on-stage mark (#157).
- Love the song: the alien dances, and the owner gets a toast.
- Say, React, a feeling: the bubble comes out of the saucer.
- Show what's playing, Let the room control my player: settings about your own share.
- Leave, End for everyone, Update and restart: the saucer flies off.

These are local and fire no shot: every volume, Listen Stage, Solo and Mix, the invite link and Invite panel controls, Deny a knock, every theme and look setting, Library search, sort, add, delete and keep, the output device, opening the effects panel or the reaction picker, scrolling, dismissing a toast. Opening a takeover menu fires no shot either: the alien goes to work instead.

## Targets

Each target is one enum in `mosh-core`. On the wire it is two numbers:

```rust
// crates/mosh-core/src/shot.rs
pub struct Aim { pub kind: u8, pub arg: u32 }

pub enum Target {
    Mode, Stage, Skip, Turns,
    Seek { permille: u16 },           // 0..=1000 along the song line
    Repeat(u32), Effects(u32), Row(u32),   // a queue entry's id
    Source(StreamKey),                // arg = member << 8 | source
    Member(MemberIdx),
    Key(MediaAction),                 // Previous, PlayPause, Next
    Seat(u8),                         // a Multi seat (#151)
}

impl Target {
    pub fn aim(self) -> Aim;
    pub fn parse(aim: Aim) -> Option<Target>;   // None: an unknown kind, or an arg out of range
}
```

The app parses the `Aim` at the boundary. A shot with an unknown kind or an arg out of range is ignored, so a newer host can add targets an older app skips. In the app each target maps to one `data-aim` attribute, such as `data-aim="queue-row:42"`. The id names the thing, never a position on one screen, so every screen aims at its own copy of it.

### When the target is hidden

The rule is the nearest visible container. The shot's job is to say who changed what, and a change you cannot see is the one you most need to hear about. Skipping it would hide exactly those. Each target falls back in this order:

1. The element itself, when any part of it is in view.
2. A row scrolled out of its list lands on the list's edge on the side where the row is.
3. A row this layout does not show lands on its owner's card. Open mode shows only your own queue, so another member's new song lands on their card.
4. A removed row or a kicked member keeps its last box for 2 s, so the shot lands where it was.
5. A card below the window sends the beam to the window's edge, with no scorch.

## Where shots come from

Only the host makes shots, and only from changes it applied:

- After `room::apply(state, from, intent, now_ms)` returns `Ok` and the epoch moved, the host calls `shot::of_intent(&state, from, &intent)`. `from` is the index the host stamped from the connection, never a byte the peer sent.
- When a sharer answers `Done` to a press the host's `Desk` passed on, the host fires `Key(action)` from the member who pressed.
- When the current queued track's owner sends a `Progress` on the same track at the same rate that lands more than #144's `DRIFT_MS` (1.5 s) from where the last one predicts, the host fires `Seek`. #144 sends a queued track's position only when it starts, when its speed changes and after a seek, so this is the seek.

A peer never sends "I shot". A peer that wants a shot has to change the room, and the host checks that change like any other.

### Volley: rate limits and settling

`Volley` is pure: it takes `now_ms` and holds no clock.

```rust
pub enum Feel { Tap, Drag }
pub struct Shot { pub from: MemberIdx, pub target: Target }

impl Volley {
    pub fn fire(&mut self, from: MemberIdx, peer: PeerId, target: Target, feel: Feel, now_ms: u64);
    pub fn due(&mut self, now_ms: u64) -> Vec<Shot>;   // the shots to send now
    pub fn next_due(&self) -> Option<u64>;             // when to call due() next
}
```

| Rule | Number |
|---|---|
| A tap fires at once. The same member on the same target again fires nothing for | 1 s |
| A drag waits for quiet, then fires once at the last value | 250 ms of quiet, 1 s at most |
| Each member: shots at once, then one every | 3, then 0.7 s |
| The room: shots at once, then | 6, then 4 a second |

Over a limit the shot is dropped, never queued: a late laser would point at something that changed again. The member buckets are keyed by `PeerId`, like the chatter `Floor`, so leaving and rejoining does not refill them. Drags merge by kind: ten quick seeks are one shot. Effects and repeat steps merge per entry.

Measured in the prototype (`media/numbers.json`):

- Ten quick seeks by the track's owner: 10 applied, 1 shot.
- All 16 members press Skip on the same song: 1 applied, 15 no-ops, 1 shot.
- 16 members mashing random valid actions for 4 s: 66 applied, 22 sent, 2 merged, 42 dropped. 22 is the room's limit: 6 at once plus 4 a second for 4 s. At most 6 beams were on screen at once.

## Menu presence

Six menus cover the room, and each counts: Settings, Library, the Share sheet, Invite links, the Sequencer (#154) and Temperament (#160). While one is open, the member's alien leaves the swarm, hovers at the menu's edge, and scans it with a cyan cone, a sweeping line and circuit traces. Its tag names the menu, such as "gus · Library".

- Peers see which menu, as one byte, and nothing inside it.
- A new setting, "Show the room when I'm in a menu", on by default, turns it off. The app then sends no menu at all.
- Each app restates its menu every 20 s. The host forgets a menu 30 s after the last word, and at once when the member leaves or drops, so a crash in a menu does not leave an alien scanning.
- Your own alien goes to work over your own menu too. A modal sits in the browser's top layer, so the build draws your saucer inside the dialog.

```rust
// crates/mosh-core/src/busy.rs
pub enum Menu { Other, Settings, Library, Share, Invite, Sequencer, Temperament }   // a byte; an unknown one reads as Other

impl Board {
    pub fn set(&mut self, who: MemberIdx, menu: Option<Menu>, now_ms: u64);
    pub fn leave(&mut self, who: MemberIdx);
    pub fn tick(&mut self, now_ms: u64) -> bool;        // forgets the silent; true when the board changed
    pub fn entries(&self) -> Vec<(MemberIdx, Menu)>;    // at most MAX_MEMBERS
}
```

## Wire

Three new messages, all `/21`-only, at the end of their enums:

| Message | Carries | Limit |
|---|---|---|
| `HostMsg::Shot { from: MemberIdx, aim: Aim }` | one shot | 6 bytes |
| `GuestMsg::Busy(Option<u8>)` | my menu, or none | 2 bytes; the host keeps the latest |
| `HostMsg::Busy(Vec<(MemberIdx, u8)>)` | every member at work | at most 16 entries |

`Message::since` registers them under `V21`, so `ctl::write_msg` never sends them to a `/20` connection. A 0.4.0 peer sees nothing new, and a room whose host runs 0.4.0 has no shots, since only the host makes them. A 0.4.0 guest's actions still shoot for everyone on `/21`. The host's own app gets its shots and the board without the wire.

The plan rides `audiomosh/21` with #144 and #153, as long as no release ships `/21` first. If one does, the build takes the next free number from the inflight report.

## The look

- **Color.** A white core in a violet glow: core `#faf5ff`, glow `#c084fc`, edge `#a855f7`; `#ffffff`, `#9333ea` and `#7e22ce` in the light theme. Never red, amber or green, which mean status. A dark casing under the core keeps the beam visible over violet controls, such as the volume slider in the default accent.
- **Scorch.** Soot that cools from hot violet to grey and fades in 1.6 s. 12 at most; the oldest goes first.
- **Layer.** One fixed SVG over the room with `pointer-events: none`. Nothing in the layout moves.
- **Busy rooms.** 6 beams on screen at most; a seventh ends the oldest.
- **Swoop.** A saucer farther than 190 px from its target moves closer before it fires, at most 280 ms, then goes back to the swarm.
- **Your own laser.** You see it. It comes back from the host like everyone's, so it confirms the room took your change. The My own laser switch turns it off for comparison.
- **Reduced motion.** No beam, no swoop, no sweep. The target gets a dashed outline with the shooter's alien and name for 1.5 s, and an alien at work shows a still scan.
- **Screen readers.** One polite live region. It reads at most one line every 3 s, the newest first, and folds the rest into "and N more changes": "bo skipped Neon Gravy", "dee queued 4 songs". It skips your own changes and anything the room already announces, such as the spotlight toast.

### The three styles

- **A Bolt.** A short streak flies from the saucer to the target, 140 to 260 ms by distance, and leaves soft soot with a hot ring.
- **B Beam.** A steady beam grows in 90 ms, holds, and fades over 180 ms. It leaves a round burn.
- **C Zap.** A jagged arc flickers three times and leaves a cracked mark.

## Open questions, with my picks

1. **Style.** Pick: A Bolt with soot. It reads as a shot from a saucer, it travels, so you see who fired it, and it is the calmest of the three when six fire at once.
2. **Swoop or still.** Pick: swoop. The saucer closing in makes the shooter obvious across a wide window. Still is the fallback if the motion feels busy.
3. **Your own laser.** Pick: yes. It is the room's receipt that your change went through.
4. **Menu presence.** Pick: peers see which menu, with the setting to turn it off, on by default. One byte tells friends why your alien went quiet, and the setting covers anyone who would rather not say.

## Cost

Measured in the prototype at 1280 x 860, 16 members, over 4 s, two runs each, in headless Chromium:

| Room | % of one core | Frames/s |
|---|---|---|
| Idle (swarm only) | 14 to 15 | 60 |
| Everyone mashing | 30 to 36 | 60 |
| Three members in menus | 28 to 31 | 60 |

This is an upper bound. The prototype rebuilds its SVG markup every frame and headless Chromium paints in software. Script time is 8 to 10%, so painting is the limit. The build updates the attributes of kept elements instead.

## The build, after sign-off

| File | Change |
|---|---|
| `crates/mosh-core/src/shot.rs` (new) | `Target`, `Aim`, `Feel`, `of_intent`, `Volley`, with tests |
| `crates/mosh-core/src/busy.rs` (new) | `Menu`, `Board`, with tests |
| `crates/mosh-core/src/wire.rs` | the three messages, `since`, limits, pinned bytes |
| `crates/mosh-engine/src/host.rs` | derive shots after `apply`, `Desk` answers and seeks; run `Volley` and `Board` |
| `crates/mosh-engine/src/guest.rs` | parse `Shot` and `Busy` at the boundary; send `Busy` |
| `app/src-tauri/src/view.rs`, `settings.rs` | the `shot` and `busy` events; the "Show the room when I'm in a menu" field, with a fixture |
| `app/src/lib/Lasers.svelte` (new) | the overlay, scorches, outlines and live region |
| #153's sky | the firing pose, the swoop and the scan |
| `Room.svelte`, `StageBar.svelte`, `QueuePanel.svelte`, `Members.svelte`, `SourceRow.svelte`, `KnockCards.svelte` | `data-aim` attributes |
| `ARCHITECTURE.md` | the shot rules, the board and the wire |
| `.claude/skills/verify/` | a journey that fires a shot from a `mosh` peer and checks the window |

The prototype leaves with the build.

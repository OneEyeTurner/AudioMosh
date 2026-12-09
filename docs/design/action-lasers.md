# Action lasers

When a member's click changes the room, their alien shoots a laser at the thing that changed, on every screen, and the spot is left with a scorch mark that fades in 1.6 s. A click that changes nothing shared fires nothing. While a member works in a menu that covers the room, such as Settings or the Library, their alien hovers at the menu's edge and scans it.

Status: built. On 2026-12-09 the owner answered the four questions (see Decisions), then signed off on the rest: "I sign off on all the alien shoot lazer changes it makes, just finish the work and get it in with what it thinks is cool." The first round was a prototype in `docs/design/proposals/action-lasers/`, removed with the build; the Decisions section says where the build differs from it. ARCHITECTURE.md (Action lasers, Menu presence) holds the rules as built.

Each laser starts at the shooter's alien wherever the room shows it: the alien at work while the member is at a menu, else its saucer in #153's sky when that shows, else the first that shows, in page order, of its avatar in Everyone here and the alien on its first row in Ready to play. These three carry `data-alien`. When none of them shows, the laser starts at the first the layout places, so a row scrolled out of its list still points the way. With none of them in the room's layout it starts at the Everyone here button, which carries `data-aliens`.

## Screens

The app's page in Chromium at 1180 x 820, with a stand-in backend that sends it room events:

| | |
|---|---|
| ![Juno's alien in the members list fires a bolt at a queue row, with the trace still fading behind it](action-lasers/shot.webp) | ![Settings, Profile: the laser type and impact pickers with Comet and Sparkle chosen, over a live preview of the pair](action-lasers/picker.webp) |
| A friend's shot in flight: Juno skips a row. | Settings: any type with any impact. |
| ![Four friends' aliens at the controls that open their menus, each with its member's name and the menu](action-lasers/presence.webp) | ![Your own alien on top of your open Settings sheet](action-lasers/my-menu.webp) |
| Friends at work: each alien at the control of its menu. | Your own alien rides on top of your open menu. |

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
| Join, Swap in, Leave a seat, take someone off (#151) | Seat tile, source row (Multi) | shot | `seat:<member>/<source>` | tap |
| Seat level (#151) | Seat tile slider | shot | `seat:<member>/<source>` | drag |
| Save the sequence, Pass (#154) | Sequencer, Ready to play | shot | `turns:sequence`, `turns:pass` | tap |

These are shared, but fire no shot, because the change already shows on the member's own alien or in a message:

- Change your alien, Randomize, Reset settings, Temperament (#160), the on-stage mark (#157).
- Love the song: the alien dances, and the owner gets a toast.
- Say, React, a feeling: the bubble comes out of the saucer.
- Show what's playing, Let the room control my player: settings about your own share.
- Leave, End for everyone, Update and restart: the saucer flies off.

These are local and fire no shot: every volume, Listen Stage, Solo and Mix, the invite link and Invite panel controls, Deny a knock, every theme and look setting, Library search, sort, add, delete and keep, the output device, opening the effects panel or the reaction picker, scrolling, dismissing a toast. Opening a takeover menu fires no shot either: the alien goes to work instead.

A member's engine also removes things on its own: a track its player gives up on or cannot open, an entry left over after a rejoin, and a share whose capture stops. Those reach the host as the same intents a click sends, so they shoot from that member's alien. The live region names no one for a removed row: "Slow Orbit left the queue".

## Targets

Each target is one enum in `mosh-core`. On the wire it is two numbers:

```rust
// crates/mosh-core/src/shot.rs
pub struct Aim { pub kind: u8, pub arg: u32 }

pub enum Target {
    Mode, Stage, Skip,
    Seek { permille: u16 },           // 0..=1000 along the song line
    Repeat(u32), Effects(u32), Row(u32),   // a queue entry's id
    Source(StreamKey),                // arg = member << 8 | source
    Member(MemberIdx),
    Key(MediaAction),                 // Previous, PlayPause, Next
}

impl Target {
    pub fn aim(self) -> Aim;
    pub fn parse(aim: Aim) -> Option<Target>;   // None: an unknown kind, or an arg out of range
}
```

The seats of Multi (#151) and the turns of the Sequencer (#154) came later, each as a new kind at the end. The app parses the `Aim` at the boundary. A shot with an unknown kind or an arg out of range is ignored, so a newer host can add targets an older app skips. In the app each target maps to one `data-aim` attribute, such as `data-aim="queue-row:42"`. The id names the thing, never a position on one screen, so every screen aims at its own copy of it.

### When the target is hidden

The rule is the nearest visible container. The shot's job is to say who changed what, and a change you cannot see is the one you most need to hear about. Skipping it would hide exactly those. Each target falls back in this order:

1. The element itself, when any part of it is in view.
2. A row scrolled out of its list lands on the list's edge on the side where the row is.
3. A row this layout does not show lands on its owner's card. Open mode shows only your own queue, so another member's new song lands on their card.
4. A removed row, a kicked member or a left seat keeps its last box for 2 s, so the shot lands where it was.
5. A card below the window sends the beam to the window's edge, with no scorch.

## Where shots come from

Only the host makes shots, and only from changes it applied:

- After `room::apply(state, from, intent, now_ms)` returns `Ok` and the epoch moved, the host calls `shot::of_intent(&state, from, &intent)`. `from` is the index the host stamped from the connection, never a byte the peer sent.
- When a sharer answers `Done` to a press the host's `Desk` passed on, the host fires `Key(action)` from the member who pressed.
- When the host kicks a member or admits a knock, it fires `Member(idx)` at that member, from the host.
- When `transfer` accepts Make host now, `hand_over` fires `Member(to)` at the member who takes over, from the host, just before it sends the move.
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

Measured in the first-round prototype:

- Ten quick seeks by the track's owner: 10 applied, 1 shot.
- All 16 members press Skip on the same song: 1 applied, 15 no-ops, 1 shot.
- 16 members mashing random valid actions for 4 s: 66 applied, 22 sent, 2 merged, 42 dropped. 22 is the room's limit: 6 at once plus 4 a second for 4 s. At most 6 beams were on screen at once.

## Menu presence

Seven menus cover the room, and each counts: Settings, Library, the Share sheet, Invite links, the Sequencer (#154), Temperament (#160) and Favorites (#169), which friends see at the settings button it opens from. While one is open, friends see the member's alien fly to the control that opens that menu on their own screen, such as the settings button or the Library button, hover beside it and interface with it: a cyan scan cone, a sweeping line, circuit traces and blinking nodes. Its tag names the menu, such as "gus · Library". When the menu closes, the alien flies home. On the member's own screen, their alien sits on top of the open menu and scans it.

- Peers see which menu, as one byte, and nothing inside it.
- A new setting, "Show the room when I'm in a menu", on by default, turns it off. The app then sends no menu at all.
- Each app restates its menu every 20 s. The host forgets a menu 30 s after the last word, and at once when the member leaves or drops, so a crash in a menu does not leave an alien scanning.
- A modal sits in the browser's top layer, so the build draws your own alien inside the dialog.
- Reduced motion: no flight. A friend's alien shows as a still badge with a still scan beside the control.

```rust
// crates/mosh-core/src/busy.rs
pub enum Menu { Other, Settings, Library, Share, Invite, Sequencer, Temperament, Favorites }   // a byte; an unknown one reads as Other

impl Board {
    pub fn set(&mut self, who: MemberIdx, menu: Option<Menu>, now_ms: u64);
    pub fn leave(&mut self, who: MemberIdx);
    pub fn tick(&mut self, now_ms: u64) -> bool;        // forgets the silent; true when the board changed
    pub fn entries(&self) -> Vec<(MemberIdx, Menu)>;    // at most MAX_MEMBERS
}
```

## Wire

Three new messages, all `/25`-only, at the end of their enums:

| Message | Carries | Limit |
|---|---|---|
| `HostMsg::Shot { from: MemberIdx, aim: Aim }` | one shot | 6 bytes |
| `GuestMsg::Busy(Option<u8>)` | my menu, or none | 2 bytes; the host keeps the latest |
| `HostMsg::Busy(Vec<(MemberIdx, u8)>)` | every member at work | at most 16 entries |

The shooter's laser type and impact are not in `Shot`: they ride in `Looks` (Types and impacts), which the host already paces and restates.

`Message::since` registers them under a new `V25`, `audiomosh/25`, so `ctl::write_msg` never sends them to a connection on `/23` or older. A 0.4.0 peer, or a dev build on `/21` to `/23`, sees nothing new, and a room whose host runs either has no shots, since only the host makes them. Their guests' actions still shoot for everyone on `/25`. The host's own app gets its shots and the board without the wire.

The first round planned to ride `/21`. No release has shipped `/21`, but main publishes dev builds that speak it, and a dev peer that gets a `/21` message it does not know closes the connection. ARCHITECTURE.md's rule, that the next additive change takes a new version, exists for that, Numbers land in ascending order, and this build lands after #147's `/24`, so it takes `/25` (#91).

## The look

- **Color.** A white core in a violet glow: core `#faf5ff`, glow `#c084fc`, edge `#a855f7`; `#ffffff`, `#9333ea` and `#7e22ce` in the light theme. Never red, amber or green, which mean status. A dark casing under the core keeps the beam visible over violet controls, such as the volume slider in the default accent.
- **Scorch.** Soot that cools from hot violet to grey and fades in 1.6 s. 12 at most; the oldest goes first.
- **Layer.** One fixed SVG over the room, its header and the header's popovers, such as Everyone here, with `pointer-events: none`. Toasts and the Say box's hints stay on top. Nothing in the layout moves.
- **Busy rooms.** 6 beams on screen at most; a seventh ends the oldest.
- **Still.** The alien stays where it is. The shot traces across the screen from the alien to the target with a cubic ease-out and no overshoot, 220 to 420 ms by distance. The traced path stays until impact, then fades over 220 ms.
- **Your own laser.** You see it. It comes back from the host like everyone's, so it confirms the room took your change.
- **Reduced motion.** No beam, no flight, no sweep. The target gets a dashed outline with the shooter's alien and name for 1.5 s, and an alien at work shows a still scan.
- **Screen readers.** One polite live region. It reads at most one line every 3 s, the newest first, and folds the rest into "and N more changes": "bo skipped Neon Gravy", "dee queued 4 songs". It skips your own changes and anything the room already announces, such as the spotlight toast.

### Types and impacts

The laser is each member's own choice: a type and an impact, and any type pairs with any impact. The default is Bolt with Soot, the calmest when six fire at once. Settings shows both pickers with a live preview of the pair.

| Byte | Type | Byte | Impact |
|---|---|---|---|
| 0 | Bolt: a short streak with a soft tail | 0 | Soot: a hot ring that cools to grey |
| 1 | Beam: a steady line that grows, holds, and fades | 1 | Burn: a round burn |
| 2 | Zap: a jagged arc that flickers | 2 | Crack: a cracked mark |
| 3 | Ribbon | 3 | Sparkle |
| 4 | Comet | 4 | Ripple |
| 5 | Beads | 5 | Goo |
| 6 | Arc | | |

The bytes never change order, and new options go at the end. A byte past the list reads as 0.

Each member's pair travels in bytes 45 (type) and 46 (impact) of the shared `mosh_core::looks`, so friends see it. A member that set none, or a peer that sends no looks, draws in the default. Your own shots draw from your settings, so a change shows at once. One app function, `laserLookOf(member)`, decides the look.

## Decisions

The owner's answers on 2026-12-09, in their words, and what each changed:

1. **Style:** "love the styles, make it a customization, add 3-5 more options for type and impact, let them mix and match". The three styles became a type and an impact chosen apart, with four new types and three new impacts (above). Bolt with Soot stays the default.
2. **Swoop or still:** "still. The swoop animation was a bit intense, not eased the way I'd like, still was cool cause it traced across the screen." No swoop. The shot traces across the screen, eased out with no overshoot.
3. **Your own laser:** "Yes see your own."
4. **Menu presence:** "You see the Alien on top i like that. but they see your alien do near that menu and like 'interface' with it." Your alien sits on top of your own open menu; friends see it fly to the control that opens that menu and interface with it. The setting stays, on by default.

## Cost

Measured in the first-round prototype at 1280 x 860, 16 members, over 4 s, two runs each, in headless Chromium:

| Room | % of one core | Frames/s |
|---|---|---|
| Idle (swarm only) | 14 to 15 | 60 |
| Everyone mashing | 30 to 36 | 60 |
| Three members in menus | 28 to 31 | 60 |

This is an upper bound. The prototype rebuilds its SVG markup every frame and headless Chromium paints in software. Script time is 8 to 10%, so painting is the limit. The build updates the attributes of kept elements instead.

## The build

| File | Change |
|---|---|
| `crates/mosh-core/src/shot.rs` (new) | `Target`, `Aim`, `Feel`, `of_intent`, `is_seek`, `Volley`, with tests |
| `crates/mosh-core/src/busy.rs` (new) | `Menu`, `Board`, with tests |
| `crates/mosh-core/src/looks.rs` | the laser's two bytes, 45 and 46 |
| `crates/mosh-core/src/wire.rs` | the three messages under `V25`, limits, pinned bytes |
| `crates/mosh-engine/src/host.rs` | derive shots after `apply`, `Desk` answers and seeks; run `Volley` and `Board` |
| `crates/mosh-engine/src/guest.rs`, `room.rs` | parse `Shot` and `Busy` at the boundary; `Room::shots`, `at_work`, `set_busy` |
| `crates/mosh-cli` | `--menu` and `--laser`; prints shots and who is at work |
| `app/src-tauri/src/lasers.rs` (new), `view.rs`, `settings.rs` | the `room://shot` and `room://busy` events, `set_menu`, each member's laser in the view, and three settings with a fixture |
| `app/src/lib/Lasers.svelte` (new) and its parts | the overlay, impact marks, outlines and live region |
| `app/src/lib/` presence | friends' aliens flying to menu controls, your alien on your open menu, the scan |
| `Room.svelte`, `StageBar.svelte`, `QueuePanel.svelte`, `Members.svelte`, `SourceRow.svelte`, `ModeControl.svelte`, `CrewButton.svelte`, `AudioBar.svelte` and the menu buttons | `data-aim`, `data-alien` and `data-opens` attributes |
| `ARCHITECTURE.md` | the shot rules, the board, the wire and the settings |

# Multi: several members on stage at once

Status: designed and signed off on 2026-12-09, built in #151. On 2026-12-08 the owner asked: "I think that the listening mode should be a host only privilege and exist as a toast to the selected mode for non clients. Solo doesn't really make sense anymore. Mix could be handy but maybe we rename it to 'multi' and let anyone join the stage." On 2026-12-09 the owner picked Multi as a fifth room mode, with four seats, and added two layers of volume:

> "Can we make it so that the stage in multi mode has a double layer volume container. People in the stage get a volume control. That volume is for the mix ON the stage this is shared for everyone. The stage itself has its own level that is for the group of players together that way we can mix what is all together and then set a general level for our listening on device."

## What changed for the user

- **The host decides how the room listens.** The Listen control (Stage, Solo, Mix) is gone from the stage card. The host picks Multi in the header's mode control, after Queue. Every other member gets a toast with the mode's name and rule, such as "Multi: up to four play at once." A member with a live share or queued tracks, and no seat, gets "Join with Spotify" (the share's label, or "your queue") on that toast while a seat is free.
- **Up to four seats.** In Multi up to four members are on stage at once, one seat each, in the order they joined, and everyone hears every seat except their own live share. A member joins from their own source with the + button, swaps another of their sources into their seat in place, and leaves. The host can take anyone off. A share started in Multi takes a free seat on its own. A share that is already live never jumps on. A freed seat stays free, and members who could join get "A seat on stage is free."
- **The stage card.** The heading shows a chip, "Multi · 2 of 4", and Your level. Under it, the Stage mix box holds the seats and a strip of free seats. One seat keeps the old card's layout. Two seats sit in two columns. Three or four seats sit in one row when the card is at least 860 px wide, else in two columns. Under 520 px the seats stack.
- **Switching out of Multi** keeps the first seat on stage at full level, and the new mode's rules run from it.

## Volume: the seat level and Your level

| | Seat level | Your level |
|---|---|---|
| How many | One per seat | One per listener |
| Who hears it | Everyone: it sets the mix | Only you |
| Who sets it | Any member of the room, seated or not | You |
| Range | 0 to 100%, starting at 100% | 0 to 200%, starting at 100% |
| Where it lives | `RoomState`, relayed by the host | The `stageLevel` setting, saved on this device, never on the wire |

- A seat level only turns a seat down. Four seats at full level already pass full scale, so the mix ends in a peak limiter at full scale instead of a hard clamp. A mix that never clipped plays exactly as before.
- A listener plays each seat it hears at the seat's level times its own level, summed, then limited. A gain change ramps over 20 ms, so a dragged slider does not click.
- When anyone but the seat's member sets its level, the seat shows "Set by ada" until its member sets it again. Every member's slider is enabled: the owner asked for this on 2026-12-11, in place of the first design, where only the seat's member and the host set a level.
- The app sends a level at most every 100 ms while a slider moves, then once on release. Arrow keys move a slider by 1% and keep focus.
- In Multi the old private volume per stream does not apply to a seated stream: one shared mix, and Your level for "too loud for me". Outside Multi each stream keeps its own volume.

## Rules (`mosh-core`)

- `RoomState.stage` is a list of `Seat { key, level, set_by }`: at most one outside Multi, at most `MAX_STAGE` (4) in Multi, one per member.
- `TakeStage` in Multi takes only the sender's own live share or own queue, swaps in place when the sender holds a seat, and answers `StageFull` when four are taken. Another member's stream answers `WrongMode`.
- `LeaveStage` and `SetSeatLevel` work in Multi only (`WrongMode`), on a seated stream (`NotSeated`). `LeaveStage` passes from the seat's member or the host (`NotYours`), `SetSeatLevel` from any member. The host stamps the sender from the connection, never from the message. `SetSeatLevel` clamps to `MAX_SEAT_LEVEL` (100), and the wire boundary rejects anything above it.
- A seat frees when its share stops, its queue runs out, or its member leaves the room. An away member keeps the seat through the grace period. A seated queue plays its owner's tracks, so up to four tracks play at once. `Skip` ends any of them.

## 0.4.0 peers

Multi takes `audiomosh/26`. `/21`, which #144 added, shipped in the dev builds from 0.4.1-dev.98, so it keeps the layout it had, and `/22` to `/25` are the steps of the changes that land before Multi. On a connection before `/26` the host sends 0.4.0's shapes (`wire::v20`), with song progress from `/21`. Multi shows as Open, the one stage is the receiver's own seat or else the first seat, its fans are only the members who love that seat's song, and seat levels never go out. `StageFull` goes out as `WrongMode`. A new member that joins a 0.4.0 host reads its one stage as one seat at full level. `downgrade/wire-interop.sh` joins the `v0.4.0` CLI to a Multi host and checks that it stays connected and sees Open with one stage.

## Not in this change

- #147 redraws the header's mode control and the source rows. Multi's place in them and their texts were agreed with that session.
- Settings' start mode does not offer Multi, because the persisted `hostMode` must not gain a value 0.4.0 cannot read.

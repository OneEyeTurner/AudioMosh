# Transfer host: the host hands the room to a member and stays

Status: proposal, for the owner's sign-off. Nothing is built yet. `index.html` is the prototype. Open it in a browser: no server and no network needed.

The owner asked: "Add a transferhost button". Today the room moves only when its host leaves (graceful hand-off) or crashes (fail-over). This design lets a host who stays in the room give the host role to a member it picks, and stay as a guest.

## The flow

1. The host opens **Everyone here**, picks a member who is connected and not away, and confirms.
2. The host applies `room::transfer(state, to)`: `host = to`, the term rises by one, and an heir equal to `to` is cleared, exactly as `move_host` does. Unlike `move_host`, the old host stays a member at its index, with its shares, queue entries, vote and join order. Nobody leaves.
3. The host sends that snapshot to every guest as an ordinary `HostMsg::State`, waits up to 2 s (`MOVE_WAIT`) for each guest to close, and closes the rest with `CLOSE_MOVED` and the new host's index, as a graceful leave does.
4. The host keeps its endpoint and its key. Its driver goes to `Search::handed_off` with the snapshot as its trusted state, the path every other guest takes after a hand-off: it dials the new host on its key every 250 ms.
5. The member picked reads a snapshot that names it and runs today's `promote`. Since the snapshot already names it as host, `promote` removes nobody and does not raise the term again. It marks every other member away until each reconnects, and its gate vouches for every member of the snapshot, the old host included.
6. Each guest, the old host included, gets its own index back, because the new host's `join` finds its key. `migrate::accepts` passes: the new host is a member of the trusted state, the offered state names it as host, the term is the same, and the state lists the guest at its index.

### Proof

The shape holds. Two pieces of evidence:

- `crates/mosh-core/tests/transfer_shape.rs` builds the transfer snapshot by hand and runs it only through code that v0.4.0 runs unchanged: the wire's state check, `promote`, `join` and `migrate::accepts`. A picked member on 0.4.0 takes the room and lets the old host back in at its index with its share and songs. A property test checks, over random rooms, that taking the old host out of a transferred room gives the room a graceful leave makes, apart from the epoch and the former-host keys a leave records. Breaking `transfer` (no term rise, or dropping votes) fails it.
- An engine spike (not in this PR; its numbers are under The gap) ran the flow with real iroh endpoints on loopback: audio went both ways after the transfer, the old host came back at its index, not away, with its share and its queue entry, its old invite stopped working, and the new host could invite.

On main today, the room reducer, the wire, the gate and the engine's host, guest, search and driver code (`mosh-core`'s `room.rs`, `wire.rs`, `invite.rs`, `migrate.rs`; `mosh-engine`'s `host.rs`, `guest.rs`, `search.rs`, `room.rs`) are byte-identical to v0.4.0: `git diff v0.4.0 -- <file>` is empty for each. So the picked member's side of the flow and every other guest's side is the 0.4.0 code.

### The shape I rejected

Run `move_host` toward the chosen member, and let the old host rejoin on its `former` key. That removes the old host from the state, so its shares and queue entries go, its vote clears, a stage on its share moves away, and it comes back as a new member at a new index, the youngest in line. Keeping the old host as a member costs one new reducer function and keeps all of that.

## What the old host keeps

| Part | After a transfer | Why |
|---|---|---|
| Index, name, alien, join order | Kept | It never leaves the state, so it keeps its place in the line. A host that opened the room is the oldest member, first in line after any heir. |
| Shares | Kept, and a stage on its share stays there | Its sources stay in the state. The driver restates them to the new host, which finds nothing to change. |
| Queue entries, the song that plays | Kept | The entries stay in the state under the same index, so the queue task's map from entries to files stays valid. The files never left its machine. A song that plays goes on playing; the room misses the gap. |
| Vote, the "loves the song" flag | Kept | The vote is in the state. The flag is restated, as after any host change. |
| Favorites, settings, `known.json` | Kept | Local files. |
| Invite links, knocks | Lost | They live in the old host's gate, and every link names the old host's address. A knock is closed with `CLOSE_MOVED` and reads "The host changed. Ask for a new link." |
| Kicked and denied devices | Lost | Host-only, as after any host change (`host-migration.md`, Invites, item 5). |
| Ask to Join on Discord | Moves with the role | See Invites and Discord. |
| Intent rate limits, pending presses, the songs board | Start fresh | Host-local, as after any host change. Each sharer restates its song. |
| Round robin turn | Restarts | `promote` restarts it on the new host's clock, as today. |
| Heir | Kept, unless it was the new host | As `move_host`. The new host can pick another. |

## The gap

A transfer is as quiet as a graceful leave. Measured with an engine spike on loopback, release build: a host, Ann (who takes the room), Bo, and Cy. A sender plays one 20 ms frame every 20 ms and Bo counts what arrives. Median of 10 runs per case, range in brackets:

| Case | Longest silence | Frames lost | Everyone back |
|---|---|---|---|
| No host change (3 runs) | 20.9 ms (20.8–21.6) | 0 | |
| Graceful leave, Cy's share on stage | 20.8 ms (20.6–40.7) | 0 (1 in one run) | 4.9 ms |
| Transfer, Cy's share on stage | 20.7 ms (20.6–39.9) | 0 (1 in one run) | 5.9 ms |
| Transfer, the old host's share on stage | 20.7 ms (20.6–40.5) | 0 (1 in one run) | 5.7 ms |

The longest silence is one frame interval in all four cases, the baseline included, and one run in ten loses one frame. On loopback every member is back in about 5 ms, inside one frame, so the frame clock is what the number shows. Across the internet each member's silence grows by its own dial to the new host, for a leave and a transfer alike. The cases ran one after another, not interleaved; their medians sit within 0.2 ms of each other.

Two things for the build:

- In the spike, the old host dials the new host only after every guest has closed, up to `MOVE_WAIT`. On loopback that costs nothing. On a real network the old host's share would come back one slow guest later than the rest, so the build dials as soon as the new host's connection closes.
- If the old host's first dial reaches the new host before it has promoted, the next try comes 250 ms later. The spike never hit this: the promotion took 0.4 ms.

## Invites and Discord

- **Links.** The old host's links stop working, because they name its address and it no longer hosts. I pick no automatic link: one nobody received helps nobody, and "a new host makes no invite until the person copies one" stays true. The confirm says so, the new host's toast offers **Copy invite link**, and the new host's invite panel says that the old links stopped working.
- **Knocks.** A friend knocking at the old host stops with "The host changed. Ask for a new link." The confirm names whoever is knocking.
- **Discord.** Nothing new to build. The presence follower runs the Ask to Join offer only "while both settings are on and this member hosts". So the old host's follower takes its join code away and its status goes from Hosting to Listening, and the new host's follower starts an offer if the new host turned Ask to Join on itself. The confirm tells the old host that Ask to Join leaves its profile, when it was on.

## Friends on 0.4.0

No wire change, no new message, no ALPN number. A friend on 0.4.0 can be picked: it promotes with today's code and lets the old host back in. A guest on 0.4.0 follows with today's code. Its toast reads 0.4.0's hand-off line, "Ada left. Bo is hosting now.", while Ada stays in its list; updating fixes the words. A 0.4.0 host has no Make host action, so only a new build starts a transfer. Nothing here needs the shared `audiomosh/21` bump.

## The UI

`index.html` shows each window (the host, the member picked, another guest, a guest on 0.4.0) at each step (before, pick, confirm, handing over, after), with three placements for the action and two confirms. It draws #147's top bar, where Everyone here becomes a popover.

- **Action.** A: the crown opens a small menu, **Make host now** and **Make next host**, with Kick beside it. B: its own button, a crown with an arrow, beside the crown and Kick. C: one More menu that holds all three.
- **Confirm.** Inline in the popover under the member's row, like Kick's, or a dialog. Either says: the new host gets the host's controls; your invite links stop working; who is knocking; Ask to Join leaves your Discord; you stay with your shares and songs. The button reads **Handing over…** until the old host is back in as a guest.
- **Toasts.** Everyone else: "Bo is the host now." The old host: "Bo is the host now. You are still in the room." The new host: "You're the host now. Ada handed you the room." with **Copy invite link**.
- **Keyboard and screen readers.** The crown is a menu button (`aria-haspopup="menu"`): Enter opens it on its first item, arrows move, Escape closes it and returns to the crown. Picking moves focus to the confirm's main button. Escape or Cancel returns it to the crown. A reconnecting member's item stays focusable with `aria-disabled` and says why. When the room moves, the popover closes, focus goes to **Everyone here**, and the toast is a polite status that takes no focus. The prototype runs this path.

## Open questions, each with my pick

1. Where does Make host live? **Pick A, the crown menu.** Both host-role choices sit under one crown and say how they differ, the row keeps two buttons, and Kick stays one click away. B puts two crowns side by side, and C hides Kick one level down.
2. Confirm inline or as a dialog? **Pick inline**, like Kick. Bo can hand the room back, so a modal over the popover is more weight than the action needs.
3. Should the new host get a link made for them? **Pick no.** Their toast offers Copy invite link.
4. Should the old host become the next host, so a crash of the new host gives the room back? **Pick no change.** The heir stays as it was. With no heir, a host that opened the room is already first in line by join order.
5. Can a friend on 0.4.0 be picked? **Pick yes**, with no hint: the host cannot see a member's version, and the transfer works. That friend cannot hand the room back with a button until they update. They can still leave, which hands it on.
6. Does the placement in #147's popover suit that session? **Pick the crown menu in Everyone here.** I asked #147. If #147 is building its popover when this build starts, this build stacks on it. If not, the same menu goes on today's member rows in `Members.svelte`, and #147 carries it into the popover.

## The build, after sign-off

- `mosh-core`: `room::transfer`, with unit tests and this property test moved into `room.rs`'s proptest over its `arb_op`.
- `mosh-engine`: `Room::transfer(to)`, the host actor's transfer and the driver's move to `Search::handed_off`. An engine test: transfer, audio both ways, the old host a guest at its index with its share and songs, and the gap no longer than a graceful leave's.
- `app/src-tauri`: a `transfer_host` command. `room://host-changed` says whether the old host stayed, so `notice.ts` can say "Bo is the host now."
- `app/src`: the crown menu, the confirm and the toasts in the member list (#147's popover once it lands).
- The verify skill: a journey with the app hosting and a `mosh join` peer. The app makes the peer host, then the journey checks audio both ways and that the app shows itself as a guest.
- `ARCHITECTURE.md` (Host migration) and `docs/design/host-migration.md` describe the transfer. The prototype goes.

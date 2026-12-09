# Host migration: the room outlives its host

Status: implemented. Graceful hand-off and fail-over shipped as the two PRs at the end. Transfer, where the host hands the room on and stays, is described under Transfer. "Hand-off" here always means the host moving. It is unrelated to the stage hand-off of `stage-handoff.md`.

Invites (P18) replaced the room secret after this design was written. Read each "until invites ship" and each mention of the secret as already past: a new host lets its room's members and the old host back in on their keys (`Gate::vouch`), followers and searchers send an all-zero token that no invite has, and a stranger with an old link is refused. As item 8 of Invites says, `Probe` carries nothing: a host answers one only for a key that may rejoin it on its own, and a searcher only for a key in its trusted state. Each host change also keeps the old host's key in `RoomState::former` (the last 4), and every later host vouches for those keys, so an old host that comes back after two host changes still finds the room. A host that turns off all its links, or kicks the device, takes those keys out of `former`, so a host it locked out stays out after the next host change. Fail-over took `audiomosh/4`. `ARCHITECTURE.md` (Host migration) describes the code as it is.

## The problem

A room is a host star. The host is member 0, runs the reducer, stamps every datagram, and is the only peer each guest connects to. When the host leaves, crashes or loses its network, every guest gets "host closed the connection" and the room is gone. `ARCHITECTURE.md` lists host handoff as a later upgrade. The owner asked for it.

Two goals, in this order:

1. **Graceful hand-off.** The host leaves on purpose (Leave, or closing the app). It names a successor, hands it the room, and tells every guest where to go. Nobody does anything, and audio resumes within a few seconds.
2. **Fail-over.** The host vanishes without warning. Guests find the successor on their own after a timeout, and the room carries on. A host that comes back later steps down.

Every member already holds the room secret, because each joined with the ticket, and the invite design (`invites.md`) lets a member return on its key alone. Either way any member can check a returning member the way the host does. What a member lacks today is the authority to host: the room state names no host, and guests know only the host's address.

## What the user sees

- The members list marks the host with the crown, as now, and the next host with "Next host". The host can pick the next host with **Make next host** on a member. Otherwise it is the member who has been in the room the longest.
- The host's **Leave** says "The room continues with Bo." Beside it, **End room for everyone** ends the room as Leave does today.
- When the host changes, a notice says "Ada left. Bo is hosting now.", or "Lost Ada. Bo is hosting now." after a fail-over. The new host reads "You are hosting now."
- While a member looks for the room it shows "Reconnecting…". If it finds nothing within 60 s, the room ends for it with "Lost the connection to the room."
- In a room of two, the guest of a host that vanished keeps looking for that host for 60 s, then the room ends for it. Graceful hand-off works in a room of two.
- The invite shown in the room always points at the current host. An invite copied before a host change stops working: copy it again. Once the invite links of `invites.md` ship, guests show no invite, links die with the host that made them, and the new host makes new ones.

## Terms

| Word | Meaning |
|---|---|
| **host** | The member that runs the reducer and that every other member connects to. |
| **term** | A counter in the room state. It rises by one on every host change. `epoch` still counts state changes within a term. |
| **line** | The order in which members would take over: the host's pick first, then the others by join order, oldest first. The host is not in it. Away members are. |
| **successor** | The first member of the line that the host still hears from. |
| **away** | A member whose connection dropped and that the host keeps for a grace period, so it can come back with its index, sources and queue entries. |
| **trusted state** | The last `RoomState` a member received from a host it was connected to. Every check a member makes about a new host is against this state. |
| **rank** | The order between two live hosts of one room: the higher term wins, and at equal terms the host with the lower key wins. Only a host with no guests uses it, to decide whether to step down. |

## Room state

`RoomState` gains the host and the term, and each member gains its join order, an address, and an away mark:

```rust
pub struct RoomState {
    pub epoch: u64,                     // +1 on every change, as now
    pub term: u64,                      // +1 on every host change
    pub host: MemberIdx,                // replaces the HOST_IDX constant
    pub heir: Option<MemberIdx>,        // the host's pick for the next host
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode,
    pub stage: Option<StreamKey>,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
    pub next_join: u64,                 // join order for the next new member
}
pub struct Member {
    pub peer: PeerId, pub name: String,
    pub sources: BTreeMap<SourceId, SourceInfo>, pub vote: Option<StreamKey>,
    pub joined: u64,                    // join order, lower is older
    pub addr: PeerAddr,                 // a hint for reaching this member when it hosts
    pub away_until: Option<u64>,        // host clock; set while its connection is down
}
pub struct PeerAddr { pub relay: Option<String>, pub direct: Vec<SocketAddr> }
```

**Member indices stay put.** A host change keeps every member's `MemberIdx`. The alternative, renumbering so the new host is 0, would invalidate every `StreamKey`, vote, queue owner, local volume, solo pick and the queue task's map from entries to files. With `host` in the state, nothing that names a member changes. `HOST_IDX` goes away. The reducer checks `from == state.host` for `SetMode`, `RemoveQueued` of another's entry and the new `SetHeir`. The UI reads `host` from the state instead of assuming 0.

**Join order.** `MemberIdx` is the smallest free index, so it is not join order. `join` stamps `joined = next_join` and increments it. A member who reconnects keeps its `joined`. One who left and rejoins is the youngest.

**The line** is a pure function, `room::succession(&RoomState) -> Vec<MemberIdx>`: `heir` first if it is a member other than the host, then every other member except the host, by `(joined, idx)`. Away marks do not change it. Joins append to it and leaves cut from it without reordering the rest, so two snapshots of one room order any two members the same way unless their heirs differ. Fail-over relies on that: every member derives the same order without a vote, even when members hold snapshots a few epochs apart.

**`SetHeir(Option<MemberIdx>)`** is a host-only intent. The heir must be another member that is not away, else `BadHeir`. `repair` clears an heir who left or became host.

**Addresses.** A member reports a hint for its own address in `Hello`: its home relay URL, and nothing else. iroh authenticates every endpoint by its key, and with relays on it also looks a key up through n0's address service, so a member can always be dialed by key alone and the hint only saves a lookup. A dialer uses a relay hint only if that URL is in its own endpoint's relay map, so a member cannot point others at a server it runs. Direct addresses are sent and used only by endpoints bound without relays, which today means tests on loopback. So members learn each other's relay region and never each other's IP addresses from the state. The boundary limits are a relay URL of at most 256 printable ASCII characters and at most 8 direct addresses.

**Away.** `away_until` is set by the host from its own clock. `join` from the same peer clears it, so a member that reconnects within the grace keeps its index, join order, sources, votes and queue entries. `tick` removes members whose `away_until` has passed, which drops their sources and queue entries as `leave` does today. The name stays reserved while away, so nobody takes it during the gap. Away members keep their sources listed and the stage stays where it is, because after a fail-over every member is away for a few seconds and most come back. Round robin picks only members that are not away for the next turn. In Queue mode the host can Skip a head whose owner is away. The grace is 20 s.

A guest that says `Bye` leaves at once, as now. A guest whose connection fails or closes any other way is marked away instead (with fail-over). As now, only the reader of a member's current session can do either, so the old reader of a replaced connection never marks the new one.

`validate_state` adds: `host` and `heir` are members, the host is not away, and every address is within limits. The largest valid state grows by about 7 KiB (16 members with full addresses) and still fits one 256 KiB frame.

## Accepting a new host

A member accepts a Welcome from an endpoint it dialed only if all of these hold, checked by the pure `migrate::accepts(trusted, dialed, me, you, offered)`:

- The dialed endpoint's key, which iroh verified in the TLS handshake, belongs to a member of the trusted state.
- The offered state names that same endpoint as its host.
- The offered term is at least the trusted term, and at most 16 (`MAX_TERM_STEP`) above it.
- The offered state lists this member under the `you` index, with this member's own key.

A member dials only after it lost or left its host. So a member hosting at the trusted term is either that same host, or a rival from a double promotion whose own host this member can no longer reach. Either is the room to join, so the key does not matter here. A lower term is an old host, and is refused. The cap keeps a member from pushing the term to `u64::MAX`: terms rise by one per host change, so an honest room stays far below it within the windows below.

A member sends the room secret only to an endpoint whose key is in its trusted state. A guest never connects to anything but a host, so it never sends the secret to an endpoint that was not a member.

## Graceful hand-off

The host leaves (Leave, closing the app, `mosh` exiting) with "end for everyone" off, which is the default.

1. The host picks the first member of the line that is not away. With none, the room ends as today.
2. It applies `room::move_host(&mut state, to)`: `host = to`, `term += 1`, the old host is removed with its sources and queue entries, and the heir is cleared if it was `to`. The removal repairs the stage, as any leave does. Like every change, it bumps the epoch.
3. It sends this snapshot to every guest as an ordinary `HostMsg::State`.
4. A guest that reads a state naming another host closes its connection to the old host. The guest closes because only the reader knows it has the state: a QUIC close from the sender can discard data the reader's app has not read yet. The old host waits up to 2 s (`MOVE_WAIT`) for every guest to close, then closes the rest with the close code `CLOSE_MOVED`, whose reason bytes carry the new host's index, and closes its endpoint.
5. The guest now compares the named host with itself:
   - **It is the new host.** It runs `room::promote(&mut state, me, now_ms, now_ms + AWAY_GRACE)`: every other member is away until it reconnects, and a round-robin turn restarts at `now + turn_ms`, because `next_at_ms` was on the old host's clock. Then it starts hosting on the same endpoint with the same secret and this state.
   - **It is not.** It dials the new host with `Hello { secret, name, addr }`, retrying every 250 ms. The new host refuses connections until it has switched, so the first tries may fail. After 4 s (`DIAL`) without a Welcome, the guest searches as in a fail-over, with the named host as the host it lost.
6. The new host's `join` finds each returning peer, clears its away mark and gives back its index. The guest checks the Welcome as above. If it passes, the guest swaps its link to the new connection, sends its last subscription set again, restates its own sources, and emits `RoomEvent::HostChanged`.

A guest that gets `CLOSE_MOVED` before it read the state takes the new host from the close reason and does step 5 with its trusted state. If the reason is missing or names no member, it searches. When that guest is the new host itself, it promotes from its trusted state: `promote` sees the old host still named, removes it and raises the term, which gives the same host and term as `move_host`. Changes the old host made after that state, such as a last vote or queue entry, are lost, as in a fail-over.

The host picks a member that is not away, but a member that crashed less than 8 s ago is not marked away yet. A hand-off to it costs the guests 4 s of dialing, then a fail-over from the hand-off state.

**Restating sources.** A member is the authority on its own sources. After it reaches a new host, it compares the sources the new host lists for it with the sources it has, and sends `Publish` or `Unpublish` for each difference. In a graceful hand-off they match. After a fail-over they may not, because the successor's last snapshot can lag the old host's.

**Subscriptions** live in each host's router, per connection, and do not carry over. The room handle remembers the last set the session asked for and sends it to every new host, its own router included when it is the one promoted.

## Transfer

A host that stays in the room can give the host role to a member it picks, and stay as a guest. Today the room moves only when its host leaves (graceful hand-off) or crashes (fail-over). A transfer is a graceful hand-off in which the old host does not leave.

### Flow

1. In **In the room**, the host opens the crown menu of a member who is connected and not away, picks **Make host now**, and confirms. `Room::transfer(to)` asks the host's actor, which applies `room::transfer(state, to)`. `to` is the host, absent or away: `TransferError::Refused(Reject::BadHeir)`, and nothing changes. `Reject` is on the wire, so the rule has no variant of its own.
2. `room::transfer` sets `host = to`, raises the term by one, and clears an heir equal to `to`, as `move_host` does. Unlike `move_host`, the old host stays a member at its index, with its shares, queue entries, vote and join order. Nothing goes to `former`, because nobody leaves.
3. The old host sends that state to `to` alone, as an ordinary `HostMsg::State` on `to`'s control stream. A guest that reads a state naming another host closes its connection with code 0 and reason `moved`, as in a hand-off, and every version since 0.4.0 does.
4. The old host waits up to 2 s (`MOVE_WAIT`) for that close. Only `moved` counts: see "When the member does not take the room". Then it publishes the state to every other guest, answers `Ok`, and returns from `Actor::run` with the state. A task it leaves behind holds the other guests' connections, gives them `MOVE_WAIT` to close, and closes any still open with `CLOSE_MOVED` and the new host's index. A close from the old host before then could discard a state a guest has not read yet. So the old host dials the new host one hop after the new host reads the state, not after the slowest guest.
5. The driver searches with `Search::handed_off` on that state, the path every other guest takes after a hand-off. The old host dials the new host on its key every 250 ms, and the new host's refusals during its first 4 s do not count, because it refuses until it has read the state.
6. The member picked reads a state that names it and runs `promote`. The state already names it as host, so `promote` removes nobody and does not raise the term again. It marks every other member away until each reconnects, and its gate vouches for every member of the state, the old host included.
7. Each guest, the old host included, gets its own index back, because the new host's `join` finds its key. `migrate::accepts` passes: the new host is a member of the trusted state, the offered state names it as host, the term is the same, and the state lists the guest at its index.

A guest that reads the state tells a transfer from a leave by the old host's key, which the state still lists. Its `HostChanged` says `how: Stayed`. The old host's own event is `{ from: None, how: Stayed }`. A guest that got `CLOSE_MOVED` before the state cannot tell, and reports a leave.

The driver keeps the old host's endpoint open until the task from step 4 ends, at most `MOVE_WAIT`. Without that wait, a host that left the moment its transfer returned closed its endpoint at once, and a guest could lose the state and fail over instead: 18 of 200 runs of `a_host_that_leaves_as_its_transfer_returns_still_hands_over_the_room` saw `how: Lost`, and none of 320 did after. That host stops searching before it joins the new host, so it says no goodbye there, and the new host lists it as away for `AWAY_GRACE`.

### When the member does not take the room

The member picked can leave just as the room comes to it, or go silent inside the 8 s before anyone notices, while it still counts as connected. The old host sees a close other than `moved` (`CLOSE_LEFT`, a failed connection), or no close within 2 s. Nobody else has seen the state that names it, because the others get it only after `moved`. The old host takes the room back with `room::transfer` to itself: the term rises again, it keeps its index, shares, queue entries and vote, and it goes on hosting. `Room::transfer` answers `TransferError::NotTaken`, and the app says "Bo did not take the room. You are still the host." A member that left goes through its leave. A member still open is lost like any silent guest: away for `AWAY_GRACE`, closed with code 0, so it comes back to the old host at its index. It never gets `CLOSE_MOVED` with its own index, which would make it promote on its own.

The other guests read the take-back as an update, not a move. A guest counts a move only when the state names another host, so a higher term under the same host leaves its connection alone (`a_failed_transfer_leaves_the_other_guests_where_they_are`). A guest that lost its connection while the transfer failed finds the same host and reports `Reconnected`, because it compares the host's key, not the term (`a_guest_away_during_a_failed_transfer_comes_back_reconnected`). A 0.4.0 guest counts a new term as a move too, so it still closes with `moved`, finds the same host again and shows a host-change toast once.

Before this, the old host left with the state at once and searched for a host that never promoted. In a room of two nobody else was in line to promote (`a_room_of_two_never_promotes`), so it lost the room, its shares and its queue after `SEARCH_MS`. `tests/transfer.rs` holds both cases in a room of two: a member that never reads, and one that closes with `CLOSE_LEFT` once it reads the state. Each failed before the change, with the old host never hosting again.

One race is left. A member that read the state and closed with `moved`, but whose close the old host never got, promotes alone at the lower term. A lone host probes its away members, the old host answers at the higher term, and the member yields and joins it (from the code in `Actor::probe` and `migrate::yields`; no test drives it). A new host that crashes right after its `moved` close is a fail-over: every other guest, the old host among them, holds the state that names it, and after the 4 s turn searches the line as in any fail-over (from the code; no test drives it either).

### What the old host keeps

| Part | After a transfer | Why |
|---|---|---|
| Index, name, alien, join order | Kept | It never leaves the state, so it keeps its place in the line. A host that opened the room is the oldest member, first in line after any heir. |
| Shares | Kept, and a stage on its share stays there | Its sources stay in the state. The driver restates them to the new host, which finds nothing to change. |
| Queue entries, the song that plays | Kept | The entries stay in the state under the same index, so the queue task's map from entries to files stays valid. The files never left its machine. |
| Vote, the "loves the song" flag | Kept | The vote is in the state. The flag is restated, as after any host change. |
| Favorites, settings, `known.json` | Kept | Local files. |
| Invite links, knocks | Lost | They live in the old host's gate, and every link names the old host's address. A knock is closed with `CLOSE_MOVED` and reads "The host changed. Ask for a new link." |
| Kicked and denied devices | Lost | Host-only, as after any host change (Invites, item 5). |
| Intent rate limits, pending presses, the songs board | Start fresh | Host-local, as after any host change. Each sharer restates its song. |
| Round robin turn | Restarts | `promote` restarts it on the new host's clock. |
| Heir | Kept, unless it was the new host | The new host can pick another. |

### The gap

A transfer is as quiet as a graceful leave. Measured with a throwaway engine spike on loopback, release build: a host, Ann (who takes the room), Bo and Cy. A sender plays one 20 ms frame every 20 ms and Bo counts what arrives. Median of 10 runs per case, range in brackets:

| Case | Longest silence | Frames lost | Everyone back |
|---|---|---|---|
| No host change (3 runs) | 20.9 ms (20.8 to 21.6) | 0 | |
| Graceful leave, Cy's share on stage | 20.8 ms (20.6 to 40.7) | 0 (1 in one run) | 4.9 ms |
| Transfer, Cy's share on stage | 20.7 ms (20.6 to 39.9) | 0 (1 in one run) | 5.9 ms |
| Transfer, the old host's share on stage | 20.7 ms (20.6 to 40.5) | 0 (1 in one run) | 5.7 ms |

The longest silence is one frame interval in all four cases, the baseline included. On loopback every member is back in about 5 ms, inside one frame, so the frame clock is what the number shows. Across the internet each member's silence grows by its own dial to the new host, for a leave and a transfer alike. The cases ran one after another, not interleaved. The spike made the old host dial the new host only after every guest had closed, which on a real network would bring the old host's share back one slow guest later than the rest. The build dials once the new host's own connection closes (step 4). Since the state goes to the new host first, the other guests read it one round trip later, after its `moved` close, which on loopback is well under one frame (inferred, not measured again), and `tests/transfer.rs` holds a guest that never reads and checks the old host is back as a guest within 1.5 s, short of `MOVE_WAIT`. That test also checks that Bo hears the old host's share again within 1 s of the call, a loose bound for a debug build that guards against a regression, not a measurement.

If the old host's first dial reaches the new host before it has promoted, the next try comes 250 ms later. The spike never hit this: the promotion took 0.4 ms.

### Invites and Discord

- **Links.** The old host's links stop working, because they name its address and it no longer hosts. No link is made for the new host: one nobody received helps nobody, and a new host makes no invite until the person copies one. The old host's confirm says so, and the new host's toast offers **Copy invite link**.
- **Knocks.** A friend knocking at the old host stops with "The host changed. Ask for a new link." The confirm names whoever is knocking.
- **Discord.** Nothing to build. The presence follower runs the Ask to Join offer only while both settings are on and this member hosts. The old host's follower takes its join code away and its status goes from Hosting to Listening, and the new host's follower starts an offer if the new host turned Ask to Join on itself. The confirm tells the old host that Ask to Join leaves its profile, when it was on.

### Friends on 0.4.0

No wire change, no new message, no ALPN number. A friend on 0.4.0 can be picked: it promotes with today's code and lets the old host back in. `crates/mosh-core/tests/transfer_0_4_0.rs` runs the transferred state through the code 0.4.0 runs (the wire's state check, `promote`, `join`, `accepts`). A guest on 0.4.0 follows with today's code, and its notice reads the hand-off line, "Ada left. Bo is hosting now.", while Ada stays in its list. A 0.4.0 host has no Make host action, so only a new build starts a transfer.

## Fail-over

### Noticing

Before fail-over a vanished host was noticed after QUIC's 30 s idle timeout. The endpoint gets an 8 s idle timeout and a 1 s keep-alive. QUIC restarts the idle timer when it sends after hearing nothing (RFC 9000, section 10.1), so a silent host is noticed 8 to 9 s after its last packet. Audio datagrams and snapshots also count as traffic. A connection that closes with `CLOSE_KICKED` or after `Bye` ends the room for that member as now. A connection that fails any other way starts a search.

### Searching

A member that lost its host looks for the room for up to 60 s (`SEARCH`). Its candidates, from its trusted state, are the old host first, then the members ahead of it in the line: `migrate::candidates(trusted, me)`. The old host comes first because the commonest cause is the member's own network, and then the old host is still there.

The member dials its candidates in order. A dial is a normal join: `Hello`, then the Welcome is checked as above. Each candidate gets a turn of 4 s (`DIAL`). A candidate that answers `Rejected(NotHosting)`, or that cannot be reached, is dialed again every 250 ms until its turn is up: it may be searching too, and about to host. A guest that is still connected to its host refuses the connection outright, as guests do now, and that ends its turn at once. A refusal is not a failure: it shows that a live host exists somewhere. Any other candidate fails when its turn ends without a Welcome. So a round costs 4 s per candidate that is gone or searching, and nothing for one that refuses.

After a round in which no candidate ahead of it was hosting, the member also dials every member behind it, all at once, for one turn. Those answer only if they host: a member behind it never promotes on its dial (below). This finds a host that a stale heir hid from it. Then it starts the next round. If the search ends without a host, the room ends for the member with "Lost the connection to the room."

The moment a member promotes or accepts a Welcome, it drops every dial still in flight.

### Promotion is lazy

A member that lost its host accepts connections while it searches. The key of a connection is known once its TLS handshake completes, and the searcher closes any whose key is not in its trusted state before it reads a `Hello`. When a member of its trusted state dials it, with the right secret until invites ship, it promotes itself (`room::promote`, which removes the old host and raises the term) and admits the dialer as the first guest, but only if:

- the dialer is behind it in its own line,
- in its last round, every candidate ahead of it failed and none refused, and
- its search has run for at least 5 s (`SETTLE`), longer than the turn on the old host, so a blip at the host does not move the room.

Otherwise it answers `NotHosting`. When two members dial each other at once, which takes snapshots that disagree about the heir, each may see the other as behind it. Then only the one with the lower key may promote, and the other answers `NotHosting` and takes the Welcome its own dial gets. Nobody promotes alone, so a member whose own network dropped never starts a room of one at a higher term.

The first member of the line has only the old host ahead of it. Every searcher behind it dials it second, so everyone who can reach it lands there. If it is gone, the next member in line becomes eligible once it has failed both, and the searchers behind it reach it next. A member promotes only for a dialer behind it, and of two members that dial each other only the lower key promotes, so two members never promote on each other's dials. Two can promote at once only when their snapshots disagree about the heir, and each is dialed by a third member.

The old host dialing a searcher does not promote it. The searcher answers `NotHosting`, and keeps dialing the old host itself, which is its first candidate.

**A room of two does not fail over.** The guest's only candidate is the old host, and nobody else could dial it. It searches for 60 s, which covers a host whose network blipped, and then the room ends for it. Promoting alone would cost the rule above, and a room of one has nothing to carry over.

### Stepping down

A host steps down only when it has lost the room: it has no connected guest. That happens to an old host that comes back after a fail-over, or one whose own network dropped. A host that still has guests never steps down, so a member cannot take a healthy room by answering a probe. In a room of two the guest can make itself away, and then take the room this way. That is a residual risk.

While a host has no connected guest it probes, every 3 s, each away member and each member in its lost list: the members whose grace ran out in the last 5 minutes, at most 16. A probe is a fresh connection with `GuestMsg::Probe { secret }`. An endpoint that is hosting the same room checks the secret like a `Hello` and answers `HostMsg::Claim { term }`. A searcher answers `NotHosting`. Anything else closes or refuses the probe. The host dialed the probed member by key, so the claim comes from a member it knew.

If the claim outranks the host's own state (a higher term, or the same term and a lower key) and is at most `MAX_TERM_STEP` above its term, the host stops hosting and joins the claimant as a guest. It checks the Welcome against the claim: the same host, at least the claimed rank. It was removed from that room, so it joins as a new member with a new index, restates its sources, and its old queue entries stay behind.

## Failure cases

| Case | What happens |
|---|---|
| The host leaves on purpose | Graceful hand-off. Audio resumes when each guest has dialed the new host, typically under 2 s. |
| The host crashes or loses its network | Guests notice within 8 to 9 s. The successor's turn on the old host ends at 4 s, and it is eligible 5 s into its search. The others' turns on the old host end at 4 s too, and their turn on the successor runs from 4 s to 8 s, so they reach it once it is eligible. About 13 to 15 s in all, with the dial and the spread in when members notice. This holds while members notice within 3 s of each other, which the 1 s keep-alive gives. A member that noticed later falls through to the next round. |
| The successor is gone too | Searchers spend 4 s more on it. The next in line has failed both by then and promotes on the first dial. About 4 s more per gone member. |
| A guest missed the hand-off snapshot | The old host closes it with `CLOSE_MOVED` and the new host's index. |
| The host hands off to a member that just crashed | Guests dial it for 4 s, then fail over from the hand-off state. About 10 s more. |
| A guest's own network drops | It searches. Nobody behind it promotes, because those members still have their host and refuse it. When its network returns within 60 s it reaches the old host. Within the grace it gets its index, sources and queue entries back. After that it joins as a new member. |
| The old host comes back after a fail-over | It has no connected guest, so it probes its former guests, finds the new host's claim at a higher term, and joins the new room as a guest. Guests never dial it, because it is not in the new room's state. This needs the new host to be a member the old host knew. If the room has since moved to someone who joined later, the old host finds nobody and stays alone. |
| The old host sleeps for minutes | On waking its connections fail, it is alone, and it probes its lost list for 5 minutes. |
| A room of two loses its host | The guest searches for 60 s and the room ends for it. |
| A partition splits the room | The side with the host keeps it. The other side elects a host only if two of its members can reach each other for longer than about 13 s, say two friends whose shared link to the host's region fails while the relay still connects them. After the partition heals, a host left with no guests steps down. Two hosts that both have guests stay two rooms, and nothing merges them. Members can rejoin the other with an invite. |
| Two members promote at once | Needs snapshots that disagree about the heir, so a `SetHeir` reached some members and not others just before the host died. A searcher joins whichever it reaches. If both hosts keep guests, two rooms remain. |
| A stale heir hides the host | A member whose snapshot predates a `SetHeir` never dials the new heir as a candidate. After a round with no host ahead of it, it dials the members behind it and finds the heir hosting. |
| A member joined just before the host died | Searchers whose snapshot lacks it close its connections. It reaches a member that knows it, or the old host's successor once that one hosts, since the successor's state is the newest. Failing that, its room ends after 60 s. |
| The successor promotes and then crashes | Members who reached it search its state, where every other member is in the line, and their candidates are its host, then those ahead of them. Members still searching the old state go on down the old line. Both lines agree, so they meet at the next live member, and the term check lets them join it whatever its key. |
| A kicked member tries to host | It is not in the state of anyone whose snapshot is newer than the kick, so they never dial it, close its connections before `Hello` and refuse its Welcome. A member whose snapshot predates the kick, and whose host dies in that moment, could accept it. |
| A stranger answers at a member's address | The TLS handshake fails, because the stranger lacks the member's key. The searcher never sends the secret and tries the next candidate. |

## What carries over

| Part of the room | Graceful hand-off | Fail-over |
|---|---|---|
| Members, indices, names, join order | Yes. The old host leaves. | Yes, as of the successor's last snapshot. The old host is removed. |
| Sources | Yes, and each member restates its own. | Yes, and each member restates its own, which repairs a lagging snapshot. |
| Stage | Yes, unless it was the old host's stream. Then `repair` moves it by the mode's rules. | Same. |
| Mode | Yes. A round-robin turn restarts. | Same. |
| Votes | Yes. Votes for the old host's streams clear. | Same. |
| Queue | Yes, without the old host's entries. Files stay on their owners' machines. | Yes, as of the successor's last snapshot. |
| Subscriptions | Each member sends its set again. | Same. |
| Local volumes, listen mode | Kept by each member. | Same. |
| Room secret | Same secret. Once invites ship, there is none. | Same. |
| Invites, knocks, kicked devices | Lost: they live on the old host. The new host makes new invites. | Same. |
| Intent rate limits, drop counters | Start fresh at the new host. | Same. |
| Invite | Points at the new host. | Same. |

## Security

The trust model does not change: holding the room secret admits a peer, and admitted members are friends. What is new is that any admitted member may become host.

- **Only a member can become host.** A member accepts a new host only if its key is in the trusted state, and iroh's TLS handshake proves the key. A stranger with no key in that state cannot be dialed by name, cannot pass the handshake at a member's address, and cannot make a member send it the secret.
- **Only a member can make a member host.** Promotion needs a member behind the searcher in its trusted line, proven by its key, and today also the right secret, checked in constant time, after the searcher has failed every candidate ahead of it. A searcher closes other keys right after the TLS handshake, before it reads a `Hello`. A kicked member gets nothing.
- **Terms stop old hosts.** A member refuses a host at a lower term than the one it trusts, or one that jumps more than 16 terms. An old host that returns is not in the new room's state, and joins it as a guest when its probes find it.
- **A guest cannot take a healthy room.** A host steps down only when it has no connected guest, and only for a claim from a member it dialed itself.
- **The handshake limits stay.** A searcher accepts through the same path as a host: `Hello` or `Probe` within 4 s, at most 64 waiting, the oldest evicted first, the same transport limits. A guest connected to its host still refuses every incoming connection.
- **Boundary parsing stays.** The new fields and messages, `Probe`, `Claim` and `NotHosting` included, go through `Message::validate` at decode with the limits above. `Claim` and `NotHosting` go out only after the secret check, so a stranger learns nothing about the room.
- **Addresses stay private.** The state carries relay URLs, and a dialer uses only those in its own relay map. No member learns another's IP address from the state.
- **No secrets in logs.** `RoomSecret` and `RoomTicket` keep their redacting `Debug`. Nothing new prints a ticket.
- **The host's datagram stamping stays.** Each host stamps the sender from the connection, as now.

Residual risks, accepted:

- Any admitted member can become host and then has the host's powers: kick, set the mode, see each guest's address. The host can steer this with **Make next host**.
- A hostile member can claim to host and hand a searching member a made-up room at a higher term. Any member can do this to any searcher that has spent a round failing the old host and every member ahead of it, because the searcher then dials the members behind it too.
- Until invites ship, a kick removes a member from the state but not the secret it holds. It can join the room again with any ticket, as today. Either way it can host only for members whose snapshot predates the kick, if the host dies in that moment.
- In a room of two, the guest can drop its own connection, answer the lone host's probe with a higher term, and take the room.
- A flood of connections can fill the 64 handshake slots of a new host or a searcher while members return, as it can for any host today. A slot is held through the TLS handshake, since only then is the key known. Evicting strangers before members is later work.
- A partition can leave two rooms.
- Any member can slow a fail-over. A member that refuses a searcher's dial blocks promotion for that round, and a former member on a lone host's lost list can answer its probe with a claim. Either costs the room a round or a step-down, and both need a member's key, so they stay within the trust model.

## Timing

| Constant | Value | Why |
|---|---|---|
| QUIC idle timeout | 8 s (was 30 s) | Notices a silent host. Eight keep-alives fit in it. |
| QUIC keep-alive | 1 s (was 5 s) | Keeps an idle room's connections alive, and caps how long the idle timer restarts after the last packet, so a silent peer is noticed within 9 s. |
| `MOVE_WAIT` | 2 s | How long the old host waits for guests to take the hand-off. |
| `DIAL` | 4 s | One candidate's turn, enough for a dial through a relay. |
| `SETTLE` | 5 s | No promotion before this much search, so a short blip at the host does not move the room. |
| `SEARCH` | 60 s | How long a member looks for the room before it gives up. |
| `AWAY_GRACE` | 20 s | How long a host keeps a member whose connection dropped. Longer than the gap between the first and last members to reach a new host. |
| `PROBE_EVERY` | 3 s | How often a host with no guests probes away and lost members. |
| `LOST_FOR` | 5 min | How long a host keeps a member whose grace ran out in its lost list. |
| `MAX_TERM_STEP` | 16 | The most a term may rise between two states a member accepts. |

The idle timeout and keep-alive go in the endpoint's transport config. iroh's own per-path keep-alive (5 s) and path idle timeout (15 s) stay as they are, since the connection-wide values are the shorter ones.

Engine tests use the production values, and the slow ones run in parallel. The killed-host test checks 16 s: the 13 to 15 s bound, plus a second for a loaded CI runner. A lost round would take about 18 s, so the check still catches one.

## Wire changes

- `RoomState` and `Member` as above. `GuestMsg::Hello` gains `addr`. `Intent::SetHeir`. `Reject::BadHeir`. The close code `CLOSE_MOVED`. The next ALPN number: `audiomosh/2` if this lands before the invites wire change.
- With fail-over: `GuestMsg::Probe` (with nothing in it, since invites), `HostMsg::Claim { term }`, `HostMsg::Ended`, `Reject::NotHosting` and the close code `CLOSE_LEFT`, and the next ALPN number again (`audiomosh/4`).

Peers on different versions part at the TLS handshake, as now. Auto-update keeps the bump cheap.

## Engine shape

`Room` stays one handle for both roles, but its role can now change while it lives. One driver task owns the endpoint, the secret, the state watch, the audio and event channels and the local command queue, and runs one of three modes: host (the current actor), guest (the current guest task), or search. Each mode returns a transition instead of closing the endpoint. Every mode accepts through iroh's cancel-safe `accept`, so a connection that arrives during a swap waits for the next mode instead of being lost.

- **One state watch.** The room handle and every mode publish to the same watch. States are ordered by (term, epoch), not epoch alone, because after a fail-over the successor's epoch can be lower than one a guest already saw. A Welcome always replaces the value. The UI orders states the same way.
- **The link swaps.** `Room::send_audio` reads the current link through a read lock, because a source thread may send while the link swaps. That thread is a normal thread, not an audio callback, and the callbacks still never lock, allocate or block. The write section only swaps a pointer, and the old connection's tasks are dropped with it.
- **`me` can change.** `Room::me()` reads an atomic, because a member that rejoins as new gets a new index. On `HostChanged` with a new index the session drops its queue's file table and per-stream gains, and publishes its sources and queue again.
- **Commands during a search** are dropped. The handle replays the last subscription set and the member's sources to the next host.
- **Leaving.** `Room::leave` hands off. `Room::end_on_leave(true)` makes it end the room for everyone instead.
- **The invite follows the host.** Until invites ship, the handle rebuilds the shown ticket from the host's key, its relay hint if that URL is in the endpoint's relay map, and the secret.

Pure logic lives in `mosh-core`: `succession`, `move_target`, `move_host`, `promote` and away expiry in `tick` in `room`; `accepts`, `candidates`, promotion eligibility, `rank` and the claim rule in `migrate`. Time enters as `now_ms`.

## Invites

`docs/design/invites.md` replaces the room secret with invite tokens that only the host checks, adds host approval, and keeps the gate (invites, knocks, and admitted, kicked and denied devices) on the host. It keeps "every invite dies with its host" and leaves persistent rooms for later. The two designs fit like this:

1. **Members return on their key.** Invites decision 6 lets a member rejoin on its key alone, whatever token it brings, because the QUIC handshake proves the key. A new host does the same for every member in its state, and a searcher promotes only for a key in its trusted state. So migration needs no shared secret. Until invites ship, members also send the room secret, and every host checks it as today.
2. **Invites die at a host change, members do not.** The gate is host-only, and every invite names the old host's address, so the new host starts with no invites and no knocks. Before it accepts its first connection, it builds its gate's admitted devices, all vouched for, from: every member of the state it promoted from, the old host, and its own lost list. So members, a stepping-down old host and a member whose grace ran out all rejoin on their key without a link, as migration needs. A member the old host had already dropped, or a host two changes back, is not on that list and needs a new link. The invites engine PR tests that a promoted host admits these keys without a link and asks anyone else for a live invite.
3. **A joiner without a Welcome stops.** A guest knocking at the old host, or still waiting for its Welcome, has no room state to follow. When it gets `CLOSE_MOVED` it ends the join with "The host changed. Ask for a new link." The old host closes knocks with `CLOSE_MOVED` too. The invites engine PR tests this for a knock.
4. **Only the host invites.** Until invites ship, the room shows every member the current host's ticket, built from the state, as every member holds the ticket today. Once invites ship, guests show none, and the new host makes new links from its invite panel.
5. **Kicks do not carry over.** Kicked and denied devices are host-only. After a host change a kicked device needs a new invite from the new host, and with approval on by default it has to knock, so the new host sees it. A bounded kicked list in `RoomState` would close that, and is later work.
6. **One ALPN sequence.** Migration changes the wire twice (hand-off, then fail-over) and invites once. Whichever of those PRs lands next takes the next free `audiomosh/N`, and the one that lands later edits its own doc's number (`invites.md` names `audiomosh/2` and the `mosh2` prefix today).
7. **`Hello` carries both.** With both landed, `Hello { invite: InviteToken, name, addr: PeerAddr }`.
8. **Probes need no secret once invites land.** `Probe` then carries nothing. A host answers one only from a key in its current state, its lost list, or the host it took over from, and a searcher answers `NotHosting` only to a key in its trusted state. Membership by key is then the only gate on everything in this design, as on a member's rejoin in `invites.md`.

## Adversarial review

A reviewer on another model family attacked the first draft of this design. Each finding and what changed:

| # | Finding | Resolution |
|---|---|---|
| F1 | Must fix. The step-down snapshot (equal term, other host) failed the accept rule, so guests were stranded. | A host with guests never steps down, so there is no step-down snapshot. `accepts` takes any term at least the trusted one (see R1). Rank, (term, then lower key), settles claims between live hosts only. Property tests check that rank is a strict total order and that `accepts` follows the term. |
| F2 | Must fix. Any away member could answer a probe with a high term and take a healthy room. | A host steps down only with no connected guest, only for a member it dialed, and never for a jump of more than 16 terms. |
| F3 | Must fix. With two or more survivors, they dialed each other and both promoted. | Searchers dial the old host and members ahead of them first. A member promotes only for a dialer behind it in its line, after every candidate ahead of it failed, and 5 s into its search. |
| F4 | Must fix. A room of two never fails over. | Accepted and stated. Self-promotion would let an isolated member start a room of one. Graceful hand-off covers two. |
| F5 | Must fix. The UI and `publish` compared epochs only, so a lagging successor's state was dropped. | States are ordered by (term, epoch) in the engine and the UI. One watch for every mode. A Welcome always replaces. |
| F6 | Must fix. A QUIC close can discard the hand-off state before the guest reads it. | The guest closes after reading. The host waits up to 2 s, then closes stragglers with `CLOSE_MOVED` and the new host's index in the reason. |
| F7 | Should fix. The line depended on away marks, so members disagreed about it. | The line ignores away marks. Only the host's choice of hand-off target skips away members. |
| F8 | Should fix. Member-supplied addresses could point dialers at any server or IP, and leaked IPs. | Hints carry only the relay URL, used only if it is in the dialer's relay map. Direct addresses only on relay-less test endpoints. The invite is built from validated hints. |
| F9 | Should fix. After the grace both sides forgot each other, so a returning host never stepped down. | A lost list keeps expired members for 5 minutes, and a host with no guests probes it. |
| F10 | Should fix. A hostile member can pull a searching guest into a fake room. | Reduced: only guests behind it, after failing the old host. Listed as a residual. |
| F11 | Should fix. A short host blip moved the room. A relay dial can take over 3 s. | `SETTLE` of 5 s before any promotion. `DIAL` is 4 s, and a `NotHosting` candidate is asked again within it. |
| F12 | Should fix. A member that rejoins as new keeps state keyed to its old index. | `me` is atomic. On a new index the session drops its file table and gains and publishes again. |
| F13 | Should fix. Stage and queue stall on away members. | Grace cut to 20 s. Round robin skips away members. The host can Skip an away head. The stage stays, since most away members return within seconds. |
| F14 | Should fix. A kick does not revoke, and any-member minting defeats approval and revocation. | `invites.md` has since landed: tokens stay on the host and die with it, members return on their key, and only the host invites. The Invites section says how migration fits it. |
| F15 | Nice. A handshake flood can evict the promoting dial. | Searchers close non-member keys after the TLS handshake (see R6). Evicting strangers first is later work, listed as a residual. |
| F16 | Nice. Engine hazards: lock scope, accept across a mode swap, commands during search, rate limit reset. | A cancel-safe accept in every mode, a tiny swap, commands dropped during search with subscriptions and sources replayed, and buckets reset only with the host. |
| F17 | Nice. Stale doc rows and `ARCHITECTURE.md` text. | Failure table redone. `ARCHITECTURE.md` changes (Topology, App shell, Security) land with each implementation PR. |

A second review, of the revised design in the PR, found:

| # | Finding | Resolution |
|---|---|---|
| R1 | Must fix. `accepts` by rank stranded a member when its promoted host died and the only live rival at the same term had a higher key. | `accepts` compares terms only. A member dials only after losing its host, so a same-term rival is the room to join. |
| R2 | Must fix. In a room of two a hostile guest can go away, answer the probe and take the room. | Stated in Stepping down and the residual risks. |
| R3 | Should fix. A member with a stale heir never dialed the new heir, which was behind it in its line. | After a round with no host ahead, a searcher dials the members behind it. A member promotes only for a dialer behind it, so this cannot promote anyone. |
| R4 | Should fix. Two friends cut off together can fork the room for good. | Stated with that example in the failure table. A merge rule would give guests the power F2 took away. |
| R5 | Should fix. A member with a snapshot older than a kick could accept the kicked member as host. | Stated in the failure table and the residual risks. |
| R6 | Should fix. iroh shows a connection's key only after its TLS handshake, so "before the handshake" was wrong. | Reworded: searchers close non-member keys after the handshake, before `Hello`. The flood residual says slots are held through the handshake. |
| R7 | Should fix. A hand-off to a member that just crashed had no bound. | Guests dial the named host for 4 s, then fail over from the hand-off state. Stated in the failure table. |
| R8 | Should fix. A new host that missed the snapshot promotes from older state. | Stated, with what is lost and how `promote` matches `move_host`. |
| R9 | Should fix. The old host finds the room only if it knew the new host. | Stated in the failure table. |
| R10 | Should fix. Away versus removal was unspecified. | `Bye` removes. Any other loss marks away. Only the current session's reader does either. |
| R11 | Nice. The 13 s bound left out the dial and skew. | 13 to 15 s, and the test checks 16 s to allow for a loaded runner. |
| R12 | Nice. Old invites dying was only in the Invites section. | Also in What the user sees. |
| R13 | Nice. The idle timeout and keep-alive settings. | Set in the transport config; iroh's per-path values stay. |
| R15 | Nice. Say that the new messages are validated. | Stated in Security. |

Its re-review approved the revision and found:

| # | Finding | Resolution |
|---|---|---|
| R16 | Should fix. With the behind round, any member can capture any searcher with a made-up room. | The residual says so. A searcher reaches the behind round only after a full round with no host ahead. |
| R17 | Should fix. Two members whose lines disagree can promote on each other's behind-round dials. | Of two members that dial each other, only the lower key promotes. A member drops its dials once it promotes or joins. The fail-over PR tests crossing dials. |
| R18 | Should fix. The round length was unclear, and refusals could cost full turns. | A refusal ends the turn at once. An unreachable or searching candidate is retried for its 4 s turn. |
| R19 | Nice. The hand-off PR's 15 s and step 5's 4 s disagreed. | The 15 s applies only until fail-over ships. |
| R20 | Nice. A test that a lower term is never accepted. | `accepts_follows_the_term` checks every pair of terms. |
| R21 | Nice. A member that joined after a searcher's snapshot. | Stated in the failure table. |
| R22 | Nice. The 13 to 15 s bound assumes members notice within about 3 s of each other. | Stated. |
| R23 | Should fix. A refusal counted as a failure, so a member could promote beside a live host that a stale heir hid. | A refusal ends the turn but blocks promotion for that round, and the member goes on to the behind round. The fail-over PR tests it. |
| R24 | Nice. Say what happens when the search runs out. | The room ends for the member. |

After `invites.md` landed, a review of how the two fit found:

| # | Finding | Resolution |
|---|---|---|
| I1 | Must fix. With invites, a stepping-down old host and lost-list members are not members of the new host's state, so they could not rejoin without a link. | A promoted host vouches for every member of the state it promoted from, the old host and its lost list, before it accepts. The invites engine PR tests it. |
| I2 | Should fix. The ALPN sequence named two numbers for three wire PRs. | Whichever lands next takes the next free number, and the later doc edits its own. |
| I3 | Should fix. A knocker or a joiner without a Welcome had no rule for `CLOSE_MOVED`. | It ends the join with "The host changed. Ask for a new link." Tested with knocks in the invites engine PR. |
| I4 | Nice. The probe rule could answer kicked ex-members. | Narrowed to current members, the lost list and the host taken over from. |
| I5 | Nice. Text that holds only while the secret exists. | Made conditional on invites not having shipped. |

## What ships and what follows

1. This design.
2. `feat(engine): hand the room to a successor when the host leaves`. The state fields, `SetHeir`, `move_host`, `promote`, `accepts`, the driver with host and guest modes, restating sources, `CLOSE_MOVED`, the UI notice, the Leave text, **End room for everyone**, and the invite that follows the host. The next ALPN. This PR has no search yet, so a guest keeps dialing the new host for 15 s, then leaves the room.
3. `feat(engine): fail over to the successor when the host vanishes`. The idle timeout, search, lazy promotion, away for dropped guests, probes, the lost list, rank and stepping down. The next ALPN.

Each PR adds its failing tests first: reducer and property tests for the line, terms and rank; engine tests on loopback with real iroh endpoints where the host leaves or is killed and guests end up in one room under the right host with state carried over within a bounded time; and an engine test where a stranger claims to be the host and is refused.

## What the owner tests by hand

- Three app instances on one machine (`MOSH_IDENTITY`), or three machines. The host shares a tone, a guest queues a file. The host clicks Leave. The notice names the new host, the queue and the guest's share carry on, and audio resumes within a few seconds.
- The same, with **End room for everyone**. Everyone returns to the lobby.
- Kill the host process (Task Manager, `kill -9`, Force Quit). Within about 15 s the guests show the new host and audio resumes.
- Turn off one guest's Wi-Fi for 10 s. It shows "Reconnecting…", then rejoins under the same host with its share. The others see it as reconnecting meanwhile.
- Put the host's laptop to sleep for a minute after the others moved on. On wake it joins the new room as a guest.
- Three app instances. The host shares a tone and queues a file, opens a guest's crown menu in **In the room**, picks **Make host now**, and confirms. The guest becomes the host, the old host stays in the list at its place with its share and song, audio goes on, and the old host's invite link no longer admits anyone.

# Host migration: the room outlives its host

Status: proposed. This change adds the design. Graceful hand-off and fail-over follow as two PRs (see the end). "Hand-off" here always means the host moving. It is unrelated to the stage hand-off of `stage-handoff.md`.

## The problem

A room is a host star. The host is member 0, runs the reducer, stamps every datagram, and is the only peer each guest connects to. When the host leaves, crashes or loses its network, every guest gets "host closed the connection" and the room is gone. `ARCHITECTURE.md` lists host handoff as a later upgrade. The owner asked for it.

Two goals, in this order:

1. **Graceful hand-off.** The host leaves on purpose (Leave, or closing the app). It names a successor, hands it the room, and tells every guest where to go. Nobody does anything, and audio resumes within a few seconds.
2. **Fail-over.** The host vanishes without warning. Guests find the successor on their own after a timeout, and the room carries on. A host that comes back later steps down.

Every member already holds the room secret, because each joined with the ticket. So any member can check joiners the way the host does. What a member lacks today is the authority to host: the room state names no host, and guests know only the host's address.

## What the user sees

- The members list marks the host with the crown, as now, and the next host with "Next host". The host can pick the next host with **Make next host** on a member. Otherwise it is the member who has been in the room the longest.
- The host's **Leave** says "The room continues with Bo." Beside it, **End room for everyone** ends the room as Leave does today.
- When the host changes, a notice says "Ada left. Bo is hosting now.", or "Lost Ada. Bo is hosting now." after a fail-over. The new host reads "You are hosting now."
- While a member looks for the room it shows "Reconnecting…". If it finds nothing within 60 s, the room ends for it with "Lost the connection to the room."
- In a room of two, the guest of a host that vanished keeps looking for that host for 60 s, then the room ends for it. Graceful hand-off works in a room of two.
- The invite shown in the room always points at the current host.

## Terms

| Word | Meaning |
|---|---|
| **host** | The member that runs the reducer and that every other member connects to. |
| **term** | A counter in the room state. It rises by one on every host change. `epoch` still counts state changes within a term. |
| **line** | The order in which members would take over: the host's pick first, then the others by join order, oldest first. The host is not in it. Away members are. |
| **successor** | The first member of the line that the host still hears from. |
| **away** | A member whose connection dropped and that the host keeps for a grace period, so it can come back with its index, sources and queue entries. |
| **trusted state** | The last `RoomState` a member received from a host it was connected to. Every check a member makes about a new host is against this state. |
| **rank** | The order between two claims to host one room: the higher term wins, and at equal terms the host with the lower key wins. |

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

`validate_state` adds: `host` and `heir` are members, the host is not away, and every address is within limits. The largest valid state grows by about 7 KiB (16 members with full addresses) and still fits one 256 KiB frame.

## Rank

A claim to host is the pair (term, host key). One total order decides between claims everywhere it matters: which Welcome a member accepts, which host steps down, and what a stepping-down host tells its guests. The higher term wins. At equal terms the lower key wins. Two hosts at the same term exist only after two members promote at once, and the key settles them the same way at every member.

A member never accepts a term more than 16 (`MAX_TERM_STEP`) above the term it trusts. Terms rise by one per host change, so an honest room cannot outrun that within the windows below, and a member cannot push the term to `u64::MAX` and wedge the order.

## Accepting a new host

A member accepts a Welcome from an endpoint it dialed only if all of these hold, checked by the pure `migrate::accepts(trusted, dialed, me, you, offered)`:

- The dialed endpoint's key, which iroh verified in the TLS handshake, belongs to a member of the trusted state.
- The offered state names that same endpoint as its host.
- The offered rank is at least the trusted rank. Equal means the same host, so a member can reconnect to the host it had.
- The offered term is at most `MAX_TERM_STEP` above the trusted term.
- The offered state lists this member under the `you` index, with this member's own key.

A member sends the room secret only to an endpoint whose key is in its trusted state. A guest never connects to anything but a host, so it never sends the secret to an endpoint that was not a member.

## Graceful hand-off

The host leaves (Leave, closing the app, `mosh` exiting) with "end for everyone" off, which is the default.

1. The host picks the first member of the line that is not away. With none, the room ends as today.
2. It applies `room::move_host(&mut state, to)`: `host = to`, `term += 1`, the old host is removed with its sources and queue entries, and the heir is cleared if it was `to`. The removal repairs the stage, as any leave does. Like every change, it bumps the epoch.
3. It sends this snapshot to every guest as an ordinary `HostMsg::State`.
4. A guest that reads a state naming another host closes its connection to the old host. The guest closes because only the reader knows it has the state: a QUIC close from the sender can discard data the reader's app has not read yet. The old host waits up to 2 s (`MOVE_WAIT`) for every guest to close, then closes the rest with the close code `CLOSE_MOVED`, whose reason bytes carry the new host's index, and closes its endpoint.
5. The guest now compares the named host with itself:
   - **It is the new host.** It runs `room::promote(&mut state, me, now_ms, now_ms + AWAY_GRACE)`: every other member is away until it reconnects, and a round-robin turn restarts at `now + turn_ms`, because `next_at_ms` was on the old host's clock. Then it starts hosting on the same endpoint with the same secret and this state.
   - **It is not.** It dials the new host with `Hello { secret, name, addr }`, retrying every 250 ms. The new host refuses connections until it has switched, so the first tries may fail. After 15 s without a Welcome, the guest searches as in a fail-over.
6. The new host's `join` finds each returning peer, clears its away mark and gives back its index. The guest checks the Welcome as above. If it passes, the guest swaps its link to the new connection, sends its last subscription set again, restates its own sources, and emits `RoomEvent::HostChanged`.

A guest that gets `CLOSE_MOVED` before it read the state takes the new host from the close reason and does step 5 with its trusted state. If the reason is missing or names no member, it searches.

**Restating sources.** A member is the authority on its own sources. After it reaches a new host, it compares the sources the new host lists for it with the sources it has, and sends `Publish` or `Unpublish` for each difference. In a graceful hand-off they match. After a fail-over they may not, because the successor's last snapshot can lag the old host's.

**Subscriptions** live in each host's router, per connection, and do not carry over. The room handle remembers the last set the session asked for and sends it to every new host, its own router included when it is the one promoted.

## Fail-over

### Noticing

Today a vanished host is noticed after QUIC's 30 s idle timeout. The endpoint gets an 8 s idle timeout and a 2 s keep-alive, so a silent host is noticed within about 8 s. Audio datagrams and snapshots also count as traffic. A connection that closes with `CLOSE_KICKED` or after `Bye` ends the room for that member as now. A connection that fails any other way starts a search.

### Searching

A member that lost its host looks for the room for up to 60 s (`SEARCH`). Its candidates, from its trusted state, are the old host first, then the members ahead of it in the line: `migrate::candidates(trusted, me)`. It never dials a member behind it. The old host comes first because the commonest cause is the member's own network, and then the old host is still there.

The member dials its candidates in order and goes round again until the search ends. A dial is a normal join: `Hello`, then the Welcome is checked as above. Each candidate gets up to 4 s (`DIAL`). A candidate that answers `Rejected(NotHosting)` is alive and searching too, so it is asked again every 250 ms until its 4 s are up. A guest that is still connected to its host refuses the connection outright, as guests do now.

### Promotion is lazy

A member that lost its host accepts connections while it searches. It refuses at once any endpoint whose key is not in its trusted state, before the `Hello`. When a member of its trusted state, other than that state's host, dials it with the right secret, it promotes itself (`room::promote`, which removes the old host and raises the term) and admits the dialer as the first guest, but only once it is eligible:

- it has dialed every candidate ahead of it and none was hosting, and
- its search has run for at least 5 s (`SETTLE`).

Until then it answers `NotHosting`. Nobody promotes alone, so a member whose own network dropped never starts a room of one at a higher term.

The first member of the line has only the old host ahead of it. Every searcher behind it dials it second, so everyone who can reach it lands there. If it is gone, the next member in line becomes eligible once it has failed both, and the searchers behind it reach it next. Because members dial only ahead of themselves, two members never dial each other, and two can promote at once only when their snapshots disagree about the heir.

The old host dialing a searcher does not promote it. The searcher answers `NotHosting`, and keeps dialing the old host itself, which is its first candidate.

**A room of two does not fail over.** The guest's only candidate is the old host, and nobody else could dial it. It searches for 60 s, which covers a host whose network blipped, and then the room ends for it. Promoting alone would cost the rule above, and a room of one has nothing to carry over.

### Stepping down

A host steps down only when it has lost the room: it has no connected guest. That happens to an old host that comes back after a fail-over, or one whose own network dropped. A host that still has guests never steps down, so no member can make a healthy host give up its room.

While a host has no connected guest it probes, every 3 s, each away member and each member in its lost list: the members whose grace ran out in the last 5 minutes, at most 16. A probe is a fresh connection with `GuestMsg::Probe { secret }`. An endpoint that is hosting the same room checks the secret like a `Hello` and answers `HostMsg::Claim { term }`. A searcher answers `NotHosting`. Anything else closes or refuses the probe. The host dialed the probed member by key, so the claim comes from a member it knew.

If the claim outranks the host's own state and is at most `MAX_TERM_STEP` above its term, the host stops hosting and joins the claimant as a guest. It checks the Welcome against the claim: the same host, at least the claimed rank. It was removed from that room, so it joins as a new member with a new index, restates its sources, and its old queue entries stay behind.

## Failure cases

| Case | What happens |
|---|---|
| The host leaves on purpose | Graceful hand-off. Audio resumes when each guest has dialed the new host, typically under 2 s. |
| The host crashes or loses its network | Guests notice within about 8 s. The successor fails the old host and is eligible 5 s into its search. The others fail the old host and reach the successor about then. About 13 s in all. |
| The successor is gone too | Searchers spend 4 s more on it. The next in line has failed both by then and promotes on the first dial. About 4 s more per gone member. |
| A guest missed the hand-off snapshot | The old host closes it with `CLOSE_MOVED` and the new host's index. |
| A guest's own network drops | It searches. Nobody behind it promotes, because those members still have their host and refuse it. When its network returns within 60 s it reaches the old host. Within the grace it gets its index, sources and queue entries back. After that it joins as a new member. |
| The old host comes back after a fail-over | It has no connected guest, so it probes its former guests, finds the new host's claim at a higher term, and joins the new room as a guest. Guests never dial it, because it is not in the new room's state. |
| The old host sleeps for minutes | On waking its connections fail, it is alone, and it probes its lost list for 5 minutes. |
| A room of two loses its host | The guest searches for 60 s and the room ends for it. |
| A partition splits the room | The side with the host keeps it. The other side elects a host only if two of its members can reach each other. After the partition heals, a host left with no guests steps down. Two hosts that both have guests stay two rooms. Members can rejoin the other with an invite. |
| Two members promote at once | Needs snapshots that disagree about the heir, so a `SetHeir` reached some members and not others just before the host died. Members who reach both accept the higher rank. If both hosts keep guests, two rooms remain. |
| The successor promotes and then crashes | Members who reached it search its state, where every other member is in the line, and their candidates are its host, then those ahead of them. Members still searching the old state go on down the old line. Both lines agree, so they meet at the next live member. |
| A kicked member tries to host | It is not in anyone's trusted state, so nobody dials it, its dials are refused before `Hello`, and no one accepts its Welcome. |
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
| Room secret | Same secret. | Same secret. |
| Intent rate limits, drop counters | Start fresh at the new host. | Same. |
| Invite | Points at the new host. | Same. |

## Security

The trust model does not change: holding the room secret admits a peer, and admitted members are friends. What is new is that any admitted member may become host.

- **Only a member can become host.** A member accepts a new host only if its key is in the trusted state, and iroh's TLS handshake proves the key. A stranger with no key in that state cannot be dialed by name, cannot pass the handshake at a member's address, and cannot make a member send it the secret.
- **Only a member can make a member host.** Promotion needs the right secret, checked in constant time, from a member of the searcher's trusted state that is not its old host, after the searcher has failed every candidate ahead of it. A searcher refuses other keys before the `Hello`. A kicked member gets nothing.
- **Rank stops old hosts.** A member refuses a host that ranks below the one it trusts, or that jumps more than 16 terms. An old host that returns is not in the new room's state, and joins it as a guest when its probes find it.
- **A guest cannot take the room.** A host steps down only when it has no connected guest, and only for a claim from a member it dialed itself.
- **The handshake limits stay.** A searcher accepts through the same path as a host: `Hello` or `Probe` within 4 s, at most 64 waiting, the oldest evicted first, the same transport limits. A guest connected to its host still refuses every incoming connection.
- **Boundary parsing stays.** The new fields and messages are checked at decode with the limits above. `Claim` and `NotHosting` go out only after the secret check, so a stranger learns nothing about the room.
- **Addresses stay private.** The state carries relay URLs, and a dialer uses only those in its own relay map. No member learns another's IP address from the state.
- **No secrets in logs.** `RoomSecret` and `RoomTicket` keep their redacting `Debug`. Nothing new prints a ticket.
- **The host's datagram stamping stays.** Each host stamps the sender from the connection, as now.

Residual risks, accepted:

- Any admitted member can become host and then has the host's powers: kick, set the mode, see each guest's address. The host can steer this with **Make next host**.
- A hostile member can refuse to drop a guest that dials it during a search, promote itself, and hand that guest a made-up room. Only guests behind it in line ever dial it, and only after they failed the old host.
- A kick removes a member from the state but not the secret it holds. It cannot host, promote anyone or reach a searcher, but it can join the room again with any ticket, as today.
- A flood of strangers can fill a new host's 64 handshake slots while its members return, as it can for any host today. Searchers refuse strangers before the `Hello`. Evicting strangers before members is later work.
- A partition can leave two rooms.

## Timing

| Constant | Value | Why |
|---|---|---|
| QUIC idle timeout | 8 s (was 30 s) | Notices a silent host. Four keep-alives fit in it. |
| QUIC keep-alive | 2 s (was 5 s) | Keeps an idle room's connections alive and timed. |
| `MOVE_WAIT` | 2 s | How long the old host waits for guests to take the hand-off. |
| `DIAL` | 4 s | One candidate's turn, enough for a dial through a relay. |
| `SETTLE` | 5 s | No promotion before this much search, so a short blip at the host does not move the room. |
| `SEARCH` | 60 s | How long a member looks for the room before it gives up. |
| `AWAY_GRACE` | 20 s | How long a host keeps a member whose connection dropped. Longer than the gap between the first and last members to reach a new host. |
| `PROBE_EVERY` | 3 s | How often a host with no guests probes away and lost members. |
| `LOST_FOR` | 5 min | How long a host keeps a member whose grace ran out in its lost list. |
| `MAX_TERM_STEP` | 16 | The most a term may rise between two states a member accepts. |

Engine tests shorten these through a test-only timing setting. One test keeps the production values and checks the 13 s bound for a killed host.

## Wire changes

- `RoomState` and `Member` as above. `GuestMsg::Hello` gains `addr`. `Intent::SetHeir`. `Reject::BadHeir`. The close code `CLOSE_MOVED`. The ALPN becomes `audiomosh/2`.
- With fail-over: `GuestMsg::Probe { secret }`, `HostMsg::Claim { term }` and `Reject::NotHosting`. The ALPN becomes `audiomosh/3`.

Peers on different versions part at the TLS handshake, as now. Auto-update keeps the bump cheap.

## Engine shape

`Room` stays one handle for both roles, but its role can now change while it lives. One driver task owns the endpoint, the secret, the state watch, the audio and event channels and the local command queue, and runs one of three modes: host (the current actor), guest (the current guest task), or search. Each mode returns a transition instead of closing the endpoint. One accept loop serves every mode, so a connection that arrives during a swap is not lost.

- **One state watch.** The room handle and every mode publish to the same watch. States are ordered by (term, epoch), not epoch alone, because after a fail-over the successor's epoch can be lower than one a guest already saw. A Welcome always replaces the value. The UI orders states the same way.
- **The link swaps.** `Room::send_audio` reads the current link through a read lock, because a source thread may send while the link swaps. That thread is a normal thread, not an audio callback, and the callbacks still never lock, allocate or block. The write section only swaps a pointer, and the old connection's tasks are dropped with it.
- **`me` can change.** `Room::me()` reads an atomic, because a member that rejoins as new gets a new index. On `HostChanged` with a new index the session drops its queue's file table and per-stream gains, and publishes its sources and queue again.
- **Commands during a search** are dropped. The handle replays the last subscription set and the member's sources to the next host.
- **Leaving.** `Room::leave` hands off. `Room::end_on_leave(true)` makes it end the room for everyone instead.
- **The invite follows the host.** The handle rebuilds the shown ticket from the host's key, its relay hint if that URL is in the endpoint's relay map, and the secret.

Pure logic lives in `mosh-core`: `succession`, `move_host`, `promote` and away expiry in `tick` in `room`; `rank`, `accepts`, `candidates`, promotion eligibility and the claim rule in `migrate`. Time enters as `now_ms`.

## Invites

A parallel session is redesigning invites: an https link with the invite in the fragment, expiring and revocable invites, and host approval. A host change moves the address an invite points at, so the two designs must fit. Its `docs/design/invites.md` has not landed yet. These are the constraints host migration puts on it, and what it proposes:

1. **The shared secret is the weak point.** Today the room secret admits anyone who holds it, a kick does not revoke it, and every member holds it so that any of them can host. Host approval, expiry and revocation cannot rest on a secret every member can use to mint tickets.
2. **Members and strangers should prove different things.** Proposal: a returning member proves itself by its key, which TLS already shows, against the state. Only a stranger presents an invite. Then a successor needs no secret to readmit members.
3. **Invite state lives in `RoomState`.** Fail-over starts from the successor's last snapshot, so anything the host keeps only in memory is lost when it vanishes. Per-invite tokens go in the state as hashes, with expiry in wall-clock time, because the host clock changes with the host. Revocations go there too. Approvals waiting for an answer may be lost on a host change: the joiner retries.
4. **Only the host mints.** An invite names the current host and is minted from the state. Showing the current host's invite to members, as this design does, gives them nothing they lack today: the shared secret already admits.
5. **Old invites die at a host change.** They name the old host. An invite that lists several endpoint keys (the host, then the line) survives one change. Keys only, never member-supplied addresses: a joiner finds each key through iroh's lookup.
6. **Rotation.** When a kick or a revocation should bite, the host rotates the secret and sends the new one to the remaining members inside their encrypted control streams. A successor takes over with the newest one it got.

Until both designs land, the ticket format does not change, and migration works with today's tickets for everyone already in the room.

## Adversarial review

A reviewer on another model family attacked the first draft of this design. Each finding and what changed:

| # | Finding | Resolution |
|---|---|---|
| F1 | Must fix. The step-down snapshot (equal term, other host) failed the accept rule, so guests were stranded. | One rank order, (term, then lower key), used by `accepts`, claims and stepping down. A property test checks that rank is a strict total order and that `accepts` follows it. |
| F2 | Must fix. Any away member could answer a probe with a high term and take a healthy room. | A host steps down only with no connected guest, only for a member it dialed, and never for a jump of more than 16 terms. |
| F3 | Must fix. With two or more survivors, they dialed each other and both promoted. | Searchers dial only the old host and members ahead of them. A member promotes only after it failed every candidate ahead of it and 5 s into its search. |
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
| F14 | Should fix. A kick does not revoke, and any-member minting defeats approval and revocation. | The Invites section is rewritten around that: members prove keys, tokens in state, only the host mints, rotation on kick. |
| F15 | Nice. A handshake flood can evict the promoting dial. | Searchers refuse non-member keys before `Hello`. Evicting strangers first at a host is later work, listed as a residual. |
| F16 | Nice. Engine hazards: lock scope, accept across a mode swap, commands during search, rate limit reset. | One accept loop for every mode, a tiny swap, commands dropped during search with subscriptions and sources replayed, and buckets reset only with the host. |
| F17 | Nice. Stale doc rows and `ARCHITECTURE.md` text. | Failure table redone. `ARCHITECTURE.md` changes (Topology, App shell, Security) land with each implementation PR. |

## What ships and what follows

1. This design.
2. `feat(engine): hand the room to a successor when the host leaves`. The state fields, `SetHeir`, `move_host`, `promote`, `rank`, `accepts`, the driver with host and guest modes, restating sources, `CLOSE_MOVED`, the UI notice, the Leave text, **End room for everyone**, and the invite that follows the host. ALPN `audiomosh/2`.
3. `feat(engine): fail over to the successor when the host vanishes`. The idle timeout, search, lazy promotion, away for dropped guests, probes, the lost list and stepping down. ALPN `audiomosh/3`.

Each PR adds its failing tests first: reducer and property tests for the line, rank and terms; engine tests on loopback with real iroh endpoints where the host leaves or is killed and guests end up in one room under the right host with state carried over within a bounded time; and an engine test where a stranger claims to be the host and is refused.

## What the owner tests by hand

- Three app instances on one machine (`MOSH_IDENTITY`), or three machines. The host shares a tone, a guest queues a file. The host clicks Leave. The notice names the new host, the queue and the guest's share carry on, and audio resumes within a few seconds.
- The same, with **End room for everyone**. Everyone returns to the lobby.
- Kill the host process (Task Manager, `kill -9`, Force Quit). Within about 15 s the guests show the new host and audio resumes.
- Turn off one guest's Wi-Fi for 10 s. It shows "Reconnecting…", then rejoins under the same host with its share. The others see it as reconnecting meanwhile.
- Put the host's laptop to sleep for a minute after the others moved on. On wake it joins the new room as a guest.

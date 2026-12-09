# Song progress: how far the song on stage has played

Status: designed and signed off on 2026-12-08, built in #144. The owner asked: "We also don't have a progress bar for the current song. Can we add that?" They picked placement C from the prototype: "I like the C line for song progress. Can it open a scrubber when moused over?"

## The problem

Before this change, a queued track showed elapsed time counted from when the member's window saw the track start. A member who joined mid-track saw only its length. A live share, such as Spotify or mpv, showed no time at all. Every member should see how far the song on stage has played, a member who joins late included, and a 0.4.0 peer must still join the room.

## What the user sees

- **At rest.** The stage card's divider is a 2 px line that fills with the cover's two colors (`--mood-1`, `--mood-2`) as the song plays. One time sits at the line's right end: the time left, as `−2:08`. It is text, so a screen reader reads it as "Time left 2:08". The line itself is hidden from assistive technology.
- **Pointer over the line.** It opens into a 6 px track inside the 24 px of empty space around the divider, so nothing below it moves. A bubble above the pointer shows the time at that point, and the time on the right shows the time left from there. Moving away closes the track, and the right time goes back to the song's.
- **Seeking.** Only the member on stage, on their own queued track, can seek. They get a thumb, and a click or drag moves the song for everyone. Their keyboard reaches the scrubber with Tab: arrow keys move 5 s, Page Up and Page Down 30 s, and focus opens the scrubber as the pointer does. Everyone else gets the preview and no thumb.
- **Paused.** The fill holds and turns grey, like the Paused chip. The preview still works.
- **No timeline.** A share whose player reports no position or no length, a device, or the test tone keeps a plain divider that never opens.
- **Reduced motion.** The fill moves once a second with no easing, and the scrubber opens without a transition.
- **The stage bar.** The player keys are the ones the sharer's player offers (`StageCan`), for every member the room lets press them, the sharer included: Previous shows whenever `can.previous` is true. Play and Pause are one button that shows what a press does: Pause while the song plays, Play while it is paused, and its accessible name says the same. A press still sends `MediaAction::PlayPause`. A share that does not say what it plays tells the room nothing about pause, so its button keeps the combined glyph and the name "Play or pause". The volume is a speaker icon pinned to the bar's right end. Hover or keyboard focus opens it leftwards into the full slider, over the bar, so nothing moves. The sharer of a live share hears none of it and has no volume.
- **Speed.** A queued track's times are the times it takes at its speed: its own time over the speed. A 1:48 track shows 2:07 at 85% and 1:43 at 105%, on the line, in the time left, in the bubble and in the seek, as the queue row already does. A speed change keeps the place in the track, so the line holds still and the time left rescales. A live share plays at its own speed.
- **The effects chip.** On hover or keyboard focus, a tip above the chip lists each effect that is on, with its value: Speed 85%, Pitch −2.8 st (moves with speed), Bass boost +6 dB, Reverb 30%, Loop. It leaves out what is off, and names a preset first. Every member gets it. The chip is a button, so the keyboard reaches it; a screen reader reads its name, "Effects: Slowed + reverb", then the tip, which it describes. A tap pins the tip, and Escape hides it.
- **A 0.4.0 member** sees what it saw before: no time for a live share, and for a queued track the elapsed time from when its window saw the start. In a room whose host runs 0.4.0, this build gets no progress, so the bar keeps its plain divider and a queued track shows its length at its speed.
- **The Listen switch** stays in the stage card's heading until #151 moves listening to the host's mode control. Removing it first would leave no way to pick Mix or go back to Stage.

## The wire

```rust
// mosh_core::progress
pub struct Progress { pub at_ms: u32, pub length_ms: u32, pub paused: bool }

GuestMsg::Progress(SourceId, Option<Progress>)   // where one of my shares is, or None
HostMsg::Progress(StreamKey, Option<Progress>)   // where a share is, or None
```

Both times are in the time the play takes at its rate: a queued track's position and length divided by its speed, a player's position and length divided by its playback rate. So every member advances the line at one millisecond per millisecond, and a speed change sends a new `Progress`. One message is about 15 bytes.

**Limits, checked when a frame is decoded, by the host and by every guest** (`mosh_core::progress::check`):

| Field | Rule |
|---|---|
| `length_ms` | 1 to `MAX_LENGTH_MS`, 24 hours |
| `at_ms` | at most `length_ms` |
| `paused` | a `bool`, which postcard decodes only from 0 or 1 |

## 0.4.0 still joins

Every earlier wire change moved the ALPN, and peers on two versions parted at the TLS handshake. This change keeps the previous version in the room instead:

- `wire::ALPNS` lists `audiomosh/21` and `audiomosh/20`, newest first. The endpoint accepts both, and every dial offers both. iroh 1.6 picks one per connection, and the accepting side's order wins.
- Each side reads `wire::Version` from `conn.alpn()`.
- `Message::since` names the version each message needs. The `Progress` variants need `V21`; everything 0.4.0 knows needs `V20`.
- `encode_frame_for(msg, version)` returns `None` for a message the connection's version does not speak, and `FrameDecoder::speaking(version)` refuses one as a protocol error. Every send and receive in the engine goes through them, so a newer message cannot reach an older peer by mistake.
- The new variants are the last of each enum, so every message 0.4.0 knows keeps its bytes. A test pins those bytes.

A scratch probe measured iroh 1.6.0 on 2026-12-08: a client offering only `/20` meets an endpoint accepting `/21` and `/20` on `/20`; a client offering both meets a `/20`-only endpoint on `/20`; two new peers meet on `/21`; a `/19` client fails the handshake. So a 0.4.0 guest joins a new host and reads no `Progress`, and a new guest joins a 0.4.0 host and sends none. A room whose host runs 0.4.0 shows no progress to anyone.

The next additive change registers its variants in `since` under a new version and adds its ALPN to the front of `ALPNS`. #147's `Intent::MoveQueued` is the first. Dev builds ship on every push to main, so a change that lands after a dev build of the last one takes a new number rather than sharing it.

## Who sends what, and when

- **A live share.** The sharer's watcher reads the player every 2 s, as it reads the song: MPRIS `Position`, `mpris:length` and `Rate` on Linux; the SMTC timeline on Windows, whose position is as of `LastUpdatedTime`; `player position` and the track's duration from Spotify and Music through AppleScript on macOS. It follows the share's "Show what's playing" switch. It sends a `Progress` only when the play jumps: a new song, a pause, a play, a rate change, or a read more than `DRIFT_MS` (1.5 s) from where the last one predicts, which is a seek. While a song plays on, it sends nothing.
- **A queued track.** The owner's play thread knows the exact position. It sends one when the track starts, when its speed changes, and after a seek, and `None` when the track stops. A file of unknown length sends `None`.
- **The host** takes a `Progress` only from the share's owner, for a source the room lists as published by that member, the queue source included, through the guest's song rate limit. Its board keeps the newest per share with the host's own clock at arrival, and lands it with the share's song: while the host holds a newer song for the share back (its 2 s limit on songs), the progress waits beside it, so a title never shows beside another song's line. Otherwise it lands at once. The queue source has no song, so its progress never waits. Before it sends one, it advances it by the time it held it. So a member who joins late, a slow member and a new member all get the position as of now. A share the room stops listing takes its progress along.
- **A member** keeps each `Progress` with its own clock at arrival and advances it until the next one. The line can run up to about 0.25 s ahead of the audio, the playout delay. At this width that is less than a pixel.
- **A new host** after a hand-off or fail-over starts with no progress. Each member restates its own, advanced to now, as it restates its songs.

What happens when:

| Event | Result |
|---|---|
| Pause or play | The sharer sends `paused` flipped; members hold or resume the line. |
| Seek | The next read lands more than 1.5 s off, so the sharer sends the new position. A queued track's owner sends it at once. The host passes it on at once. |
| New song | The sharer sends position 0 and the new length. |
| A lost message | The control stream is reliable QUIC, so none is lost. A reconnect gets the current progress after `Welcome`. |
| The line reaches the end before the next song's message | It holds full until that message lands. |
| A player that reports no length | No line. |

## Placements considered

The prototype compared three placements on a copy of the 0.4.0 stage card, each beside a 0.4.0 member:

| | A, a thin line | B, a timeline row | C, the divider fills (chosen) |
|---|---|---|---|
| Where | Under the title and owner | A row of its own under the art | The card's divider |
| Extra height | None | About 18 px | None |
| As a seek handle | 3 px, too thin | 4 px with a thumb | Opens to 6 px with a thumb |

The owner picked C and asked for the scrubber. For a share with no timeline the prototype also showed a dashed "Live" line, which repeated the Live chip, so it shows nothing.

The second round showed time played and time left at the two ends of the open track, and `1:12 / 3:20` in the stage bar. The owner kept one time, on the right, that follows the pointer. In the same round they asked for the Play/Pause button that shows its state, the volume pinned to the right, and Previous for the sharer too. The Listen switch belongs to the room's listen-mode design, so the prototype left it out. The prototype itself was removed when the build landed; its screenshots stay in #144.

## Later

- **Seek a live share's player.** MPRIS `SetPosition` on Linux, SMTC `TryChangePlaybackPositionAsync` on Windows and `set player position` in Spotify and Music on macOS can seek. A share could take a seek from the room when its sharer turns on "Let the room control my player", as the media keys do. That needs a seek action on the wire, registered in `Message::since` like `Progress`.

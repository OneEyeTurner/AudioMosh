# Host a room and share audio

The app creates a room, shows the invite, and publishes a source other members hear.

## Sub-features

- Host from the lobby with a display name.
- Share a test tone from the Share dialog (`share-tab-tone`, `tone-hz`).
- Stop and re-share.
- The guest list and the stage card.

## How to get to it (user POV)

Open the app, type a name, press Host. In the room press Share, pick the Tone tab, set 523, submit. The audio bar in the top bar then reads Live, and its chevron opens "Your audio", which lists the tone. "Copy invite link" puts a link on the clipboard. A guest who knocks shows up as a card with Admit.

## Driving it with the e2e hook

`scripts/e2e/host.js` after `lib.js`, launched with `MOSH_E2E_SCRIPT` and `MOSH_E2E_OUTPUT=none`. Handles: `name-input`, `host-button`, `copy-invite`, `knock-admit-<id>`, `share-button`, `share-tab-tone`, `tone-hz`, `share-submit`, `audio-toggle` and, in its popover, `my-share-0` (`data-state`), `crew-button` and, in its popover, `member-0`, `member-1`, and for the room modes `solo-1-0`, `listen-mix`, `listen-stage`, `mode-chip` and, in its popover, `mode-elected` and `mode-queue`, `vote-1-0`, `vote-0-0`, `queue-toggle` (the queue list drops down from it), `stage-owner`, and the checks read `listen-solo-note`, `source-1-0`, `volume-1-0`, `room-mode` (`data-mode`), `stage-bar`, `my-stage-0` and `my-stage-note-0`. The script takes its ticket from the debug-only `e2e_invite_link` (approval on) and reports `LOBBY`, `MOVED_SETTINGS` and `MOVED` (the AudioMosh Dev move notice), `TICKET` (stripped by `verify.sh`), `SHARED`, `KNOCK`, `GUEST_JOINED`, `STATS`, `READY`, then `SOLO`, `SOLO_2COL`, `SOLO_2COL_AUDIO`, `SOLO_1COL`, `SOLO_1COL_AUDIO`, `SOLO_1COL_ROOM`, `MIX`, `ELECTED_OTHER`, `ELECTED_ME` and `QUEUE_OTHER`, one screenshot each. A `mosh join --listen solo:0:0 --publish tone:330 --queue <392 Hz WAV> --duration 50 --output wav:<file>` peer records the tone, and gives the room a second source and a queued track. Proof: `a-join.wav` holds 523 Hz within 0.6%, `my-share-0` is `live`, the app's `tx` counter is above 0.

## Gotchas

- The host is member 0, the first guest is member 1.
- The peer uses `--listen solo:0:0`, which picks the app's source directly. Stage listening was not tried.
- `host.js` stays until the crew button counts one member (at most 60 s), so the app keeps sending while the peer records.
- The mode, the audio details, the members and the queue list sit in popovers. `lib.js` has `openIn(toggle, id)`, `clickIn(toggle, id)`, `closeIn(toggle)` and `crewCount()` for them. Any click outside a popover shuts it, so open it again before each read.
- The ticket carries an invite token. Never log it.
- Stop-and-re-share is not in this run (older P7 scripts did it).

# Join a room and hear it

A guest pastes a ticket, joins, and plays the stage's audio through its output.

## Sub-features

- Join from the lobby with a ticket and name.
- Stats in the status bar (In pkt/s, Underruns).
- Leave back to the lobby.

## How to get to it (user POV)

Open the app, type a name, paste the invite, press Join. The "Everyone here" popover in the top bar lists the host, the stage card shows `playing`, with a Halo + Ribbons visual that moves with what plays (or, picked with the card's look button, bars at the heights of what plays), and the status bar shows packets in.

## Driving it with the e2e hook

`scripts/e2e/join.js` after `lib.js`, with `__TICKET__` replaced in a private copy, and `MOSH_E2E_OUTPUT=wav:<file>` so nothing plays on a device. Handles: `name-input`, `ticket-input`, `join-button`, `crew-button` (its popover holds `member-0`), `stat-in`, `stat-underruns`, `stage-card` (`data-state`, `data-look`), `stage-bars-style` (the look button), `stage-visual-back` and `stage-visual-front` (the canvases of a visual), `stage-eq` (each bar's `scaleY`, once `pickLook("bars")` has picked the bars), `leave-button`. A `mosh host --publish tone:440 --output none` peer hosts. Proof: `STATS` has rx above 0, underruns 0, one stream, the stage is `playing`, `LOOK` finds Halo + Ribbons with two canvases and ink on a new install, `BARS` puts the fourth bar at 0.8 or more and the two lowest and three highest on the floor with no animation, and `b-app.wav` holds 440 Hz within 0.6%.

## Gotchas

- The WAV is finalized when the app leaves, so the script leaves before exiting.
- The peer host runs with `--relays disabled`, so the ticket has direct addresses only.
- Join fails if the ticket is malformed. The script does not cover that path.

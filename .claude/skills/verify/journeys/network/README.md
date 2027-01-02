# network

Settings, Network in the real window: **Hear it with the room**, **Nudge** and **Buffer**. `mosh host` shares a 440 Hz tone, a `mosh` guest joins as bo, and the app joins as ada and plays the stage into a WAV. The page's script, `network.js`, uses the controls. A tone is on stage the whole time, so each change moves a stream that plays, at 5 ms a second: 350 ms take 70 s each way, and the journey takes about three minutes. It waits for the figure and sleeps for none of it.

The delay is read twice each time. The app's own row in Everyone here says when it has settled. Then a `mosh` guest joins (`r1`, `r2`, `r3`), and what it prints for ada is what the check judges. A new guest is needed because `mosh` prints a member's delay when it first sees it, and after that only when its level changes. bo is there to be the next host, whose chip would hide the figure on ada's row.

| Step | Line | What passes |
|---|---|---|
| The room as a new install hears it | `BEFORE` | `r1` reads ada's delay, about 200 ms |
| Settings, Network | `SETTINGS` | The switch is off with no line under it, the nudge is 0 and Balanced is picked |
| The same page, its last block | `NOW` | **Right now** shows a direct trip under 500 ms, at most half the packets lost or late, 100 to 400 ms of buffer against 200, and no output device, since the app plays into a WAV |
| Smooth, then Nudge to 200 | `SMOOTH` | The controls show both, and `settings.json` holds `smooth`, 200 and the switch off |
| The buffer has filled | `LATE` | `r2` reads 290 to 410 ms more than `r1`. Smooth alone adds 150 and the nudge alone 200, so only both pass |
| Balanced, then Nudge to 0 | `BALANCED` | The controls show both, and both are saved |
| The switch on, with nothing shared | `HEAR` | The line under it says "Starts when an app you share is on stage.", and `settings.json` holds `balanced`, 0 and the switch on |
| The buffer has come down | `BACK` | `r3` reads within 60 ms of `r1` |
| The switch off | `OFF` | It is saved, and its line goes |

The journey silences no player and plays no delayed copy: that needs an app to share and a session manager. `crates/mosh-engine/src/session/monitor_tests.rs` covers the copy, with a made-up player.

It leaves `network-app.log`, `network-app.err`, `network-host.log`, `network-host.err`, `network-bo.err`, `network-r1.err` to `network-r3.err`, and the shots that `gallery` lists. It deletes its WAV.

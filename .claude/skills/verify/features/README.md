# AudioMosh feature map

Each file says how a user reaches a feature, how the e2e hook drives it, and what proves it.

| Feature | File | Covered by `verify.sh` |
|---|---|---|
| Host a room and share audio | [host-and-share.md](host-and-share.md) | yes, run A |
| Join a room and hear it | [join-and-hear.md](join-and-hear.md) | yes, run B |
| Queue local files from the app | covered in SKILL.md | yes, run C (not the dialog or drop) |
| Loop the track on stage, play a queued entry again | covered in SKILL.md | yes, run C: Loop on the stage bar and Play again twice on the next entry, screenshots `c-repeat` and `c-again`; the engine's `queue` tests measure the repeated plays |
| How far the song on stage has played, and seeking a queued track | covered in SKILL.md | yes, run C: the owner's line runs and counts down, ArrowRight seeks and `mosh join` prints where it landed, the pointer aims and a click seeks, Nightcore keeps the line's place and shortens it, screenshots `c-progress` and `c-scrub`, clip `c-scrub.gif`; run G: a late guest's line stands where the host has reached, with no slider, screenshot `g-late`; not a real pointer drag or `:hover`, and not a live share's player timeline |
| Effects on a queued track (presets, sliders, pitch apart from speed, chips for everyone) | covered in SKILL.md | yes, run C after the guest leaves: Nightcore from the stage bar, the chip's tip, its pitch set apart, and Slowed + reverb on the next entry, screenshots `c-effects`, `c-fx-tip`, `c-effects-pitch` and `c-effects-queue`; `mosh-audio`'s `effects` tests and the engine's `queue` tests measure the sound |
| A live share holds the stage while the queue is empty | covered in SKILL.md | yes, run C: the app shares a tone after the queue empties, screenshots `c-fallback` and `c-queue-back`; the engine's `queue` tests measure the share heard after the last track |
| A personal queue in Open mode, and the free stage's spotlight toast | covered in SKILL.md | yes, run H: the app puts `mosh join`'s queue of two tones on stage from its row, the app's toast claims the free stage, screenshots `h-turn`, `h-spotlight` and `h-claimed`, timeline `h-stages`; runs A and B: outside Queue mode a waiting queue shows on its owner's card with a stage button in Open mode, and the queue panel lists only the member's own tracks; the ▷ on your own queue row and the toast's Share sheet path are not clicked, and the engine's `queue` tests measure the tracks heard in order |
| A queue that wins the vote in Elected mode, and the fall to the next most voted | covered in SKILL.md | yes, run P: the app's vote for its share and `mosh join --vote queue` tie, `--vote 0:0` joins after, the app's moved vote makes the guest's queue win, it plays, then the stage falls to the app's share and the app's vote stays; screenshots `p-tie`, `p-won` and `p-fell`, timeline `p-stages` |
| Enable, update and remove YouTube links | covered in SKILL.md | yes, run C, against a local stand-in for GitHub; a real YouTube link is not queued |
| Stage bars that follow the music | covered in SKILL.md | yes, run B (a tone stands at its band) and run G (each bar follows its band of a beat) |
| Library: save downloads, list local files, queue again, remove | covered in SKILL.md | yes, run C, with a link to a local server; not the dialog, drop or the limit's suggestions (unit tests cover those) |
| Keep one queued download, from its queue row or the stage bar | covered in SKILL.md | yes, run C: Keep in the stage bar on the pasted song on stage, and its row says Kept too, screenshots `c-stage-keep` and `c-keep`; not a failed copy (Rust tests cover the refusals) |
| The macOS Discord reminder, its close button and its setting | covered in SKILL.md | yes, run K, on Linux with `MOSH_E2E_OS=macos`: closed by a click and by the focused button's click, turned on again in Settings, still closed in the next room and after a restart, screenshots `k-reminder`, `k-closed` and `k-settings`; not on a real Mac, and no trusted key press |
| How far a guest's live share has played, on the host's card and in `mosh join` | covered in SKILL.md | yes, run L: a guest's mpv share on stage, the app's line stands where mpv is within 2 s with no slider, `mosh join` prints a `progress` line within 2 s of mpv, screenshot `l-friend` |
| Speech bubbles, quips, answers and reactions | covered in SKILL.md | yes, run I: typed words, a quip on a song change, one answer, the picker by keyboard, the tractor beam, and the floor's limits over 16 song changes (`i-timeline`) |
| Modes, vote, skip | not mapped yet | partly: run B checks that only the host sets the mode, run A that a vote moves the stage in Elected and a guest's track takes it in Queue, run C that a double Skip skips once |
| Kick, host leaves, reconnect | not mapped yet | no |
| Per-stream volume, listen modes solo and mix | not mapped yet | screenshots only: run A shows Solo and Mix; no audio check |
| App capture (`app:<name>`, everything) | covered in SKILL.md | partly: run E shares a `pw-play` tone app through `mosh host --publish app:` and checks that its own volume and mute do not change what a friend hears; everything is not run |

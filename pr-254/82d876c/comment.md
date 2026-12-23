<!-- audiomosh-proof -->
### ❌ Proof gallery for `82d876c`: FAIL (1 failed checks, nothing was run)

The verify skill's journeys, run in CI on the build of this commit merged into main, with sound only into a null sink.
[proof.json](https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/pr-254/82d876c/proof.json) · [checks](https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/pr-254/82d876c/checks.txt) · [run](https://github.com/OneEyeTurner/AudioMosh/actions/runs/48447971780) · [all files](https://github.com/OneEyeTurner/AudioMosh/tree/proof/pr-254/82d876c)

**Before and after:** each journey's room, and E's level chart, on main `cac6ddb` and in this PR.

| | main `cac6ddb` | this PR `82d876c` |
|---|---|---|
| A | none | none |
| B | none | none |
| C | none | none |
| D | none | none |
| E | none | none |
| F | none | none |
| G | none | none |
| H | none | none |
| I | none | none |
| J | none | none |
| K | none | none |
| L | none | none |
| M | none | none |
| N | none | none |
| O | none | none |
| P | none | none |
| Q | none | none |
| R | none | none |
| S | none | none |
| T | none | none |
| U | none | none |

#### ❌ A: app hosts and shares a 523 Hz tone, mosh join records it

No tone was measured.



#### ❌ B: mosh hosts a 440 Hz tone, the app joins and records it

No tone was measured.



#### ❌ C: app queues a 660 Hz file in Queue mode, mosh join records the stage

No tone was measured.



#### ❌ D: app shares mpv with Show what's playing on, its songs reach the stage and mosh join, which loves them, the app favorites one, both aliens dance for it, and a beat lights the backdrop's glow

No tone was measured.



#### ❌ E: mosh shares a tone app while its own volume goes 1.0, 0.5, 0.1, muted and back, mosh join records it

No tone was measured.



#### ❌ F: mosh shares mpv and lets the room press, mosh join presses Next and mpv moves to its second track

No tone was measured.



#### ❌ G: mosh hosts a beat from its queue, the app joins and its stage bars follow it

No tone was measured.



#### ❌ H: in Open mode the app moves its own queued songs by keyboard and by drag, then puts mosh join's queue of two tones on stage and takes the free stage from the spotlight toast

No tone was measured.



#### ❌ I: app hosts two mosh guests, and every alien wants to talk: the floor shows a quip, one answer, words and reactions

No tone was measured.



#### ❌ J: app shares mpv and offers its keys on the stage bar, presses Next on it, and mosh join presses Previous once the app lets the room

No tone was measured.



#### ❌ K: the app shows what macOS shows: it closes the Discord reminder by click and by keyboard, turns it on again in Settings, and a closed reminder stays closed in the next room and after a restart

No tone was measured.



#### ❌ L: a guest shares mpv with Show what's playing on, the app and mosh join show how far its song has played, as far as mpv says

No tone was measured.



#### ❌ M: the app hands the room to a mosh peer from its host menu and stays in it as a guest, and the 330 Hz it hears after the hand-over is the peer's tone

No tone was measured.



#### ❌ N: the app picks Party hat as its on-stage mark and sees it at three sizes, draws a mosh guest's moon while its share is on stage and on the turn line, holds it still under reduced motion, and draws the ring on a 0.4.0 guest

No tone was measured.



#### ❌ O: the app's temperament from Settings and the status bar, a guest's words in a feeling, the bubble tint, reduced motion, and a 0.4.0 guest that sees plain words

No tone was measured.



#### ❌ P: in Elected mode mosh join's queue of two tones wins the vote, plays, then the stage falls to the app's share, the next most voted

No tone was measured.



#### ❌ Q: the app hosts in a look with parts 0.4.0 lacks, and a mosh join built from v0.4.0 joins and sees the app's nearest 0.4.0 alien

No tone was measured.



#### ❌ R: the app hosts a Multi room, bo and cy take a seat each, the host sets bo's seat to 25% for everyone, Your level at 50% changes only what the app hears, cy's seat leaves, dee's queue and the app's queue join with a heart and bars on each seat, and Everyone here badges the stage

No tone was measured.



#### ❌ S: the app builds a custom sequence, the round plays it with a skip and a pass, a member joins and leaves, and the round bar and the rows follow the songs

No tone was measured.



#### ❌ T: the app picks its saucer, then 16 different saucers swarm over the room to a beat, with a guest's headbang, the mosh pit, a showpiece, reduced motion, the room as 0.4.1-dev.124 draws it and a 0.4.0 guest

No tone was measured.



#### ❌ U: the app makes a saucer on the maker's Saucer tab, keeps a part on Randomize, saves the look and wears it back, and a guest sees it fly

No tone was measured.



<details><summary>All checks</summary>

```text
PASS tool cargo
PASS tool npm
PASS tool python3
PASS tool pw-dump
PASS tool import
PASS tool identify
PASS tool montage
PASS tool node
PASS node 22.6 or later, to run the app's .ts modules: v22.23.5
PASS python numpy
PASS tool ffmpeg
PASS tool mpv with mpv-mpris
PASS tool busctl
PASS tool pw-play, pw-record and pw-cli
PASS python PIL
FAIL default sink is the null sink mosh-null
PASS display :99
PASS no Discord share live
RESULT FAIL (1 failed checks, nothing was run)
```
</details>

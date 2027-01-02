import type { SilencingVerdict } from "../../src/lib/silencing";

/** What Rust says for each verdict (`Verdict::says` in `crates/mosh-audio/src/silencing.rs`).
 * `silencing.test.ts` checks the two agree. */
export const SAYS: Record<SilencingVerdict, string> = {
  works: "Silencing works on this PC. AudioMosh turned the player down to almost nothing and still heard it at its full level.",
  worksSpeakersUnread: "Silencing looks right on this PC, but AudioMosh could not measure your speakers. Write down whether the player went almost silent.",
  speakersLoud: "AudioMosh heard the player right, but your speakers did not go quiet. Another app may have been playing. Close it and test again.",
  beforeVolume: "On this PC Windows gives AudioMosh the player's sound before its volume is applied. Silencing needs a change in AudioMosh before it can work here.",
  didNotTake: "AudioMosh turned the player down, but it did not go quiet, so the test learned nothing. The player may set its own volume back, or another app was playing. Close other apps and test again, or pick another player.",
  undoOff: "AudioMosh heard the player get quieter and could not bring it back to its full level. Silencing does not work on this PC yet.",
  tooQuiet: "The music was too quiet or paused, so the test cannot tell. Play something louder and test again.",
  songChanged: "The music got much louder or quieter during the test, so the test cannot tell. Pick a song with a steady level and test again.",
  unclear: "The numbers fit neither answer. Send the log, and test again with another song if you can.",
};

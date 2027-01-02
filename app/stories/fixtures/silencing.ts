import type { TapVerdict, VolumeVerdict } from "../../src/lib/silencing";

/** What Rust says for each verdict (`Verdict::says` in `crates/mosh-audio/src/silencing.rs`).
 * `silencing.test.ts` checks the two agree. */
export const SAYS: Record<VolumeVerdict, string> = {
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

/** The same for a Mac (`crates/mosh-audio/src/silencing/tap.rs`). */
export const TAP_SAYS: Record<TapVerdict, string> = {
  works: "Silencing works on this Mac. The player went silent at your speakers and AudioMosh still heard it at its full level.",
  staysSilent: "The player went silent and did not come back. Quit AudioMosh. If the player is still silent, pause it and play again. If that does not help, quit the player and open it again. Then send the log.",
  notSilenced: "AudioMosh asked macOS to silence the player, and you still heard it. Close other apps that play sound and test again, or try another player.",
  notApplied: "You still heard the player, and macOS did not report it as muted. So the mute may never have been applied, and this does not say whether muting works. Send the log.",
  tapLost: "AudioMosh stopped hearing the player while it was silenced. Silencing does not work on this Mac yet.",
  noSound: "AudioMosh heard nothing from that app, so it did not silence it. If the music is playing, macOS does not let AudioMosh record audio yet. Turn AudioMosh on in System Settings, Privacy & Security, Screen & System Audio Recording. Then test again.",
  tooQuiet: "The music was too quiet or paused to tell. Play something louder and test again.",
  songChanged: "The music got much louder or quieter during the test, so the test cannot tell. Pick a song with a steady level and test again.",
  unclear: "The numbers fit no answer. Send the log, and test again with another song if you can.",
};

/** What Rust says when macOS's audio system stopped answering (`NOT_ANSWERING` in `tap.rs`). */
export const NOT_ANSWERING = "macOS's audio system stopped answering AudioMosh. Wait a minute and try again: AudioMosh goes on once macOS answers. If it does not, or an app stays silent, quit AudioMosh. If sound does not come back within a few minutes, restart the Mac. Or open Terminal, type sudo killall coreaudiod, press Return and enter your password. That restarts only the audio system. Other apps may stay quiet until you quit them and open them again. Then open AudioMosh again yourself: Restart to update only quits it now. If macOS asked whether AudioMosh may record audio and the question stayed open, that is the likely cause: answer it right away next time.";

/** What to do first, by the question macOS may be asking (`Request::first` in `tap.rs`). */
export const FIRST = {
  recording: "If it is asking whether AudioMosh may record audio, answer that first. Then wait",
  microphone: "If it is asking whether AudioMosh may use the microphone, answer that first. Then wait",
  none: "Wait",
};
/** What Rust says when macOS did not do `what` in time (`Unanswered::Late` in `tap.rs`). */
export const late = (what: string, first: string) =>
  `macOS did not ${what} in time. ${first} a moment and try again. If that does not help, quit AudioMosh and open it again yourself: Restart to update only quits it now. Or restart the Mac.`;

/** What Rust says to each answer about a crash (`came_back` in the app's `silencing/tap.rs`). */
export const CAME_BACK = "Good. The player comes back by itself when AudioMosh crashes, so there is nothing to repair. Send us the log.";
export const STAYED_SILENT = "Thank you, that is what we needed to know. If the player is still silent, pause it and play again. If that does not help, quit the player and open it again. Then send us the log.";
export const UNKNOWN = "That is fine. If the player is silent now, pause it and play again. If that does not help, quit the player and open it again. If you can, run the crash test once more and listen for 10 seconds after the window is gone. Then send us the log.";

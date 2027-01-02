// "Test silencing" in Settings, About: the states it can be in. Only a dev build on Windows or
// macOS shows it. `silencing.rs` runs the test.

/** As `silencing::Offer` names them. An older macOS gets the button and the reason it is off. */
export type SilencingOffer = "windows" | "macos" | "macosTooOld";

/** As `mosh_audio::silencing::Verdict` names them: the Windows test. */
export type VolumeVerdict = "works" | "worksSpeakersUnread" | "speakersLoud" | "beforeVolume" | "didNotTake" | "undoOff" | "tooQuiet" | "songChanged" | "unclear";
/** As `mosh_audio::silencing::tap::Verdict` names them: the macOS test. */
export type TapVerdict = "works" | "staysSilent" | "notSilenced" | "notApplied" | "tapLost" | "noSound" | "tooQuiet" | "songChanged" | "unclear";

/** What the test found, and the sentence for it, which Rust writes and logs too. */
export interface SilencingResult { verdict: VolumeVerdict | TapVerdict; says: string }
/** `secondWay`: the player played on, and macOS has another way to mute it that is worth a test.
 * `ask`: only the person can say whether the player went silent. */
export type SilencingOutcome = ({ kind: "done"; secondWay: boolean } & SilencingResult) | { kind: "ask" };

/** As `mosh_audio::silencing::tap::Way` names them: a tap is created muted, or a running tap is
 * switched to muted. Windows has one way and ignores it. */
export type MuteWay = "created" | "switched";

/** The answer to "Did the music go silent?": yes and it is back, no, or yes and it is still
 * silent. */
export type Heard = "silence" | "music" | "stillSilent";

/** The answer to "Did the music come back by itself?" after a crash. */
export type CameBack = "yes" | "no" | "unknown";

/** Two are macOS only: `muteSwitched` silences by switching a running tap, which carries more risk,
 * and `crash` kills AudioMosh while the player is silenced. */
export type SilencingKind = "mute" | "muteSwitched" | "crash";

export type SilencingView =
  | { kind: "idle" }
  /** It says what it will do and lets the person pick a player. Nothing has changed yet. */
  | { kind: "explaining"; test: SilencingKind }
  | { kind: "running"; test: SilencingKind; app: string; stopping: boolean }
  /** The player has its sound back, and the verdict needs to know what the person heard. */
  | { kind: "asking"; app: string }
  | ({ kind: "done"; app: string; secondWay: boolean } & SilencingResult)
  /** AudioMosh died in an earlier run while `app` was silenced. */
  | { kind: "relaunched"; app: string }
  /** What to do after that question. */
  | { kind: "answered"; says: string }
  /** No verdict, and why. */
  | { kind: "failed"; says: string };

/** Asks for a stop until the test has ended. Once is not enough: a Stop clicked before the backend
 * began the test finds nothing to stop. */
export async function stopUntilEnded(running: () => boolean, stop: () => Promise<void>) {
  while (running()) {
    await stop();
    await new Promise((done) => setTimeout(done, 20));
  }
}

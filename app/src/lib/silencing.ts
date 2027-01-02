// "Test silencing on this PC" in Settings, About: the states it can be in. Only a dev build on
// Windows shows it. `silencing.rs` runs the test.

/** As `mosh_audio::silencing::Verdict` names them. */
export type SilencingVerdict = "works" | "worksSpeakersUnread" | "speakersLoud" | "beforeVolume" | "didNotTake" | "undoOff" | "tooQuiet" | "songChanged" | "unclear";

/** What the test found, and the sentence for it, which Rust writes and logs too. */
export interface SilencingResult { verdict: SilencingVerdict; says: string }

export type SilencingView =
  | { kind: "idle" }
  /** It says what it will do and lets the person pick a player. Nothing has changed yet. */
  | { kind: "explaining" }
  | { kind: "running"; app: string; stopping: boolean }
  | ({ kind: "done"; app: string } & SilencingResult)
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

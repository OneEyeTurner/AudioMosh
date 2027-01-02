import * as api from "./api";
import { stopUntilEnded, type CameBack, type Heard, type SilencingKind, type SilencingOutcome, type SilencingView } from "./silencing";
import { store } from "./store.svelte";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The silencing test, kept outside Settings so closing the dialog loses neither a running test
 * nor its result. */
class Silencing {
  view = $state<SilencingView>({ kind: "idle" });

  explain(test: SilencingKind) {
    this.view = { kind: "explaining", test };
    void store.loadApps(true);
  }

  async run(test: SilencingKind, app: api.AppPick) {
    if (this.view.kind === "running") return;
    this.view = { kind: "running", test, app: app.name, stopping: false };
    try {
      // The crash test ends AudioMosh. It comes back only with the reason it did not.
      if (test === "crash") await api.crashWhileSilencing(app);
      else this.#show(app.name, await api.testSilencing(app, test === "muteSwitched" ? "switched" : "created"));
    } catch (e) {
      this.view = { kind: "failed", says: errText(e) };
    }
  }

  async answer(heard: Heard) {
    const view = this.view;
    if (view.kind !== "asking") return;
    try {
      this.#show(view.app, await api.answerSilencingTest(heard));
    } catch (e) {
      this.view = { kind: "failed", says: errText(e) };
    }
  }

  /** AudioMosh died while `app` was silenced. Opens Settings at the question. */
  relaunched(app: string) {
    this.view = { kind: "relaunched", app };
    store.settingsAt = "silencing";
    store.settingsOpen = true;
  }

  async cameBack(back: CameBack) {
    if (this.view.kind !== "relaunched") return;
    try {
      this.view = { kind: "answered", says: await api.answerSilencingCrash(back) };
    } catch (e) {
      this.view = { kind: "failed", says: errText(e) };
    }
  }

  #show(app: string, outcome: SilencingOutcome) {
    this.view = outcome.kind === "ask" ? { kind: "asking", app } : { ...outcome, app };
  }

  /** The test that runs then rejects, which ends the running state. */
  async stop() {
    const view = this.view;
    if (view.kind !== "running") return;
    view.stopping = true;
    try {
      await stopUntilEnded(() => this.view === view, api.stopSilencingTest);
    } catch (e) {
      view.stopping = false;
      store.toast(errText(e));
    }
  }

  close() {
    if (this.view.kind !== "running") this.view = { kind: "idle" };
  }
}

export const silencing = new Silencing();

import * as api from "./api";
import type { SilencingView } from "./silencing";
import { store } from "./store.svelte";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The silencing test, kept outside Settings so closing the dialog loses neither a running test
 * nor its result. */
class Silencing {
  view = $state<SilencingView>({ kind: "idle" });

  explain() {
    this.view = { kind: "explaining" };
    void store.loadApps();
  }

  async run(app: api.AppPick) {
    if (this.view.kind === "running") return;
    this.view = { kind: "running", app: app.name, stopping: false };
    try {
      this.view = { kind: "done", app: app.name, ...(await api.testSilencing(app)) };
    } catch (e) {
      this.view = { kind: "failed", says: errText(e) };
    }
  }

  /** The test that runs then rejects, which ends the running state. */
  async stop() {
    if (this.view.kind !== "running") return;
    this.view.stopping = true;
    await api.stopSilencingTest().catch((e) => store.toast(errText(e)));
  }

  close() {
    if (this.view.kind !== "running") this.view = { kind: "idle" };
  }
}

export const silencing = new Silencing();

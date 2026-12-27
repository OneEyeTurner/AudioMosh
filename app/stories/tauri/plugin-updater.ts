import { action } from "storybook/actions";

const log = action("updater");

/** The update `check_update` answered with. */
export class Update {
  version: string;
  constructor(found: { version: string }) {
    this.version = found.version;
  }
  async download(onEvent: (e: { event: "Finished" }) => void) {
    log("download", this.version);
    onEvent({ event: "Finished" });
  }
  async install() {
    log("install", this.version);
  }
  async close() {}
}

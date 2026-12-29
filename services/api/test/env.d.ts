// Tells `env` and `exports` from "cloudflare:workers" what the Worker is bound to and exports.
declare namespace Cloudflare {
  interface Env {
    DIRECTORY: DurableObjectNamespace<import("../src/index.ts").Directory>;
  }
  interface GlobalProps {
    mainModule: typeof import("../src/index.ts");
  }
}

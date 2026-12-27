// Tells `exports` from "cloudflare:workers" what the Worker's entry point exports.
declare namespace Cloudflare {
  interface GlobalProps {
    mainModule: typeof import("../src/index.ts");
  }
}

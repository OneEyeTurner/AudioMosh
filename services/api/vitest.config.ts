import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

import { outbound } from "./test/discord.ts";

// The tests run inside workerd, so they sign, verify and fetch with the runtime the service runs
// on, under the compatibility settings in wrangler.jsonc. No request leaves the machine: workerd's
// whole network is `outbound`.
export default defineConfig({
  plugins: [cloudflareTest({ wrangler: { configPath: "./wrangler.jsonc" }, miniflare: { outboundService: outbound } })],
  test: { include: ["test/**/*.test.ts"] },
});

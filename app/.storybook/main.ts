import type { StorybookConfig } from "@storybook/svelte-vite";
import { fileURLToPath } from "node:url";
import { mergeConfig } from "vite";

const mocks = fileURLToPath(new URL("../stories/tauri/", import.meta.url));

const config: StorybookConfig = {
  framework: "@storybook/svelte-vite",
  stories: ["../stories/**/*.stories.ts"],
  core: { disableTelemetry: true },
  // There is no Rust side in a browser, so every Tauri module resolves to its mock. A module
  // with no file in `stories/tauri/` fails the build.
  viteFinal: (base) => mergeConfig(base, { resolve: { alias: [{ find: /^@tauri-apps\/(.*)$/, replacement: `${mocks}$1.ts` }] } }),
};

export default config;

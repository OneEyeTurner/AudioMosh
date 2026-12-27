import type { Preview } from "@storybook/svelte-vite";
import { ACCENTS, THEMES } from "../stories/looks";
import "../src/app.css";

const preview: Preview = {
  globalTypes: {
    theme: { description: "Theme", toolbar: { title: "Theme", icon: "contrast", items: THEMES, dynamicTitle: true } },
    accent: { description: "Accent color", toolbar: { title: "Accent", icon: "paintbrush", items: ACCENTS, dynamicTitle: true } },
  },
  initialGlobals: { theme: "dark", accent: "album" },
  // As `main.ts` and `App.svelte` set them. A screen's `App` sets them again from its settings.
  beforeEach: ({ globals }) => {
    const root = document.documentElement;
    root.dataset.theme = globals.theme;
    root.dataset.accent = globals.accent === "album" ? "violet" : globals.accent;
    root.dataset.motion = matchMedia("(prefers-reduced-motion: reduce)").matches ? "reduce" : "full";
  },
};

export default preview;

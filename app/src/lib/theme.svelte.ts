// Which theme this window shows. `App` sets `data-theme` on the root, to "dark" or "light", from
// Settings and the system; this follows it for the parts that color themselves from script.
import type { Theme } from "./legibility";

const root = document.documentElement;
const read = (): Theme => (root.dataset.theme === "light" ? "light" : "dark");
let current = $state<Theme>(read());
new MutationObserver(() => (current = read())).observe(root, { attributes: true, attributeFilter: ["data-theme"] });

export const theme = {
  get name(): Theme {
    return current;
  },
};

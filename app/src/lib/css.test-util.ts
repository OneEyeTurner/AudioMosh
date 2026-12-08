// Test helper, not a test: what `app.css` gives each theme and accent. Node strips the types.
import { readFileSync } from "node:fs";

// The tokens each theme and accent ends up with, worked out from the `:root` rules in app.css
// the way the browser's cascade would: matching rules by specificity, then by order.
export const CSS = readFileSync(new URL("../app.css", import.meta.url), "utf8");
export const RULES = [...CSS.matchAll(/(:root(?:\[[^\]]+\])*)\s*\{([^}]*)\}/g)].map((m, order) => {
  const attrs = Object.fromEntries([...m[1].matchAll(/\[data-([a-z]+)="([a-z]+)"\]/g)].map((a) => [a[1], a[2]]));
  const props = Object.fromEntries([...m[2].matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)].map((p) => [p[1], p[2].trim()]));
  return { attrs, props, order };
});
export const THEMES = ["dark", "light"];
export const ACCENTS = ["violet", "blue", "teal", "rose"];

export function tokens(theme, accent) {
  const on = { theme, accent };
  const hits = RULES.filter((r) => Object.entries(r.attrs).every(([k, v]) => on[k] === v));
  hits.sort((a, b) => Object.keys(a.attrs).length - Object.keys(b.attrs).length || a.order - b.order);
  return Object.assign({}, ...hits.map((r) => r.props));
}


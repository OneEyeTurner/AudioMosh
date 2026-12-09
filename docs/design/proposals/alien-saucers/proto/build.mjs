// Builds the prototype into one self-contained ../index.html: the app's own Svelte components and
// this folder's, compiled with the app's toolchain, the script and styles inlined, no request out.
// Run from anywhere after `npm --prefix app install`: node docs/design/proposals/alien-saucers/proto/build.mjs
import fs from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../../..");
// The app's node_modules, linked beside this folder so its imports resolve (git ignores it).
const nm = resolve(here, "node_modules");
if (!fs.existsSync(nm)) fs.symlinkSync(resolve(repo, "app/node_modules"), nm, "dir");

const { build } = await import("vite");
const { svelte, vitePreprocess } = await import("@sveltejs/vite-plugin-svelte");
const out = resolve(here, ".dist");
await build({
  root: here,
  base: "./",
  mode: process.env.DEV ? "development" : "production",
  configFile: false,
  logLevel: "warn",
  plugins: [svelte({ configFile: false, preprocess: vitePreprocess(), compilerOptions: { dev: !!process.env.DEV } })],
  resolve: process.env.DEV ? { conditions: ["development", "browser", "module", "import", "default"] } : undefined,
  build: { minify: !process.env.DEV, outDir: out, emptyOutDir: true, assetsInlineLimit: 1e9, cssCodeSplit: false, modulePreload: false, rolldownOptions: { output: { codeSplitting: false } } },
});

let html = fs.readFileSync(resolve(out, "index.html"), "utf8");
html = html.replace(/<script type="module" crossorigin src="\.\/(assets\/[^"]+\.js)"><\/script>/, (_, f) => {
  const js = fs.readFileSync(resolve(out, f), "utf8").replace(/<\/script/gi, "<\\/script");
  return `<script type="module">${js}</script>`;
});
html = html.replace(/<link rel="stylesheet" crossorigin href="\.\/(assets\/[^"]+\.css)">/, (_, f) => `<style>${fs.readFileSync(resolve(out, f), "utf8")}</style>`);
if (/<(script|link)[^>]+(src|href)=/.test(html)) throw new Error("a script or stylesheet was left outside the page");
const target = resolve(here, "../index.html");
fs.writeFileSync(target, html);
fs.rmSync(out, { recursive: true });
console.log(`wrote ${target} (${(html.length / 1024).toFixed(0)} KB)`);

// Opens every story of a built Storybook in Chromium, fails on any error and saves a picture of
// each. It needs the Playwright installed on the machine, which the app does not depend on.
//
//   npm run build-storybook && node stories/smoke.mjs [folder for the pictures]
import { createReadStream, existsSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = createRequire(import.meta.url)("playwright");
const app = fileURLToPath(new URL("..", import.meta.url));
const built = join(app, "storybook-static");
const shots = process.argv[2] ?? join(tmpdir(), "storybook-shots");
mkdirSync(shots, { recursive: true });

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".svg": "image/svg+xml", ".woff2": "font/woff2" };
const server = createServer((req, res) => {
  const path = join(built, normalize(decodeURIComponent(new URL(req.url, "http://x").pathname)));
  const file = existsSync(path) && !path.endsWith("/") ? path : join(path, "index.html");
  if (!existsSync(file)) return void res.writeHead(404).end();
  res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" });
  createReadStream(file).pipe(res);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const base = `http://127.0.0.1:${server.address().port}`;

const stories = Object.values(JSON.parse(readFileSync(join(built, "index.json"), "utf8")).entries).filter((e) => e.type === "story");
const failures = [];
const browser = await chromium.launch();

function watch(page, problems) {
  page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  page.on("console", (m) => {
    if (m.type() === "error" || m.text().includes("Storybook mock:")) problems.push(`console: ${m.text()}`);
  });
}

/** Waits until the story and its play function are done, and returns how they ended. */
async function finished(page, id) {
  const ended = await page.waitForFunction(
    (id) => {
      const render = window.__STORYBOOK_PREVIEW__?.currentRender;
      return render?.id === id && ["finished", "errored", "aborted"].includes(render.phase) && render.phase;
    },
    id,
    { timeout: 20_000 },
  );
  return ended.jsonValue();
}

let commands = [];
for (const { id } of stories) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const problems = [];
  watch(page, problems);
  try {
    await page.goto(`${base}/iframe.html?id=${id}&viewMode=story`);
    const phase = await finished(page, id);
    if (phase !== "finished") problems.push(`story ${phase}`);
    // A screen needs two polls of `stats` before the stage reads as playing.
    if (id.startsWith("screens-")) await page.waitForTimeout(2500);
    else await page.waitForTimeout(400);
    const mock = await page.evaluate(() => window.__tauriMock);
    if (mock) commands = mock.commands;
    for (const cmd of mock?.unhandled ?? []) problems.push(`no handler for command ${cmd}`);
    const drawn = await page.evaluate(() => document.querySelector("#storybook-root").innerHTML.length);
    if (drawn < 40) problems.push("the story drew nothing");
    if (await page.evaluate(() => document.body.classList.contains("sb-show-errordisplay"))) problems.push("Storybook shows its error page");
  } catch (e) {
    problems.push(e.message);
  }
  await page.screenshot({ path: join(shots, `${id}.png`) });
  await page.close();
  if (problems.length) failures.push({ id, problems });
  console.log(`${problems.length ? "FAIL" : "ok  "} ${id}`);
}

// Every command the app invokes has a handler, whether or not a story reaches it.
const invoked = new Set();
for (const file of readdirSync(join(app, "src"), { recursive: true })) {
  if (!/\.(ts|svelte)$/.test(file) || file.endsWith(".test.ts")) continue;
  for (const [, cmd] of readFileSync(join(app, "src", file), "utf8").matchAll(/\b(?:invoke|call|callJoin)(?:<[^()]*>)?\(\s*"([a-z_0-9]+)"/g)) invoked.add(cmd);
}
const missing = [...invoked].filter((cmd) => !commands.includes(cmd));
if (missing.length || !invoked.size) failures.push({ id: "commands", problems: [`without a handler: ${missing.join(", ") || "none found in src"}`] });

// Moving from one screen to the next in the same frame, as the sidebar does, starts it clean.
{
  const page = await browser.newPage();
  const problems = [];
  watch(page, problems);
  try {
    await page.goto(`${base}/iframe.html?id=screens-room--open&viewMode=story`);
    await finished(page, "screens-room--open");
    await page.evaluate(() => window.__STORYBOOK_ADDONS_CHANNEL__.emit("setCurrentStory", { storyId: "screens-lobby--first-run", viewMode: "story" }));
    await page.getByTestId("host-button").waitFor({ timeout: 10_000 });
    if (await page.getByTestId("stage-card").count()) problems.push("the room is still there");
  } catch (e) {
    problems.push(e.message);
  }
  await page.close();
  if (problems.length) failures.push({ id: "screen to screen", problems });
  console.log(`${problems.length ? "FAIL" : "ok  "} screen to screen`);
}

// A host's bar that wraps takes the open space under a one-row room, where the saucers fly.
{
  const page = await browser.newPage({ viewport: { width: 1100, height: 720 } });
  const problems = [];
  watch(page, problems);
  try {
    await page.goto(`${base}/iframe.html?id=screens-room--host-open-link&viewMode=story`);
    await finished(page, "screens-room--host-open-link");
    await page.getByTestId("open-links").waitFor({ timeout: 10_000 });
    const tops = await page.locator(".header > *").evaluateAll((els) => [...new Set(els.filter((el) => el.getBoundingClientRect().width > 0).map((el) => Math.round(el.getBoundingClientRect().top + el.getBoundingClientRect().height / 2)))]);
    if (tops.length !== 1) problems.push(`the bar's controls sit on ${tops.length} rows at 1100 px: ${tops.join(", ")}`);
  } catch (e) {
    problems.push(e.message);
  }
  await page.close();
  if (problems.length) failures.push({ id: "host bar in one row", problems });
  console.log(`${problems.length ? "FAIL" : "ok  "} host bar in one row`);
}

await browser.close();
server.close();
console.log(`\n${stories.length} stories, ${invoked.size} commands, pictures in ${shots}`);
for (const f of failures) console.log(`\n${f.id}\n  ${f.problems.join("\n  ")}`);
process.exitCode = failures.length ? 1 : 0;

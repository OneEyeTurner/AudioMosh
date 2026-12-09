// Prepended to every e2e script. Runs in the app webview through MOSH_E2E_SCRIPT.
const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const report = (line) => invoke("e2e_report", { line });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const q = (id) => document.querySelector(`[data-testid="${id}"]`);
// Holds the window still while verify.sh shoots `name`, which it takes once the script has reported.
const holdForShot = (name, ms = 2500) => sleep(ms);
async function wait(id, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { const e = q(id); if (e) return e; await sleep(100); }
  throw new Error("timeout waiting for " + id);
}
// The top bar keeps the mode, the audio details and the members in popovers, and the queue's list
// drops down from its bar. `openIn` opens the one that holds `id`, unless it is open, and returns
// the element. A click anywhere else shuts a popover, so open it again before each read.
async function openIn(toggle, id, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (q(id)) return q(id);
    if (q(toggle)?.getAttribute("aria-expanded") === "false") { q(toggle).click(); await sleep(250); } else await sleep(100);
  }
  throw new Error("timeout waiting for " + id + " in " + toggle);
}
async function clickIn(toggle, id) { const e = await openIn(toggle, id); await sleep(150); e.click(); await sleep(150); }
async function closeIn(toggle) { if (q(toggle)?.getAttribute("aria-expanded") === "true") { q(toggle).click(); await sleep(250); } }
// How many members the crew button counts, with the list shut.
const crewCount = () => Number(/(\d+) member/.exec(q("crew-button")?.getAttribute("aria-label") ?? "")?.[1] ?? 0);
async function click(id) { const e = await wait(id); await sleep(150); e.click(); await sleep(150); }
async function type(id, value) {
  const e = await wait(id);
  e.focus(); e.value = value; e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true }));
  await sleep(150);
}
async function refuseDuringDiscordShare() {
  if (!(await invoke("discord_share"))) return false;
  await report("FAIL discord share is live");
  await report("EXIT 3");
  return true;
}

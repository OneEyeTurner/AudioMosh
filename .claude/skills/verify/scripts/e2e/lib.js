// Prepended to every e2e script. Runs in the app webview through MOSH_E2E_SCRIPT.
const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const report = (line) => invoke("e2e_report", { line });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const q = (id) => document.querySelector(`[data-testid="${id}"]`);
async function wait(id, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { const e = q(id); if (e) return e; await sleep(100); }
  throw new Error("timeout waiting for " + id);
}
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

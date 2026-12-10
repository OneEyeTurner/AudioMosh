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
// Picks the stage card's look as a member does, with the card's button. The button steps through
// the looks in a fixed order and wraps, so press it until the card shows `look`: a bar style (bars,
// mirror, peaks, wave) or a visual (haloRibbons, ribbons, halo, moons, sparks, aurora, river). A new
// install shows haloRibbons, so a journey that reads the bars asks for them first. Each press saves
// the setting, so wait for the card to show the next look before the next press.
async function pickLook(look) {
  const shown = () => q("stage-card")?.dataset.look;
  for (let i = 0; i < 12 && shown() !== look; i++) {
    const was = shown();
    await click("stage-bars-style");
    for (let j = 0; j < 50 && shown() === was; j++) await sleep(100);
  }
  if (shown() !== look) throw new Error("the stage card shows the look " + shown() + ", not " + look);
  await sleep(300);
}
// What the stage visual's two canvases hold now, read from a 64 x 48 copy of both laid over each
// other, or null with no visual on the card. `drawn` is the share of the copy with any ink,
// `energy` the ink's mean opacity over all of it, `chroma` how colored the ink is (0 gray, 255 a pure
// color) and `sum` a checksum, so two frames are the same picture when their sums are.
const inkCopy = document.createElement("canvas");
inkCopy.width = 64;
inkCopy.height = 48;
function ink() {
  const back = q("stage-visual-back"), front = q("stage-visual-front");
  if (!back || !front || !back.width) return null;
  const x = inkCopy.getContext("2d", { willReadFrequently: true });
  x.clearRect(0, 0, 64, 48);
  x.drawImage(back, 0, 0, 64, 48);
  x.drawImage(front, 0, 0, 64, 48);
  const d = x.getImageData(0, 0, 64, 48).data;
  let drawn = 0, alpha = 0, chroma = 0, sum = 0;
  for (let i = 0; i < d.length; i += 4) {
    sum = (sum * 31 + d[i] + d[i + 1] * 3 + d[i + 2] * 7 + d[i + 3] * 13) >>> 0;
    alpha += d[i + 3];
    if (d[i + 3] > 8) { drawn++; chroma += Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2]); }
  }
  return { drawn: drawn / 3072, energy: alpha / 255 / 3072, chroma: drawn ? chroma / drawn : 0, sum };
}
// The canvas pixels the stage visual must keep clear. `below` counts the back canvas's pixels with
// ink under the line where the card's row ends, plus its bottom margin and the card's gap (the
// stage bar's progress line starts there), and `outside` those of the front canvas that are not
// inside the cover's box. The back canvas reaches past the card into the page's gutter. `edge` is
// the most opaque pixel of its outermost ring, on the sides where the room's ground goes on: the
// back fades out before it ends there. A side on the edge of what scrolls the card, which is the
// window's own edge, is left out: a picture runs off the window. `text` is the most opaque pixel of
// the back canvas under any line of text the card shows, found from its text nodes: the theme gives
// text its contrast on the bare ground. The device pixels are read at full size.
function spill() {
  const card = q("stage-card"), back = q("stage-visual-back"), front = q("stage-visual-front");
  if (!card || !back || !front || !back.width) return null;
  const row = card.querySelector(".row").getBoundingClientRect(), box = front.getBoundingClientRect(), view = back.getBoundingClientRect();
  const dpr = back.width / view.width;
  // The back canvas's own corner: its pixels are counted from there. The front canvas is the card's.
  const top = view.top, left = view.left;
  const limit = row.bottom - top + (parseFloat(getComputedStyle(card.querySelector(".row")).marginBottom) || 0) + (parseFloat(getComputedStyle(card).rowGap) || 0);
  let scroller = card.parentElement;
  while (scroller && getComputedStyle(scroller).overflowX === "visible") scroller = scroller.parentElement;
  const sLeft = scroller ? scroller.getBoundingClientRect().left + scroller.clientLeft : -Infinity;
  const open = { left: view.left <= sLeft + 0.5, right: !!scroller && view.right >= sLeft + scroller.clientWidth - 0.5 };
  const inkIn = (c, y0, y1, skip) => {
    const w = c.width, h = Math.max(0, Math.min(c.height, Math.round(y1)) - Math.max(0, Math.round(y0)));
    if (!h) return 0;
    const d = c.getContext("2d", { willReadFrequently: true }).getImageData(0, Math.max(0, Math.round(y0)), w, h).data;
    let n = 0;
    for (let i = 3; i < d.length; i += 4) {
      if (d[i] === 0) continue;
      const px = ((i - 3) / 4) % w, py = Math.floor((i - 3) / 4 / w) + Math.max(0, Math.round(y0));
      if (!skip || !(px >= skip[0] && px <= skip[2] && py >= skip[1] && py <= skip[3])) n++;
    }
    return n;
  };
  const art = (q("stage-art") ?? q("stage-art-none"))?.parentElement?.getBoundingClientRect();
  // The cover's box in device pixels, 3 CSS pixels wider on every side: the Moons clip the front
  // canvas to the box plus 2, and a pixel more is for anti-aliasing.
  const pad = 3 * dpr;
  const cover = art ? [(art.left - box.left) * dpr - pad, (art.top - box.top) * dpr - pad, (art.right - box.left) * dpr + pad, (art.bottom - box.top) * dpr + pad] : null;
  const w = back.width, h = back.height, d = back.getContext("2d", { willReadFrequently: true }).getImageData(0, 0, w, h).data;
  const edge = () => {
    let most = 0;
    for (let x = 0; x < w; x++) most = Math.max(most, d[x * 4 + 3], d[((h - 1) * w + x) * 4 + 3]);
    for (let y = 0; y < h; y++) most = Math.max(most, open.left ? 0 : d[y * w * 4 + 3], open.right ? 0 : d[(y * w + w - 1) * 4 + 3]);
    return most;
  };
  // Text a person sees: not under an element at opacity 0 or not visible, cut by every element up
  // to the card that clips its overflow, at least 2 px each way (a screen reader's 1 px line shows
  // nothing). [left, top, right, bottom], or null when it does not show.
  const clipOf = (e) => {
    if (!e || e === card) return [-Infinity, -Infinity, Infinity, Infinity];
    const s = getComputedStyle(e), up = clipOf(e.parentElement);
    if (!up || s.opacity === "0" || s.visibility !== "visible") return null;
    const r = e.getBoundingClientRect(), x = s.overflowX !== "visible", y = s.overflowY !== "visible";
    return [x ? Math.max(up[0], r.left) : up[0], y ? Math.max(up[1], r.top) : up[1], x ? Math.min(up[2], r.right) : up[2], y ? Math.min(up[3], r.bottom) : up[3]];
  };
  const text = () => {
    const walk = document.createTreeWalker(card, NodeFilter.SHOW_TEXT), range = document.createRange();
    let most = 0;
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const cut = n.nodeValue.trim() ? clipOf(n.parentElement) : null;
      if (!cut) continue;
      range.selectNodeContents(n);
      for (const r of range.getClientRects()) {
        const l = Math.max(r.left, cut[0]), t = Math.max(r.top, cut[1]), rr = Math.min(r.right, cut[2]), b = Math.min(r.bottom, cut[3]);
        if (rr - l < 2 || b - t < 2) continue;
        const x0 = Math.max(0, Math.floor((l - left) * dpr)), x1 = Math.min(w, Math.ceil((rr - left) * dpr));
        const y0 = Math.max(0, Math.floor((t - top) * dpr)), y1 = Math.min(h, Math.ceil((b - top) * dpr));
        for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) most = Math.max(most, d[(y * w + x) * 4 + 3]);
      }
    }
    return most;
  };
  return { edge: edge(), text: text(), below: inkIn(back, (limit + 1) * dpr, back.height), outside: inkIn(front, 0, front.height, cover), open: (open.left ? "l" : "") + (open.right ? "r" : "") || "none", gutter: Math.round(box.left - view.left) };
}

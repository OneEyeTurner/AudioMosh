// U: the maker's Saucer tab. In Settings, under Profile, Your alien has two tabs, Alien and Saucer.
// The page opens the Saucer tab, shows each of its seven parts, picks an option on every part and a
// hue and a tone on one, keeps the hull on Randomize and randomizes six times, unlocks all, reads the
// contrast badges and the help line, saves the look in use as saved look 1, randomizes and wears it
// again, and renames it to 13 emoji. Then it hosts, a `mosh join` guest, dj, joins and sees the saucer
// travel, and the page shows the saved look worn. verify.sh stitches the parts' shots into `u-parts`.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  const errors = [];
  window.addEventListener("error", (e) => errors.push(String(e.message)));
  window.addEventListener("unhandledrejection", (e) => errors.push(String(e.reason?.message ?? e.reason)));
  const thrown = () => errors.length + (errors.length ? ` (${errors[0].slice(0, 120)})` : "");
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    const LOOKS = __LOOKS__; // the guest's (dj's) saucer look, from saucer-looks.mjs
    const saved = async () => (await invoke("get_settings")).settings;
    const bytesOf = (s) => (s.saucerLook ?? []).join(",");
    const until = async (ok, ms = 10000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !(await ok())) await sleep(100);
      return !!(await ok());
    };
    const said = () => q("avatar-said")?.textContent.trim() ?? "";
    const SLOTS = ["hull", "dome", "rim", "lights", "trail", "pattern", "decal"];
    const SHAPE_AT = Object.fromEntries(SLOTS.map((s, i) => [s, i]));
    // How many options each part has, and how many classic colors its color has (0 for a part with no color).
    const TILES = { hull: 10, dome: 6, rim: 6, lights: 6, trail: 10, pattern: 7, decal: 8 };
    const CLASSICS = { hull: 10, dome: 5, rim: 0, lights: 6, trail: 1, pattern: 1, decal: 1 };
    const OPTION_AT = { trail: { comet: 6 }, decal: { moon: 7 } }; // option indexes in the wire order
    const segments = (s) => [...new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(s)].length;
    const openMaker = async () => {
      await click("settings-button");
      await click("settings-tab-profile");
      await wait("avatar-maker");
      await click("maker-tab-saucer");
    };
    // A pick as a radio focused and checked, as an arrow key does (a script cannot send a trusted
    // key): the app saves it at once, keeps the focus on it and says it.
    const pick = async (id, saves) => {
      const r = await wait(id);
      const label = (r.getAttribute("aria-label") ?? "").replace(/, \d+ of \d+$/, "").replace(/, classic$/, "");
      // A pick that is already checked changes nothing and says nothing, and the saucer a new install
      // starts from is random: go to another option first.
      if (r.checked) {
        [...document.querySelectorAll(`input[name="${r.name}"]`)].find((x) => x !== r).click();
        await sleep(500);
      }
      r.focus();
      r.click();
      const done = await until(async () => saves(await saved()));
      await until(() => said() === label, 3000);
      return { done, focus: document.activeElement === r && r.checked, said: said() === label, label };
    };

    // 1. Settings, Profile, the Saucer tab.
    await openMaker();
    const tab = q("maker-tab-saucer");
    await report("TAB selected=" + tab.getAttribute("aria-selected") + " parts=" + SLOTS.filter((s) => q("saucer-part-" + s)).length +
      " preview=" + (q("avatar-preview")?.dataset.saucerLook ?? "").split(",").length + " randomize=" + JSON.stringify(q("avatar-randomize")?.textContent.trim()) +
      " alien-tab=" + !!q("maker-tab-alien") + " errors=" + thrown());
    // The in-the-sky saucer at the top, with the saved looks, the two tabs and the hull's tiles below it.
    q("avatar-sky").scrollIntoView({ block: "start" });
    await sleep(2500); // verify.sh screenshots u-saucer-tab

    // 2. The tiles of every part, one shot each. The box is the parts' tabs and panel, in device pixels.
    for (const slot of SLOTS) {
      await click("saucer-part-" + slot);
      const tiles = document.querySelectorAll(`[data-testid^="saucer-tile-${slot}-"]`).length;
      const classics = document.querySelectorAll('[data-testid^="saucer-swatch-2"]').length;
      const greys = document.querySelectorAll('[data-testid^="saucer-swatch-19"]').length;
      const panel = q("saucer-lock").closest(".panel"), tabs = q("saucer-part-" + slot).parentElement;
      tabs.scrollIntoView({ block: "start" });
      await sleep(200);
      const a = tabs.getBoundingClientRect(), b = panel.getBoundingClientRect(), d = window.devicePixelRatio;
      const x = Math.max(0, Math.floor(Math.min(a.left, b.left) * d)), y = Math.max(0, Math.floor(a.top * d));
      await report("PART " + slot + " tiles=" + tiles + "/" + TILES[slot] + " swatches=" + (classics === CLASSICS[slot] && greys === (CLASSICS[slot] ? 8 : 0)) +
        " box=" + [x, y, Math.ceil(Math.max(a.right, b.right) * d) - x, Math.ceil(b.bottom * d) - y].join(","));
      await sleep(2000); // verify.sh screenshots u-part-<slot>
    }

    // 3. One pick on each part, a hue and a tone on the hull's paint, and a classic on the lights.
    const options = [["hull", "teacup", 7], ["dome", "tall", 2], ["rim", "spikes", 5], ["lights", "runway", 4], ["trail", "comet", 6], ["pattern", "waves", 5], ["decal", "moon", 7]];
    const results = [];
    for (const [slot, id, at] of options) {
      await click("saucer-part-" + slot);
      results.push(await pick(`saucer-tile-${slot}-${id}`, (s) => s.saucerLook?.[SHAPE_AT[slot]] === at));
    }
    await click("saucer-part-hull");
    const slide = async (id, value) => {
      const r = await wait(id);
      r.focus();
      r.value = String(value);
      r.dispatchEvent(new Event("input", { bubbles: true }));
      await sleep(300);
      return r;
    };
    // A slider step is spoken by the slider's own value text alone: the live region keeps quiet.
    const spoken = said();
    await slide("saucer-hue", 5);
    const tone = await slide("saucer-tone", 4);
    const tinted = await until(async () => (await saved()).saucerLook?.[7] === 5 * 8 + 4);
    await sleep(500);
    const tintQuiet = spoken !== "" && said() === spoken && said() !== tone.getAttribute("aria-valuetext");
    await click("saucer-part-lights");
    const swatch = await pick("saucer-swatch-203", (s) => s.saucerLook?.[9] === 203);
    const afterPicks = await saved();
    await report("PICKS parts=" + results.length + " saved=" + results.filter((r) => r.done).length + " focus=" + results.every((r) => r.focus) +
      " said=" + results.every((r) => r.said) + " hue=" + tinted + " hueQuiet=" + tintQuiet + " tintName=" + JSON.stringify(tone.getAttribute("aria-valuetext")) +
      " swatch=" + (swatch.done && swatch.focus && swatch.said) + " bytes=" + bytesOf(afterPicks) + " errors=" + thrown());

    // 4. Keep the hull on Randomize, and randomize six times: the hull and its paint stay.
    await click("saucer-part-hull");
    await click("saucer-lock");
    const lock = q("saucer-lock");
    const kept = { pressed: lock.getAttribute("aria-pressed") === "true", said: said() === "Hull kept on Randomize", unlock: q("look-unlock")?.textContent.trim(), tab: q("saucer-part-hull").textContent.includes("kept on Randomize") };
    const alien = JSON.stringify((await saved()).look);
    let before = (await saved()).saucerLook, held = 0, changed = 0, alienHeld = 0, voiced = 0;
    for (let i = 0; i < 6; i++) {
      await click("avatar-randomize");
      await until(async () => bytesOf(await saved()) !== before.join());
      const now = (await saved()).saucerLook;
      if (now[0] === afterPicks.saucerLook[0] && now[7] === afterPicks.saucerLook[7]) held++;
      if (now.some((b, j) => j !== 0 && j !== 7 && b !== before[j])) changed++;
      if (JSON.stringify((await saved()).look) === alien) alienHeld++;
      if (said().startsWith("New saucer: ")) voiced++;
      before = now;
    }
    await report("KEEP pressed=" + kept.pressed + " said=" + kept.said + " tab=" + kept.tab + " unlock=" + JSON.stringify(kept.unlock) +
      " randomized=6 held=" + held + " changed=" + changed + " alien=" + alienHeld + " announced=" + voiced + " errors=" + thrown());

    // 5. Unlock all.
    await click("look-unlock");
    await report("UNLOCK pressed=" + q("saucer-lock").getAttribute("aria-pressed") + " button=" + !!q("look-unlock") + " tab=" + q("saucer-part-hull").textContent.includes("kept on Randomize") +
      " said=" + JSON.stringify(said()) + " errors=" + thrown());

    // 6. The contrast badges on the hull's paint, and no <output> anywhere in the maker.
    const badges = [...document.querySelectorAll('[data-testid="saucer-badge"]')].map((li) => {
      const m = /^(\S+) (.+?) (\d+\.\d:1)/.exec(li.textContent.trim().replace(/\s+/g, " "));
      return { mark: m?.[1], label: m?.[2], ratio: m?.[3], ok: li.classList.contains("ok") };
    });
    const maker = q("avatar-maker");
    await report("BADGES n=" + badges.length + " marked=" + badges.every((b) => b.mark === (b.ok ? "\u2713" : "\u2717")) + " ratioed=" + badges.every((b) => b.ratio) +
      " list=" + JSON.stringify(badges.map((b) => `${b.ok ? "check" : "cross"} ${b.label} ${b.ratio}`)) +
      " output=" + maker.querySelectorAll("output").length + " settingsOutput=" + document.querySelectorAll("output").length + " errors=" + thrown());

    // 7. The help line.
    const help = maker.querySelector("p.help")?.textContent ?? "";
    await report("HELP seconds=" + help.includes("within a few seconds") + " bytes=" + help.includes("32 bytes") + " errors=" + thrown());

    // The last Randomize may have left a bare saucer: put on a trail and a decal, so the saved look has both to show.
    for (const [slot, id] of [["trail", "comet"], ["decal", "moon"]]) {
      await click("saucer-part-" + slot);
      const r = await wait(`saucer-tile-${slot}-${id}`);
      if (!r.checked) r.click();
      await until(async () => (await saved()).saucerLook?.[SHAPE_AT[slot]] === OPTION_AT[slot][id]);
    }

    // 8. Save the look in use as saved look 1, with its saucer.
    const inUse = await saved();
    await click("saved-look-0");
    await until(async () => (await saved()).savedLooks?.[0] != null);
    const slot = (await saved()).savedLooks[0];
    await report("SAVE name=" + JSON.stringify(slot.name) + " same=" + (slot.saucerLook?.join(",") === bytesOf(inUse)) + " bytes=" + (slot.saucerLook ?? []).join(",") +
      " said=" + JSON.stringify(said()) + " label=" + JSON.stringify(q("saved-look-0")?.getAttribute("aria-label")) + " errors=" + thrown());

    // 9. Randomize the saucer, then wear saved look 1: the saucer comes back.
    await click("avatar-randomize");
    await until(async () => bytesOf(await saved()) !== slot.saucerLook.join(","));
    const random = await saved();
    await click("saved-look-0");
    await until(async () => bytesOf(await saved()) === slot.saucerLook.join(","));
    const worn = await saved();
    const sc = worn.saucer ?? {};
    await report("WEAR randomized=" + (bytesOf(random) !== slot.saucerLook.join(",")) + " bytes=" + bytesOf(worn) + " same=" + (bytesOf(worn) === slot.saucerLook.join(",")) +
      " saucer=" + [sc.hull, sc.paint, sc.lights, sc.dome, sc.trim].join(",") + " said=" + JSON.stringify(said()) +
      " wearing=" + /wearing now/.test(q("saved-look-0")?.getAttribute("aria-label") ?? "") + " errors=" + thrown());

    // 10. Rename saved look 1 to 13 emoji: all 13 stay, none is cut in half, and a longer name stops at 24.
    const emoji = ["🛸", "👽", "🚀", "🌙", "🪐", "🌟", "🔥", "💫", "🎧", "🎵", "🌈", "🍕", "🐙"].join("");
    await click("saved-look-more-0");
    await click("saved-look-rename");
    await type("saved-look-rename-input", "🛸".repeat(30));
    const capped = segments(q("saved-look-rename-input").value);
    await type("saved-look-rename-input", emoji);
    await click("saved-look-rename-yes");
    await until(async () => (await saved()).savedLooks?.[0]?.name === emoji);
    const stored = (await saved()).savedLooks?.[0]?.name ?? "";
    await report("RENAME same=" + (stored === emoji) + " graphemes=" + segments(stored) + " points=" + [...stored].length + " units=" + stored.length +
      " capped=" + capped + " said=" + JSON.stringify(said()) + " focus=" + (document.activeElement === q("saved-look-0")) + " errors=" + thrown());
    await click("settings-close");

    // 11. Host. A `mosh join` guest joins and flies its own saucer.
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const members = async () => (await invoke("current_room")).room.members;
    await until(async () => (await members()).length >= 2, 60000);
    const hullOf = (el) => ({ 54: "classic", 58: "flat", 36: "ringed", 40: "pod", 46: "bell", 50: "stacked", 52: "wedge", 30: "teacup", 48: "jelly", 42: "orb" })[Number(el.querySelector("clipPath ellipse")?.getAttribute("rx"))];
    const HULL_IDS = ["classic", "flat", "ringed", "pod", "bell", "stacked", "wedge", "teacup", "jelly", "orb"];
    await sleep(1500);
    const room = await members();
    const ada = room.find((m) => m.name === "ada"), dj = room.find((m) => m.name === "dj");
    const draws = (m) => hullOf(document.querySelector(`[data-testid="saucer"][data-member="${m?.idx}"]`) ?? document.body);
    await report("ROOM saucers=" + document.querySelectorAll('[data-testid="saucer"]').length + " ada=" + ((ada?.saucerLook ?? []).join(",") === bytesOf(worn)) +
      " dj=" + ((dj?.saucerLook ?? []).join(",") === LOOKS.dj.look.join(",")) + " adaHull=" + draws(ada) + "/" + HULL_IDS[worn.saucerLook[0]] +
      " djHull=" + draws(dj) + "/" + HULL_IDS[LOOKS.dj.look[0]] + " errors=" + thrown());
    await sleep(2500); // verify.sh screenshots u-room

    // dj plays its queue, so it is on stage, and wears its moon on its rider in the jelly saucer. `box` is the saucer, its trail and its name tag.
    const djEl = () => document.querySelector(`[data-testid="saucer"][data-member="${dj?.idx}"]`);
    await until(() => djEl()?.querySelector('[data-testid="stage-mark"]'), 60000);
    await sleep(1500);
    const markEl = djEl()?.querySelector('[data-testid="stage-mark"]');
    const svg = djEl()?.querySelector("svg"), artBox = svg?.getBoundingClientRect(), markBox = (markEl?.querySelector(".alien") ?? markEl)?.getBoundingClientRect();
    const trailBox = djEl()?.querySelector('svg.ship g[transform="translate(-82 10)"]');
    const parts = [artBox, markBox, djEl()?.querySelector(".tag")?.getBoundingClientRect(), trailBox?.getBoundingClientRect()].filter(Boolean);
    const lo = (k) => Math.min(...parts.map((r) => r[k])), hi = (k) => Math.max(...parts.map((r) => r[k]));
    const x0 = Math.max(0, Math.floor(lo("left") - 30)), y0 = Math.max(0, Math.floor(lo("top") - 30));
    const x1 = Math.min(innerWidth, Math.ceil(hi("right") + 30)), y1 = Math.min(innerHeight, Math.ceil(hi("bottom") + 30));
    const off = artBox && markBox ? [(markBox.left + markBox.width / 2 - artBox.left - artBox.width / 2) / artBox.width, (markBox.top + markBox.height / 2 - artBox.top) / artBox.height] : [NaN, NaN];
    await report("MARKED member=dj mark=" + markEl?.dataset.mark + " seen=" + !!markEl + " hull=" + draws(dj) + " trail=" + (trailBox?.childElementCount > 0) +
      " dx=" + off[0].toFixed(2) + " dy=" + off[1].toFixed(2) +
      " errors=" + thrown() + " box=" + [x0, y0, x1 - x0, y1 - y0].join(","));
    await sleep(2500); // verify.sh screenshots u-marked

    // 12. The saucer travels: a new one in Settings reaches the guest within seconds, and wearing saved look 1 sends it back.
    await openMaker();
    await click("avatar-randomize");
    await until(async () => bytesOf(await saved()) !== bytesOf(worn));
    const away = await saved();
    await sleep(3000);
    await report("TRAVEL bytes=" + bytesOf(away) + " errors=" + thrown());
    await click("saved-look-0");
    await until(async () => bytesOf(await saved()) === bytesOf(worn));
    q("avatar-maker").scrollIntoView({ block: "start" });
    await sleep(500);
    await report("WORN bytes=" + bytesOf(await saved()) + " preview=" + (q("avatar-preview")?.dataset.saucerLook === bytesOf(worn)) +
      " wearing=" + /wearing now/.test(q("saved-look-0")?.getAttribute("aria-label") ?? "") + " errors=" + thrown());
    await sleep(3000); // verify.sh screenshots u-saved-look
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

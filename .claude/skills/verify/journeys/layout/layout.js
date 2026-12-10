// layout: the app hosts as ada and shares a tone, then dj's queued beat takes the stage. The page
// measures what a member looks at: the heights in the two bars, the stage card's right column under
// every look, each stage visual's canvas, the saucers' layer, a parked sky and the chat window.
// Each part reports a line that ends in ok=true or ok=false. A part that throws reports PARTFAIL and
// the script goes on, so every shot is taken whatever fails.
(async () => {
  const r1 = (v) => Math.round(v * 10) / 10;
  const spread = (xs) => (xs.length ? r1(Math.max(...xs) - Math.min(...xs)) : -1);
  const until = async (ok, ms) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) { const v = ok(); if (v) return v; }
    return null;
  };
  const part = async (name, fn) => { try { await fn(); } catch (e) { await report(`PARTFAIL ${name} ${e.message}`); } };
  const shot = async (name) => { await report(`SHOT_${name} look=${q("stage-card")?.dataset.look}`); await holdForShot(name); };
  const card = () => q("stage-card");
  const inCard = (id) => { const r = card().querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect(); return r?.width ? r : null; };

  // Every control of a bar: one height and one center line.
  // A narrow window wraps a bar onto more lines, so there the heights alone are compared.
  const bar = (els, oneLine) => {
    const rs = els.filter(Boolean).map((e) => e.getBoundingClientRect()).filter((r) => r.width);
    const hs = rs.map((r) => r1(r.height)), cs = rs.map((r) => r.top + r.height / 2);
    return `n=${rs.length} heights=${hs.join(",")} spread=${spread(hs)} centers=${oneLine ? spread(cs) : "wrapped"} ok=${rs.length === els.length && spread(hs) <= 0.5 && (!oneLine || spread(cs) <= 1)}`;
  };
  const bars = async (when, oneLine) => {
    await report(`BARS top ${when} ` + bar([q("mode-chip"), document.querySelector(".header .aubar"), q("crew-button"), q("copy-invite"), q("invite-menu"),
      q("output-select")?.closest("label"), q("leave-button"), q("settings-button")], oneLine));
    await report(`BARS chat ${when} ` + bar([q("say-input"), q("say-send"), q("react-open"), q("feel-chip"), q("chat-history"), q("temper-open")], oneLine));
  };

  // The state, the look picker, the favorites and the heart: one right edge, and for the
  // buttons one center line, one size and one gap. `place` is the picker's own place, from the
  // card's top right corner.
  const places = new Set();
  const column = async (kind) => {
    const c = card().getBoundingClientRect();
    const chip = inCard("stage-state"), pick = inCard("stage-bars-style"), favs = inCard("favorites-button"), heart = inCard("stage-favorite");
    const buttons = [pick, favs, heart].filter(Boolean).sort((a, b) => a.top - b.top);
    const all = [chip, ...buttons].filter(Boolean);
    const gaps = buttons.slice(1).map((b, i) => b.top - buttons[i].bottom);
    const edge = spread(all.map((r) => r.right)), center = spread(buttons.map((r) => r.left + r.width / 2));
    const size = spread(buttons.flatMap((r) => [r.width, r.height])), gap = spread(gaps);
    const place = pick ? `${r1(c.right - pick.right)},${r1(pick.top - c.top)}` : "none";
    places.add(place);
    await report(`COLUMN kind=${kind} look=${card().dataset.look} buttons=${buttons.length} heart=${!!heart} edge=${edge} center=${center} size=${size} gap=${gap} place=${place}` +
      ` ok=${!!chip && !!pick && !!favs && edge <= 0.5 && center <= 0.5 && size <= 0.5 && gap <= 0.5}`);
  };
  // Every look in turn, as the picker steps through them.
  const everyLook = async (kind) => {
    const first = card().dataset.look;
    for (let i = 0; i < 12; i++) {
      await column(kind);
      const was = card().dataset.look;
      await click("stage-bars-style");
      await until(() => card().dataset.look !== was, 5000);
      await sleep(250);
      if (card().dataset.look === first) break;
    }
  };

  // A visual's back canvas reaches past the card into the gutter, fades out before any edge where
  // the ground goes on and covers no text. Only the Aurora draws under the stage bar's line. `past`
  // counts the back canvas's device pixels with ink outside the card's own box: the Moons' orbit
  // and the River, which flows on past the card's right edge, must have some.
  const past = () => {
    const back = q("stage-visual-back"), front = q("stage-visual-front");
    if (!back?.width) return -1;
    const v = back.getBoundingClientRect(), b = front.getBoundingClientRect(), k = back.width / v.width;
    const x0 = Math.round((b.left - v.left) * k), y0 = Math.round((b.top - v.top) * k), x1 = Math.round((b.right - v.left) * k), y1 = Math.round((b.bottom - v.top) * k);
    const d = back.getContext("2d", { willReadFrequently: true }).getImageData(0, 0, back.width, back.height).data;
    let n = 0;
    for (let y = 0; y < back.height; y++) for (let x = 0; x < back.width; x++) if ((x < x0 || x >= x1 || y < y0 || y >= y1) && d[(y * back.width + x) * 4 + 3] > 8) n++;
    return n;
  };
  const visual = async (look, where) => {
    await pickLook(look);
    let most = 0, drawn = 0, edge = 0, text = 0, below = 0, out = null;
    // The River flows from the cover at 55 px a second, so it takes about 18 s to pass the card's right edge.
    const flows = look === "river";
    for (const start = Date.now(); Date.now() - start < (flows && !most ? 30000 : 3500); await sleep(250)) {
      out = spill() ?? out;
      if (!out) continue;
      most = Math.max(most, past());
      drawn = Math.max(drawn, ink()?.drawn ?? 0);
      edge = Math.max(edge, out.edge);
      text = Math.max(text, out.text);
      below = Math.max(below, out.below);
    }
    const clipped = getComputedStyle(card()).overflowX !== "visible";
    await report(`VISUAL where=${where} look=${look} state=${card().dataset.state} width=${innerWidth} gutter=${out?.gutter ?? "none"} open=${out?.open ?? "none"} clipped=${clipped} drawn=${drawn.toFixed(3)} past=${most} edge=${edge} text=${text}` +
      ` below=${below} ok=${!!out && drawn >= 0.01 && out.gutter >= 8 && !clipped && edge <= 8 && text <= 8 && (look === "aurora" || below === 0) && ((look !== "moons" && look !== "river") || most > 0)}`);
    await shot(`${where}-${look}`);
  };

  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("stage-card");
    await part("bars", () => bars("idle", true));
    await click("share-button");
    await click("share-tab-tone");
    await sleep(300);
    await click("share-submit");
    await until(() => card().dataset.state === "playing", 15000);
    await sleep(1500);

    await part("bars", () => bars("sharing", true));
    await part("column", () => everyLook("live"));
    await part("column", async () => { await pickLook("bars"); await shot("column-bars"); await pickLook("moons"); await shot("column-moons"); });
    await shot("room");

    // The guests come in: dj's queue takes the stage, with a beat for the visuals and the saucers.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const queued = await until(() => crewCount() >= 4 && card().querySelector('[data-testid="stage-owner"]')?.textContent.includes("dj") && card().dataset.state === "playing", 60000);
    await report(`STAGE queued=${!!queued} members=${crewCount()} heart=${!!inCard("stage-favorite")}`);
    await sleep(1500);
    await part("column", () => everyLook("queue"));
    await report(`PLACES n=${places.size} list=${[...places].join(" ")} ok=${places.size === 1 && !places.has("none")}`);

    for (const look of ["moons", "sparks", "aurora", "river"]) await part("visual", () => visual(look, "wide"));
    // A zoom narrows the page to 640 px, whatever the window's width.
    const full = innerWidth;
    const zoom = async (value) => { await invoke("plugin:webview|set_webview_zoom", { label: "main", value }); await sleep(700); };
    await zoom(full / 640);
    for (const look of ["moons", "aurora"]) await part("visual", () => visual(look, "narrow"));
    await part("bars", () => bars("narrow", false));
    await zoom(1);
    await pickLook("haloRibbons");

    // The saucers fly under the page: with a saucer made to take the pointer, the page is
    // still what a click at its middle would reach. No flight takes a click as it is.
    const sky = q("sky"), saucers = () => [...document.querySelectorAll('[data-testid="saucer"]')];
    const mid = (el) => { const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; };
    const covered = () => saucers().filter((el) => {
      const [x, y] = mid(el);
      if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return false;
      el.style.pointerEvents = "auto";
      const at = document.elementFromPoint(x, y);
      el.style.pointerEvents = "";
      return !!at && !sky.contains(at);
    }).length;
    const overCard = () => saucers().some((el) => {
      const [x, y] = mid(el);
      return [...document.querySelectorAll(".source, .pane .input, .header .btn")].some((p) => { const r = p.getBoundingClientRect(); return x > r.left && x < r.right && y > r.top && y < r.bottom; });
    });
    await part("sky", async () => {
      const inView = saucers().filter((el) => { const [x, y] = mid(el); return x >= 0 && y >= 0 && x < innerWidth && y < innerHeight; }).length;
      const under = covered();
      await report(`SKY saucers=${saucers().length} inView=${inView} under=${under} z=${getComputedStyle(sky).zIndex} pointer=${getComputedStyle(sky).pointerEvents} talk=${getComputedStyle(document.querySelector(".talk")).zIndex}` +
        ` setting=${(await invoke("get_settings")).settings.aliensOffControls} ok=${inView > 0 && under === inView && getComputedStyle(sky).pointerEvents === "none"}`);
      // cy is at work in Library, so its alien hovers by the Library button: under the page too.
      const worker = await until(() => document.querySelector("[data-presence]"), 15000);
      let page = false;
      if (worker) {
        const [x, y] = mid(worker);
        worker.style.pointerEvents = "auto";
        page = !worker.contains(document.elementFromPoint(x, y));
        worker.style.pointerEvents = "";
      }
      const layer = worker?.closest(".worker");
      await report(`WORKER presence=${!!worker} z=${layer && getComputedStyle(layer).zIndex} pointer=${layer && getComputedStyle(layer).pointerEvents} under=${page} ok=${!!worker && page && getComputedStyle(layer).pointerEvents === "none"}`);
      await until(overCard, 20000);
      await report(`SHOT_saucers over=${overCard()}`);
      await holdForShot("saucers", 1500);
    });

    // The chat window lists dj's words and reaction and the aliens' own lines. The switch
    // hides the lines no member typed.
    await part("chat", async () => {
      const lines = () => [...document.querySelectorAll('[data-testid="chat-line"]')];
      const auto = () => lines().filter((l) => l.classList.contains("auto")).length;
      await click("chat-history");
      await wait("chat-panel");
      await until(() => auto() >= 1 && lines().length - auto() >= 2, 45000);
      const all = lines().length, mine = auto(), sw = q("chat-hand-only");
      await report(`CHAT_ALL lines=${all} auto=${mine} switch=${sw?.getAttribute("role")} checked=${sw?.getAttribute("aria-checked")} name=${(sw?.getAttribute("aria-label") ?? sw?.textContent ?? "").trim()}` +
        ` ok=${mine >= 1 && all - mine >= 2 && sw?.getAttribute("aria-checked") === "false"}`);
      await shot("chat-all");
      sw.focus();
      const focused = document.activeElement === sw;
      await click("chat-hand-only");
      await sleep(400);
      const saved = (await invoke("get_settings")).settings.chatHandOnly;
      await report(`CHAT_HAND lines=${lines().length} auto=${auto()} hidden=${all - lines().length} checked=${q("chat-hand-only").getAttribute("aria-checked")} focus=${focused} saved=${saved}` +
        ` open=${!!q("chat-panel")} ok=${auto() === 0 && lines().length >= 2 && lines().length < all && q("chat-hand-only").getAttribute("aria-checked") === "true" && focused && saved === true}`);
      await shot("chat");
      await click("chat-close");
    });

    // Park the aliens, in Settings: each saucer holds its place while the beat plays on.
    const drift = async (ms) => {
      const at0 = new Map(saucers().map((el) => [el, mid(el)]));
      let far = 0;
      for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) for (const [el, p] of at0) { const [x, y] = mid(el); far = Math.max(far, Math.hypot(x - p[0], y - p[1])); }
      return Math.round(far);
    };
    await part("park", async () => {
      const flying = await drift(4000);
      await click("settings-button");
      await click("settings-tab-appearance");
      const park = await wait("park-aliens", 5000), off = await wait("aliens-off-controls", 5000);
      park.scrollIntoView({ block: "center" });
      await sleep(300);
      await report(`SETTINGS park=${park.checked} off=${off.checked} labels=${[park, off].map((e) => e.closest("label").querySelector(".setting-label")?.textContent.trim()).join("|")}`);
      await shot("settings");
      park.click();
      await sleep(300);
      await click("settings-close");
      await until(() => sky.dataset.parked === "true", 5000);
      await sleep(1200);
      const parked = await drift(4000), dancing = document.getAnimations().filter((a) => a.playState === "running" && sky.contains(a.effect?.target)).length;
      await report(`PARK parked=${sky.dataset.parked} still=${sky.dataset.still ?? "none"} motion=${document.documentElement.dataset.motion} flying=${flying} drift=${parked} dancing=${dancing}` +
        ` saved=${(await invoke("get_settings")).settings.parkAliens} ok=${sky.dataset.parked === "true" && sky.dataset.still !== "true" && parked <= 16 && flying > parked}`);
      await shot("parked");
    });

    await report("EXIT 0");
  } catch (e) {
    await report("FAIL " + e.message);
    await report("EXIT 1");
  }
})();

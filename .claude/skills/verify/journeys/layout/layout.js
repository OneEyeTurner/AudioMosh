// layout: the app hosts as ada and shares a tone, then dj's queued beat takes the stage. The page
// measures what a member looks at: the heights in the two bars, the stage card's right column under
// every look, each stage visual's canvas, the saucers' layer and what shows of each saucer, a parked
// sky, the chat window and the line under the link box.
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
    // What a member sees of a saucer: its name tag and every shape of its art, less what draws
    // too faint to see and what the saucer's own `clip-path: inset(...)` cuts off.
    const SHAPES = "path, circle, ellipse, rect, polygon, polyline, line", FAINT = 0.05;
    const faint = (e, top) => { for (; e && e !== top.parentElement; e = e.parentElement) if (parseFloat(getComputedStyle(e).opacity) < FAINT) return true; return false; };
    const uncut = (el) => {
      const b = el.getBoundingClientRect(), inset = /^inset\(([^)]*?)(?: round [^)]*)?\)$/.exec(getComputedStyle(el).clipPath);
      if (!inset) return b;
      const [top, right = top, bottom = top, left = right] = inset[1].trim().split(/\s+/).map(parseFloat);
      return { left: b.left + left, top: b.top + top, right: b.right - right, bottom: b.bottom - bottom };
    };
    const drawn = (el) => {
      const open = uncut(el);
      return [el.querySelector(".tag"), ...el.querySelectorAll(`svg :is(${SHAPES})`)]
        .filter((p) => p && !p.closest("defs, clipPath") && !faint(p, el))
        .map((p) => { const b = p.getBoundingClientRect(); return { left: Math.max(b.left, open.left), top: Math.max(b.top, open.top), right: Math.min(b.right, open.right), bottom: Math.min(b.bottom, open.bottom) }; })
        .filter((b) => b.right >= b.left && b.bottom >= b.top && (b.right > b.left || b.bottom > b.top));
    };
    const PAGE = '.source, [data-testid="queue-link"], button, input, select, textarea, .card, .header, [data-testid="status-bar"]';
    const NOT_PAGE = ".sky, .talk, .worker, .lasers, .sr-only";
    const showing = (e) => { for (; e && e !== document.body; e = e.parentElement) { const s = getComputedStyle(e); if (s.display === "none" || s.visibility !== "visible" || parseFloat(s.opacity) < FAINT) return false; } return true; };
    const pageBoxes = () => {
      const room = document.querySelector(".room"), out = [];
      const add = (box, what) => { if (box.width >= 2 && box.height >= 2) out.push({ box, what }); };
      for (const e of room.querySelectorAll(PAGE)) if (!e.closest(NOT_PAGE) && showing(e)) add(e.getBoundingClientRect(), e.dataset.testid ?? e.tagName.toLowerCase());
      const walk = document.createTreeWalker(room, NodeFilter.SHOW_TEXT), range = document.createRange();
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        if (!n.nodeValue.trim() || n.parentElement.closest(NOT_PAGE) || !showing(n.parentElement)) continue;
        range.selectNodeContents(n);
        for (const box of range.getClientRects()) add(box, "text:" + n.nodeValue.trim().slice(0, 12).replace(/\s+/g, "_"));
      }
      return out;
    };
    const lap = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
    // Watches the sky for `ms`, ten times a second. `samples` counts each saucer in the window each
    // time, `shown` those that showed, `hid` those that did not, and `over` those that showed over
    // the page: `on` names what the last of them lay on.
    const watch = async (ms) => {
      let samples = 0, shown = 0, over = 0, on = "none";
      for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
        const boxes = pageBoxes();
        for (const el of saucers()) {
          if (!inView(el)) continue;
          samples++;
          const parts = drawn(el);
          if (!parts.length) continue;
          shown++;
          const hit = boxes.find((p) => parts.some((s) => lap(s, p.box)));
          if (hit) { over++; on = hit.what; }
        }
      }
      return { samples, shown, hid: samples - shown, over, on };
    };
    const inView = (el) => { const [x, y] = mid(el); return x >= 0 && y >= 0 && x < innerWidth && y < innerHeight; };
    const rows = () => document.querySelectorAll(".source").length;
    const theme = async (value) => {
      const checked = () => document.querySelector("input[name='settings-theme']:checked")?.value;
      await click("settings-button");
      await click("settings-tab-appearance");
      const radio = await wait(`settings-theme-${value}`, 5000), was = checked();
      radio.click();
      await until(() => checked() === value, 5000);
      await click("settings-close");
      return was;
    };
    await part("sky", async () => {
      const seen = saucers().filter(inView).length, under = covered();
      await report(`SKY saucers=${saucers().length} inView=${seen} under=${under} z=${getComputedStyle(sky).zIndex} pointer=${getComputedStyle(sky).pointerEvents} talk=${getComputedStyle(document.querySelector(".talk")).zIndex}` +
        ` setting=${(await invoke("get_settings")).settings.aliensOffControls} ok=${seen > 0 && under === seen && getComputedStyle(sky).pointerEvents === "none"}`);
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
    });
    // Keep aliens off the controls is on: the saucers fly only in the open space between the panels,
    // and hide where it has no room for them. In the dark theme with two rows, the share's and dj's,
    // the page leaves no strip as tall as a saucer, so none shows. With the share stopped, one row
    // leaves a strip under the list, as in the owner's window: once every saucer is there, each
    // pattern flies in it in turn, and no saucer shows over the page or hides while it flies.
    const swarm = (id) => window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: id }));
    await part("seen", async () => {
      const was = await theme("dark");
      swarm("conga");
      await sleep(4000);
      await report(`SHOT_saucers rows=${rows()} open=${sky.dataset.open}`);
      await holdForShot("saucers", 1500);
      const crowded = await watch(6000), none = sky.dataset.open === "none";
      await report(`CROWDED rows=${rows()} window=${innerWidth}x${innerHeight} open=${sky.dataset.open} samples=${crowded.samples} shown=${crowded.shown} over=${crowded.over} on=${crowded.on}` +
        ` ok=${crowded.samples > 0 && crowded.over === 0 && none === (crowded.shown === 0)}`);
      await click("audio-stop");
      await until(() => rows() === 1, 10000);
      const home = await until(() => saucers().every((el) => inView(el) && drawn(el).length), 30000);
      const all = { samples: 0, shown: 0, hid: 0, over: 0, on: "none" }, flown = [];
      for (const id of ["drift", "wave", "fans", "mosh", "orbit", "conga", "flock"]) {
        swarm(id);
        const seen = await watch(4000);
        for (const k of ["samples", "shown", "hid", "over"]) all[k] += seen[k];
        if (seen.over) all.on = seen.on;
        if (sky.dataset.pattern === id) flown.push(id);
        if (["wave", "mosh", "conga"].includes(id)) {
          await report(`SHOT_open-${id} open=${sky.dataset.open}`);
          await holdForShot(`open-${id}`, 1500);
        }
      }
      await report(`SEEN theme=${document.documentElement.dataset.theme} rows=${rows()} open=${sky.dataset.open} home=${!!home} patterns=${flown.length} samples=${all.samples} shown=${all.shown} hid=${all.hid} over=${all.over} on=${all.on}` +
        ` ok=${!!home && flown.length === 7 && all.shown > 0 && all.over === 0 && all.hid <= all.samples / 50}`);
      swarm("conga");
      await theme(was);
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
      // Folded, the rows leave open sky under the list for the saucers to park in.
      await click("list-fold");
      await until(() => q("list-fold").getAttribute("aria-expanded") === "false", 5000);
      const shows = await until(() => saucers().find((el) => drawn(el).length), 60000);
      await report(`SHOT_aloft shows=${!!shows}`);
      await holdForShot("aloft", 1500);
      const [flying, aloft] = await Promise.all([drift(4000), watch(4000)]);
      swarm(null);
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
      const seen = await watch(2000);
      await report(`PARK parked=${sky.dataset.parked} still=${sky.dataset.still ?? "none"} motion=${document.documentElement.dataset.motion} flying=${flying} aloft=${!!shows} aloftOver=${aloft.over} drift=${parked} dancing=${dancing}` +
        ` shown=${seen.shown} over=${seen.over} on=${seen.on} saved=${(await invoke("get_settings")).settings.parkAliens}` +
        ` ok=${sky.dataset.parked === "true" && sky.dataset.still !== "true" && parked <= 16 && flying > parked && !!shows && aloft.over === 0 && seen.shown > 0 && seen.over === 0}`);
      await shot("parked");
    });

    // A pasted link: "Added … to the queue." shows under the link box, is said to a screen reader,
    // and goes by itself about 6 s later.
    await part("added", async () => {
      const line = () => q("queue-link-status")?.textContent.replace(/\s+/g, " ").trim() ?? "";
      const said = () => document.getElementById("queue-link-status").textContent.replace(/\s+/g, " ").trim();
      await type("queue-link-input", "__LINK__");
      await click("queue-link-add");
      const shown = await until(() => line().startsWith("Added"), 20000), at = Date.now(), heard = /^Added .+ to the queue\.$/.test(said());
      await report(`SHOT_added said=${said().replace(/ /g, "_") || "none"}`);
      await holdForShot("added", 1500);
      const gone = await until(() => !line(), 10000), after = Date.now() - at;
      await report(`ADDED shown=${!!shown} said=${heard} gone=${!!gone} after=${after}ms ok=${!!shown && heard && !!gone && after >= 5000 && after <= 8000}`);
      await report(`SHOT_added-gone line=${line() ? "shown" : "none"}`);
      await holdForShot("added-gone", 1500);
    });

    await report("EXIT 0");
  } catch (e) {
    await report("FAIL " + e.message);
    await report("EXIT 1");
  }
})();

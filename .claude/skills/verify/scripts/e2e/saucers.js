// T: saucers. The app picks a ringed, cherry saucer with rainbow lights in Settings, Profile, then
// hosts. A `mosh join` guest, dj, puts a beat on stage from its queue, eleven more guests and the
// last stable release's `mosh` (old, on `audiomosh/20`) join, and every guest loves the song, so
// their aliens dance in their saucers over the room. Then rex joins, the 16th member, and pops a
// headbang: its saucer plays it, while old is never sent it and stays. The swarm goes to the mosh
// pit and back to Auto, dj's saucer plays a showpiece, and Motion goes to Reduced, which parks
// every saucer, and back. In flight, during the showpiece and parked, the page pins where dj's
// alien is drawn and where it belongs, and verify.sh measures the two in a screenshot.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  // Every error the page throws, from the start: the journey counts them.
  const errors = [];
  window.addEventListener("error", (e) => errors.push(String(e.message)));
  window.addEventListener("unhandledrejection", (e) => errors.push(String(e.reason?.message ?? e.reason)));
  const thrown = () => errors.length + (errors.length ? ` (${errors[0].slice(0, 120)})` : "");
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    const root = document.documentElement;
    const saved = async () => (await invoke("get_settings")).settings;
    const sky = () => q("sky");
    const saucers = () => [...document.querySelectorAll('[data-testid="saucer"]')];
    const saucerOf = (idx) => document.querySelector(`[data-testid="saucer"][data-member="${idx}"]`);
    const until = async (ok, ms = 30000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !ok()) await sleep(100);
      return ok();
    };
    const members = async () => (await invoke("current_room")).room.members;
    const idxOf = async (name) => (await members()).find((m) => m.name === name)?.idx;
    const art = (el) => (el.querySelector("svg") ?? el).getBoundingClientRect();
    // How far the hull leans, in degrees: its bank in flight with any dance tilt.
    const tiltOf = (el) => {
      const deg = Number(/rotate\((-?[\d.]+)deg\)/.exec(el.querySelector("svg.ship")?.style.transform ?? "")?.[1] ?? 0);
      return Math.abs((((deg % 360) + 540) % 360) - 180);
    };
    const marked = (el) => !!el?.querySelector('[data-testid="stage-mark"]');
    // A saucer that plays no showpiece and shows no reaction: one that does may lean, lift or turn
    // its hull, even under reduced motion.
    const calm = (el) => !el.dataset.move && !el.dataset.react;
    // Marks where `who`'s alien is drawn and where it belongs, in colors nothing else on screen
    // uses, and holds them while verify.sh screenshots t-seat-<phase>: a magenta dot at the centre
    // of the alien's own SVG, and a green square around its seat, drawn last in the rider, over its
    // arms. WebKit lays out HTML in a foreignObject where it belongs and may paint it elsewhere, so
    // only the pixels tell. While it holds, dj's saucer flies over the others at full opacity, and
    // the bubbles' layer and the dome's front glass hide, so nothing covers or fades the two. Waits up to 10 s for the pose `ready` asks for.
    // With `out`, the rider is put out as at work in a menu (Saucer's `out`, which T's MENU step sees
    // on mo), and verify.sh looks for the dot in the whole window: the empty dome shows no alien. A
    // blue square drawn over the seat outside the rider shows that the dome itself is in the shot.
    const pin = async (who, phase, ready, out = false) => {
      await until(() => !!saucerOf(who) && ready(saucerOf(who)), 10000);
      const el = saucerOf(who), a = el?.querySelector("svg.alien"), g = el?.querySelector(".rider")?.firstElementChild;
      if (!a || !g) return report(`SEATSHOT phase=${phase} found=false`);
      // As the pose was when pinned: it eases on while the shot is taken.
      const tilt = tiltOf(el), move = el.dataset.move || "-", react = el.dataset.react || "-";
      const rect = (parent, attrs) => {
        const r = parent.appendChild(document.createElementNS("http://www.w3.org/2000/svg", "rect"));
        for (const [k, v] of Object.entries(attrs)) r.setAttribute(k, String(v));
        return r;
      };
      const h = a.width.baseVal.value / 2;
      const dot = rect(a, { x: 40, y: 40, width: 20, height: 20, fill: "#f0f" });
      const rider = g.parentElement, seat = g.getAttribute("transform");
      const ring = (parent, color, transform) =>
        rect(parent, { x: h - 13, y: h - 13, width: 26, height: 26, fill: "none", stroke: color, "stroke-width": 4, transform });
      const square = ring(rider, "#0f0", seat);
      const ref = out ? ring(rider.parentElement, "#00f", `${rider.getAttribute("transform") ?? ""} ${seat}`) : null;
      const talk = document.querySelector(".talk"), glass = rider.parentElement.nextElementSibling;
      const front = glass?.querySelector('path[d^="M29 66"]') ? glass : null;
      if (out) rider.classList.add("out");
      Object.assign(el.style, { opacity: "1", zIndex: "1" });
      for (const x of [talk, front]) if (x) x.style.visibility = "hidden";
      await sleep(300);
      if (out) await until(() => getComputedStyle(rider).opacity === "0", 2000); // its fade ends
      const b = out ? { left: 0, top: 0, width: innerWidth, height: innerHeight } : art(el), pad = out ? 0 : 80;
      await report(`SEATSHOT phase=${phase} marked=${marked(el)} move=${move} react=${react} tilt=${tilt.toFixed(0)} rider=${getComputedStyle(rider).opacity}` +
        ` view=${innerWidth}x${innerHeight}@${devicePixelRatio} near=${[b.left - pad, b.top - pad, b.width + 2 * pad, b.height + 2 * pad].map(Math.round).join(",")}`);
      await sleep(2500);
      dot.remove();
      square.remove();
      ref?.remove();
      if (out) rider.classList.remove("out");
      Object.assign(el.style, { opacity: "", zIndex: "" });
      for (const x of [talk, front]) if (x) x.style.visibility = "";
    };
    // The share of saucers whose art another saucer covers by more than a tenth of the smaller of
    // the two, sampled every 100 ms for `ms`; a pair that is crashing is left out.
    const crowding = async (ms) => {
      let crowded = 0, seen = 0;
      for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
        const all = saucers().map((el) => ({ box: art(el), crash: el.dataset.crash === "true" }));
        for (const a of all) {
          seen++;
          const hit = all.some((b) => {
            if (a === b || (a.crash && b.crash)) return false;
            const w = Math.min(a.box.right, b.box.right) - Math.max(a.box.left, b.box.left);
            const h = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top);
            const small = Math.min(a.box.width * a.box.height, b.box.width * b.box.height);
            return w > 0 && h > 0 && (w * h) / small > 0.1;
          });
          if (hit) crowded++;
        }
      }
      return seen ? ((100 * crowded) / seen).toFixed(1) : "none";
    };
    // Where each calm saucer is, by member.
    const places = () => new Map(saucers().filter(calm).map((el) => {
      const b = art(el);
      return [el.dataset.member, `${Math.round(b.x)},${Math.round(b.y)}`];
    }));

    // 1. Settings, Profile: the saucer maker. Each pick is a radio focused and checked, as an
    // arrow key does in a radio group (a script cannot send a trusted key).
    await click("settings-button");
    await click("settings-tab-profile");
    const maker = await wait("saucer-maker");
    const pick = async (part, value) => {
      const r = maker.querySelector(`[data-testid="saucer-${part}"] input[value="${value}"]`);
      if (!r) throw new Error(`no ${part} ${value} in the saucer maker`);
      r.focus();
      r.click();
      await sleep(250);
      return document.activeElement === r;
    };
    const focus = [await pick("hull", "ringed"), await pick("paint", "cherry"), await pick("lights", "rainbow")];
    let s = await saved();
    for (let i = 0; i < 50 && s.saucer?.lights !== "rainbow"; i++) { await sleep(100); s = await saved(); }
    maker.scrollIntoView({ block: "center" });
    await report("MAKER saved=" + [s.saucer?.hull, s.saucer?.paint, s.saucer?.lights].join("/") + " focus=" + focus.every(Boolean) +
      " said=" + JSON.stringify(q("saucer-said")?.textContent.trim() ?? "") + " randomize=" + !!q("saucer-randomize") + " errors=" + thrown());
    await sleep(2500); // verify.sh screenshots t-maker
    await click("settings-close");

    // 2. Host. dj's beat takes the stage from its queue, and the guests join and love it.
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    await until(() => saucers().length >= 15, 90000);
    await until(() => q("stage-card")?.dataset.state === "playing", 60000);
    await until(() => saucers().filter((el) => el.dataset.dancing === "true").length >= 10, 30000);
    const mine = saucerOf(0);
    await report("SWARM saucers=" + saucers().length + " dancing=" + saucers().filter((el) => el.dataset.dancing === "true").length +
      " pattern=" + sky()?.dataset.pattern + " hidden=" + (sky()?.getAttribute("aria-hidden") === "true") +
      " pointer=" + getComputedStyle(sky()).pointerEvents +
      " mine=" + !!mine + " errors=" + thrown());
    await sleep(5000); // verify.sh records t-dance
    // mo works in Settings: its alien hovers by the Settings button and its saucer flies on empty.
    const mo = saucers().find((el) => el.querySelector(".nm")?.textContent === "mo");
    const rider = mo?.querySelector(".rider");
    await until(() => rider && getComputedStyle(rider).opacity === "0", 5000);
    await report("MENU member=" + mo?.dataset.member + " out=" + rider?.classList.contains("out") + " opacity=" + (rider && getComputedStyle(rider).opacity) +
      " presence=" + !!document.querySelector('[data-presence][data-alien="' + mo?.dataset.member + '"]') +
      " others-out=" + saucers().filter((el) => el !== mo && el.querySelector(".rider.out")).length);

    // 3. rex, the 16th, pops a headbang.
    await report("READY_REX");
    await until(() => saucers().length >= 16, 60000);
    const rex = await idxOf("rex");
    const banged = await until(() => saucerOf(rex)?.dataset.react === "headbang", 30000);
    await report("REACT member=rex react=" + saucerOf(rex)?.dataset.react + " seen=" + banged + " saucers=" + saucers().length + " errors=" + thrown());
    await sleep(600); // verify.sh screenshots t-react mid-headbang
    // Crowding is measured in a layout, once the saucers hold their places in it. The room rolls
    // its own pattern, and the mosh pit, which rushes and crashes on purpose, comes up about one
    // section in three with this loud, loved song. The wave keeps each saucer's column, and a
    // saucer that the last pattern left across the room takes seconds to fly there, passing its
    // neighbours on the way, so the count waits until no saucer drifts 10 px sideways in a second.
    // It waits up to 30 s: the sky counts a frame longer than 50 ms as 50 ms (`step` in flight.ts),
    // so below 20 frames a second it flies slower than the clock, as with a mark that moves on
    // stage on a slow runner. CROWD says how long the wait took and how many frames the page drew.
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: "wave" }));
    await until(() => sky()?.dataset.pattern === "wave", 10000);
    const trail = [];
    let frames = 0, counting = true;
    const t0 = performance.now(), count = () => { frames++; if (counting) requestAnimationFrame(count); };
    requestAnimationFrame(count);
    const settled = await until(() => {
      const now = Date.now(), xs = saucers().map((el) => { const b = art(el); return b.left + b.width / 2; });
      trail.push({ now, xs });
      while (trail[0].now < now - 1000) trail.shift();
      const then = trail[0];
      return now - then.now >= 900 && then.xs.length === xs.length && xs.every((x, i) => Math.abs(x - then.xs[i]) <= 10);
    }, 30000);
    counting = false;
    await report("CROWD saucers=" + saucers().length + " pattern=" + sky()?.dataset.pattern + " settled=" + settled + " waited=" + Math.round(performance.now() - t0) +
      "ms frames=" + frames + " crowded=" + (await crowding(3000)) + "%");
    await sleep(300); // verify.sh screenshots t-swarm
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: null }));

    // 4. The mosh pit, forced, then Auto again.
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: "mosh" }));
    await until(() => sky()?.dataset.pattern === "mosh", 10000);
    await report("MOSHING");
    const rushed = new Set(), crashed = new Set();
    for (const end = Date.now() + 8000; Date.now() < end; await sleep(50)) {
      for (const el of saucers()) {
        if (el.dataset.rush === "true") rushed.add(el.dataset.member);
        if (el.dataset.crash === "true") crashed.add(el.dataset.member);
      }
    }
    await report("MOSH pattern=" + sky()?.dataset.pattern + " rushed=" + rushed.size + " crashed=" + crashed.size + " errors=" + thrown());
    await sleep(2500); // verify.sh screenshots t-mosh
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: null }));
    const dj = await idxOf("dj");
    await pin(dj, "flight", (el) => tiltOf(el) >= 6 && calm(el));
    await pin(dj, "out", calm, true);

    // 5. dj, on stage, plays a showpiece. Its party hat, a head mark, stays on while it plays.
    window.dispatchEvent(new CustomEvent("mosh-e2e:move", { detail: { member: dj, move: "cow" } }));
    const moved = await until(() => saucerOf(dj)?.dataset.move === "cow", 5000);
    await report("MOVE member=dj move=" + saucerOf(dj)?.dataset.move + " seen=" + moved + " errors=" + thrown());
    await sleep(1000); // verify.sh screenshots t-move
    await pin(dj, "move", (el) => el.dataset.move === "cow");

    // 6. Motion: Reduced parks every saucer and runs no animation.
    await click("settings-button");
    await click("settings-tab-appearance");
    await click("settings-motion-reduce");
    await click("settings-close");
    await until(() => root.dataset.motion === "reduce" && sky()?.dataset.still === "true", 10000);
    await sleep(1500);
    // The hold compares only saucers calm in both samples: a showpiece that starts between them
    // sets its still pose, and a reaction lifts or turns a saucer.
    const p1 = places();
    await sleep(1000);
    const p2 = places(), steady = [...p1.keys()].filter((m) => p2.has(m));
    const strayed = steady.filter((m) => p1.get(m) !== p2.get(m)), held = strayed.length === 0;
    const shifted = held ? "" : " moved=" + strayed.slice(0, 4).map((m) => `m${m}@${p1.get(m)}>${p2.get(m)}`).join(";");
    const running = document.getAnimations().filter((a) => a.playState === "running" && sky()?.contains(a.effect?.target)).length;
    await report("STILL motion=" + root.dataset.motion + " still=" + sky()?.dataset.still + " saucers=" + saucers().length +
      " steady=" + steady.length + " held=" + held + " running=" + running + " crowded=" + (await crowding(500)) + "% errors=" + thrown() + shifted);
    await sleep(1500); // verify.sh screenshots t-still
    // A parked saucer dims while a focused control lies under its name tag alone. No control of the
    // room lies under a parked tag, so a small button goes there, clear of the saucer's middle, and
    // takes the focus. The tag hangs 50k + 2 px below the middle, at 70 + 30k + 2 px in the craft.
    const parked = saucers().filter((el) => +el.dataset.member !== dj && !["over", "clear", "away"].some((c) => el.classList.contains(c)));
    const lit = parked.at(-1), tag = lit.querySelector(".tag"), t = tag.getBoundingClientRect();
    const k = (parseFloat(tag.style.top) - 72) / 30, r = 50 * k, cx = t.left + t.width / 2, cy = t.top - 50 * k - 2;
    const button = document.createElement("button");
    button.setAttribute("aria-label", "test control");
    Object.assign(button.style, { position: "fixed", left: `${cx - 20}px`, top: `${t.top + t.height / 2 - 7}px`, width: "40px", height: "14px",
      zIndex: "29", padding: "0", background: "#fff", border: "2px solid #2370cd", borderRadius: "4px" });
    sky().parentElement.append(button);
    button.focus();
    await sleep(400); // the still loop reads the keep-outs every 120 ms
    // The fade before #212 tested only the middle, within 0.8 r and 0.6 r of the control plus 8 px.
    const b = button.getBoundingClientRect();
    const middle = cx > b.left - 8 - 0.8 * r && cx < b.right + 8 + 0.8 * r && cy > b.top - 8 - 0.6 * r && cy < b.bottom + 8 + 0.6 * r;
    await report("FOCUS member=" + lit.dataset.member + " focused=" + (document.activeElement === button) + " clear=" + lit.classList.contains("clear") +
      " opacity=" + getComputedStyle(lit).opacity + " middle=" + middle + " errors=" + thrown());
    await sleep(1500); // verify.sh screenshots t-still-focus
    button.remove();
    await sleep(400);
    await report("UNFOCUS member=" + lit.dataset.member + " clear=" + lit.classList.contains("clear"));
    await pin(dj, "rest", calm);
    await click("settings-button");
    await click("settings-tab-appearance");
    await click("settings-motion-full");
    await click("settings-close");
    await until(() => root.dataset.motion === "full", 5000);

    // 7. old, on 0.4.0, is still here with a saucer drawn from its alien.
    const old = await idxOf("old");
    const view = (await members()).find((m) => m.idx === old);
    await report("OLD here=" + (old !== undefined) + " saucer=" + !!saucerOf(old) + " hull=" + view?.saucer?.hull + " errors=" + thrown());
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

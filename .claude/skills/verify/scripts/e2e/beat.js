// The app joins a `mosh host --mode queue --queue <beat>` room late, and first reads the line that
// shows how far the beat has played. Then it samples its stage bars while the beat plays.
// MOSH_E2E_OUTPUT records what the app hears, which beat.py compares the bars against.
// Then it presses the stage card's look button through mirror, peaks and wave, 4 s each, and checks
// that each style drew itself and moved with the beat, and that the peaks caps land in a rest;
// then through the seven canvas visuals, each with 2.5 s of quiet for verify.sh's CPU reading and
// close-up and 3 s of its canvases read every 40 ms; then once more through all eleven looks with
// reduced motion, each of which must hold one still frame. verify.sh records a close-up of each.
// From the join on, a watcher reports each bubble the room shows (`BUBBLE id=<n> from=<member> kind=<kind>`),
// which is how verify.sh knows the room showed the quiet and the loud line the aliens say as the
// beat is hushed, and when to screenshot them (`g-quiet`, `g-loud`). The bubble's id is the one the
// host's log prints with its cue. The watcher changes no step.
// verify.sh replaces __TICKET__ in a private copy that it deletes after the run.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await type("name-input", "tester");
    // The CI recording runs while the ticket sits in this field, so paste only when the field masks it.
    const field = await wait("ticket-input");
    if (field.type !== "password") { await report("FAIL the ticket field does not mask the ticket"); await report("EXIT 4"); return; }
    await report("MASKED type=" + field.type);
    await type("ticket-input", "__TICKET__");
    await click("join-button");
    await openIn("crew-button", "member-0", 30000);
    await report("JOINED");
    const seen = new Set();
    setInterval(() => {
      for (const b of document.querySelectorAll('[data-testid^="bubble-"][data-id]')) {
        if (seen.has(b.dataset.id)) continue;
        seen.add(b.dataset.id);
        void report("BUBBLE id=" + b.dataset.id + " from=" + b.dataset.testid.slice(7) + " kind=" + b.dataset.kind);
      }
    }, 100);
    // A late join: the host's queue has played the beat since the host started. On its first draw
    // the line stands where the host has reached, which verify.sh compares with when the host's
    // queue started. With the pointer at the line's start, the time on the right is the whole
    // length. Only the track's owner gets a slider and its thumb.
    const stageLine = await wait("stage-line", 30000);
    const drawn = Date.now();
    const leftS = () => { const m = /\u2212(\d+):(\d\d)/.exec(q("stage-left")?.textContent ?? ""); return m ? Number(m[1]) * 60 + Number(m[2]) : NaN; };
    const f0 = Number(stageLine.querySelector(".fill").style.getPropertyValue("--f"));
    const l0 = leftS();
    const rail = stageLine.querySelector(".rail").getBoundingClientRect();
    stageLine.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: Math.round(rail.left), clientY: rail.top + rail.height / 2 }));
    await sleep(50);
    const length = /\u2212(\d+):(\d\d)/.exec(q("stage-left").textContent);
    stageLine.dispatchEvent(new PointerEvent("pointerleave"));
    const lengthMs = length ? (Number(length[1]) * 60 + Number(length[2])) * 1000 : NaN;
    await report("LATE seek=" + !!q("stage-seek") + " seekable=" + stageLine.classList.contains("seekable") + " thumb=" + !!stageLine.querySelector(".thumb") +
      " length=" + length?.slice(1).join(":") + " at=" + Math.round(f0 * lengthMs) + " left=" + l0 + "s drawn=" + drawn);
    // A new install shows Halo + Ribbons; the bars come first, as this journey always read them.
    await pickLook("bars");
    const eq = await wait("stage-eq", 30000);
    const live = () => q("stage-card")?.dataset.state === "playing" && eq.classList.contains("on");
    for (let i = 0; i < 300 && !live(); i++) await sleep(100);
    await report("PLAYING state=" + q("stage-card")?.dataset.state + " on=" + eq.classList.contains("on"));
    // The card's box in device pixels, for verify.sh's close-ups.
    const rect = () => {
      const r = q("stage-card").getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * devicePixelRatio)).join(",");
    };
    // The bars with nothing reading them for 2.5 s: verify.sh's CPU baseline for the visuals below.
    await report("LOOK_START bars card=" + rect());
    await sleep(2500);
    // verify.sh records the stage card alone from here and screenshots the room.
    await report("CARD card=" + rect());
    await sleep(1500);
    // Each bar's height as the screen shows it, mid transition included. A bar with no transform is
    // an idle one, which stands at the idle height (`IDLE` in levels.ts), not at full height.
    const IDLE = 0.12;
    const height = (bar) => {
      const m = /matrix\(([^)]+)\)/.exec(getComputedStyle(bar).transform);
      return m ? Number(m[1].split(",")[3]) : IDLE;
    };
    const bars = () => [...q("stage-eq").querySelectorAll(":scope > i")];
    // A rest: every bar at the floor. The beat rests 2 s in every 10 s (beat.py), and its tails and
    // the bars' fall leave about 1 s of it with every bar down.
    const PERIOD = 10000;
    const low = (h) => h.every((v) => v <= 0.1);
    const samples = [];
    const lows = [];
    const t0 = performance.now();
    for (let t = 0; t < 10000; t = performance.now() - t0) {
      const h = bars().map(height);
      samples.push(Math.round(t) + ":" + h.map((v) => v.toFixed(3)).join(","));
      lows.push([t0 + t, low(h)]);
      await sleep(15);
    }
    // The start of the first run of rest at least 0.6 s long, or null: where the beat's rests fall.
    const restStart = (series) => {
      let from = null;
      for (const [t, l] of series) {
        if (!l) from = null;
        else if (from === null) from = t;
        else if (t - from >= 600) return from;
      }
      return null;
    };
    const rest = restStart(lows);
    for (let i = 0; i < samples.length; i += 25) await report("BEATS " + samples.slice(i, i + 25).join(";"));
    await report("SAMPLED n=" + samples.length + " animated=" + bars().some((b) => getComputedStyle(b).animationName !== "none"));
    // The late guest's time left has counted down since the first draw, second for second.
    // verify.sh screenshots the card after LATE_RUN.
    const l1 = leftS(), since = Date.now() - drawn;
    await report("LATE_RUN down=" + (Math.abs((l0 - l1) * 1000 - since) <= 1500) + " left=" + l0 + "s," + l1 + "s after=" + since + "ms");
    await sleep(2000);

    // The other styles. Each press saves the setting, so wait for the card to show the new style.
    const spread = (xs) => (xs.length ? Math.max(...xs) - Math.min(...xs) : 0);
    // Each cap's rise from the floor as a share of the bars' height, read from its transform.
    const caps = () => {
      const eq = q("stage-eq");
      return [...eq.querySelectorAll(":scope > b")].map((c) => {
        const m = /matrix\(([^)]+)\)/.exec(getComputedStyle(c).transform);
        return m ? -Number(m[1].split(",")[5]) / eq.getBoundingClientRect().height : 0;
      });
    };
    // The y of each point of the wave's path: its start, then the end of each curve.
    const wavePoints = () => { const n = (q("stage-wave")?.getAttribute("d") ?? "").match(/-?\d+\.\d+/g) ?? []; return n.filter((_, i) => i === 1 || (i > 1 && (i - 2) % 6 === 5)).map(Number); };
    for (const style of ["mirror", "peaks", "wave"]) {
      // Peaks starts a second before a rest, so its 4 s, and verify.sh's close-up, hold the caps
      // falling onto the resting bars.
      if (style === "peaks" && rest !== null) await sleep((((rest - 1000 - performance.now()) % PERIOD) + PERIOD) % PERIOD);
      await pickLook(style);
      for (let i = 0; i < 50 && q("stage-eq")?.dataset.style !== style; i++) await sleep(100);
      const label = q("stage-bars-style").getAttribute("aria-label");
      await report("STYLE_START " + style + " label=" + label);
      const eq = q("stage-eq");
      const per = [[], [], [], [], [], [], []];
      const capSeries = [[], [], [], [], [], [], []];
      const paths = new Set();
      const tops = [];
      const peaksLow = [];
      let above = 0;
      let n = 0;
      const start = performance.now();
      while (performance.now() - start < 4000) {
        if (style === "wave") {
          paths.add(q("stage-wave")?.getAttribute("d"));
          const ys = wavePoints();
          if (ys.length) tops.push(Math.min(...ys));
        } else {
          const h = bars().map(height);
          h.forEach((v, i) => per[i].push(v));
          if (style === "peaks") {
            const c = caps();
            c.forEach((v, i) => capSeries[i].push(v));
            // A cap rides at its bar's height or above, give or take the frame in flight.
            if (c.length === 7 && c.every((v, i) => v >= h[i] - 0.1)) above++;
            // In a rest, whether every cap has come down onto its bar.
            peaksLow.push([performance.now(), low(h), c.length === 7 && c.every((v, i) => v <= h[i] + 0.03)]);
          }
        }
        n++;
        await sleep(40);
      }
      let line;
      if (style === "wave") {
        const drew = q("stage-wave") !== null && bars().length === 0 && (q("stage-wave").getAttribute("d") ?? "").includes(" C");
        line = "rendered=" + (eq.dataset.style === style && drew) + " distinct=" + paths.size + " moved=" + (spread(tops) >= 6) + " spread=" + spread(tops).toFixed(1);
      } else {
        const origin = getComputedStyle(bars()[0]).transformOrigin.split(" ");
        const centered = Math.abs(parseFloat(origin[1]) - bars()[0].offsetHeight / 2) < 1.5;
        const drew = eq.dataset.style === style && bars().length === 7 && (style === "mirror" ? centered : style === "peaks" ? caps().length === 7 : caps().length === 0);
        const move = Math.max(...per.map(spread));
        const capMove = style === "peaks" ? Math.max(...capSeries.map(spread)) : 0;
        // The longest rest, and whether every cap sat on its bar at its end: a silent stage sends no
        // frames, and the caps must still land.
        let from = null;
        let quiet = { ms: 0, landed: false };
        for (const [t, isLow, down] of peaksLow) {
          if (!isLow) { from = null; continue; }
          from ??= t;
          if (t - from >= quiet.ms) quiet = { ms: t - from, landed: down };
        }
        line = "rendered=" + drew + " moved=" + (move >= 0.3 && (style !== "peaks" || capMove >= 0.2)) + " spread=" + move.toFixed(2) + (style === "peaks" ? " capSpread=" + capMove.toFixed(2) + " capsAbove=" + (above / n >= 0.9) + " rest=" + Math.round(quiet.ms) + "ms landed=" + (quiet.ms >= 600 && quiet.landed) : "");
      }
      await report("STYLE " + style + " " + line);
    }

    // The visuals. Each one's canvases are read for 3 s, 6 s for the two that bump the cover, since the
    // engine finds a beat in this track about every 2 s and not at once after a rest. It has ink, it
    // changes picture, its ink swells and falls with the music, it leaves everything below the row
    // clear but for the Aurora, it draws in front of the cover only inside the cover's box, and only
    // the Halo bumps the cover, with a transform.
    const coverScale = () => {
      const e = (q("stage-art") ?? q("stage-art-none"))?.parentElement;
      const m = e && /matrix\(([^)]+)\)/.exec(getComputedStyle(e).transform);
      return m ? Number(m[1].split(",")[0]) : 1;
    };
    // The JS cost of a frame: for `ms`, every animation-frame callback the page runs is timed, which
    // is the visual's draw, and a callback of our own counts the frames the window shows.
    const frameCost = (ms) => new Promise((done) => {
      const raf = window.requestAnimationFrame;
      const costs = [];
      let frames = 0;
      let over = false;
      window.requestAnimationFrame = (cb) => raf.call(window, (t) => {
        const s = performance.now();
        try { cb(t); } finally { costs.push(performance.now() - s); }
      });
      const count = () => { frames++; if (!over) raf.call(window, count); };
      raf.call(window, count);
      setTimeout(() => {
        over = true;
        window.requestAnimationFrame = raf;
        costs.sort((a, b) => a - b);
        const mean = costs.length ? costs.reduce((a, b) => a + b, 0) / costs.length : 0;
        const p95 = costs.length ? costs[Math.min(costs.length - 1, Math.floor(costs.length * 0.95))] : 0;
        done("ms=" + mean.toFixed(2) + "/" + p95.toFixed(2) + " fps=" + Math.round(frames / (ms / 1000)));
      }, ms);
    });
    for (const look of ["haloRibbons", "ribbons", "halo", "moons", "sparks", "aurora", "river"]) {
      await pickLook(look);
      await report("LOOK_START " + look + " card=" + rect());
      const cost = await frameCost(2500);
      const sums = new Set();
      const energy = [];
      let drawn = 0;
      let bump = 1;
      for (const end = Date.now() + (look.startsWith("halo") ? 6000 : 3000); Date.now() < end; await sleep(40)) {
        const i = ink();
        if (i) { sums.add(i.sum); energy.push(i.energy); drawn = Math.max(drawn, i.drawn); }
        bump = Math.max(bump, coverScale());
      }
      const out = spill();
      const swing = energy.length ? (Math.max(...energy) - Math.min(...energy)) / Math.max(...energy, 1e-6) : 0;
      await report("LOOK " + look + " rendered=" + (q("stage-card").dataset.look === look && !q("stage-eq") && drawn >= 0.01) + " moved=" + (sums.size >= 20) + " follows=" + (swing >= 0.05) +
        " frames=" + sums.size + " drawn=" + drawn.toFixed(3) + " swing=" + swing.toFixed(2) + " bump=" + bump.toFixed(3) + " thump=" + (bump > 1.005) + " " + cost + " edge=" + (out?.edge ?? "none") + " text=" + (out?.text ?? "none") + " below=" + (out?.below ?? "none") + " outside=" + (out?.outside ?? "none"));
    }

    // Reduced motion: the page asks for no levels, and every look holds one still frame. A visual's
    // is its canvases; a bar style's is its bars, caps and curve. 2.5 s of the river's, with nothing
    // reading it, is verify.sh's CPU reading.
    // Picked in Settings as a member picks it: each look saved afterwards writes the root's
    // `data-motion` again from the setting, so one set by hand would last only until the first.
    const setMotion = async (value) => {
      const checked = () => document.querySelector("input[name='settings-motion']:checked")?.value;
      await click("settings-button");
      await click("settings-tab-appearance");
      const radio = await wait("settings-motion-" + value, 5000);
      const was = checked();
      radio.click();
      for (let i = 0; i < 50 && checked() !== value; i++) await sleep(100);
      await click("settings-close");
      return was;
    };
    const root = document.documentElement;
    const motion = await setMotion("reduce");
    await sleep(800);
    await report("REDUCED motion=" + root.dataset.motion);
    await report("REDUCED_START card=" + rect());
    await sleep(2500);
    const picture = () => {
      const i = ink();
      return i ? "ink" + i.sum : [...(q("stage-eq")?.children ?? [])].map((c) => c.style.cssText).join("|") + (q("stage-wave")?.getAttribute("d") ?? "");
    };
    for (const look of ["bars", "mirror", "peaks", "wave", "haloRibbons", "ribbons", "halo", "moons", "sparks", "aurora", "river"]) {
      await pickLook(look);
      await sleep(500);
      const pictures = new Set();
      let drawn = 0;
      for (const end = Date.now() + 800; Date.now() < end; await sleep(40)) {
        pictures.add(picture());
        drawn = Math.max(drawn, ink()?.drawn ?? (q("stage-eq") ? 1 : 0));
      }
      await report("STILL " + look + " held=" + (pictures.size === 1 && root.dataset.motion === "reduce") + " drawn=" + (drawn >= 0.01) + " frames=" + pictures.size);
    }
    await setMotion(motion || "system");
    await sleep(500);

    await click("leave-button");
    await wait("name-input");
    await report("LEFT");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

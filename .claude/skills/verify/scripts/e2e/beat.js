// The app joins a `mosh host --mode queue --queue <beat>` room late, and first reads the line that
// shows how far the beat has played. Then it samples its stage bars while the beat plays.
// MOSH_E2E_OUTPUT records what the app hears, which beat.py compares the bars against.
// Then it presses the stage card's style button through mirror, peaks and wave, 4 s each, and checks
// that each style drew itself and moved with the beat, and that the peaks caps land in a rest;
// verify.sh records a close-up of each.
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
    const eq = await wait("stage-eq", 30000);
    const live = () => q("stage-card")?.dataset.state === "playing" && eq.classList.contains("on");
    for (let i = 0; i < 300 && !live(); i++) await sleep(100);
    await report("PLAYING state=" + q("stage-card")?.dataset.state + " on=" + eq.classList.contains("on"));
    // verify.sh records the stage card alone from here and screenshots the room.
    const card = q("stage-card").getBoundingClientRect();
    await report("CARD card=" + [card.x, card.y, card.width, card.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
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
      await click("stage-bars-style");
      for (let i = 0; i < 50 && q("stage-eq").dataset.style !== style; i++) await sleep(100);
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
    await click("leave-button");
    await wait("name-input");
    await report("LEFT");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

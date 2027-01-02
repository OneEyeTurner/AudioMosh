// T: saucers. The app picks a ringed, cherry saucer with rainbow lights in Settings, Profile, on the
// maker's Saucer tab, then hosts. 14 `mosh join` guests each fly a different full saucer look that
// verify.sh sends (`__LOOKS__`, from saucer-looks.mjs), the last release's `mosh` (old, on
// `audiomosh/20`) sends none, and every guest loves the song, so their aliens dance in their saucers
// over the room. dj puts a beat on stage from its queue. rex joins last, the 16th member, and pops a
// headbang: its saucer plays it, while old is never sent it and stays. The page checks that the app
// holds and draws every look byte for byte, draws it as a build before the saucer look does while
// `mosh-e2e:old-saucers` is on, sends the swarm to the mosh pit and back to Auto, has dj's saucer
// play a showpiece, and sets Motion to Reduced, which parks every saucer and stops every trail. In
// flight, during the showpiece and parked, the page pins where dj's alien is drawn and where it
// belongs, and verify.sh measures the two in a screenshot.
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
    // What each guest sends: its saucer look's 13 bytes and its nearest #153 saucer, from saucer-looks.mjs.
    const LOOKS = __LOOKS__;
    // A saucer's art is its first svg, the 120 x 100 box (`svg.ship`): the trail draws inside it, as
    // markup that leaves the box on the side the saucer flies from, so it adds no box of its own.
    const art = (el) => (el.querySelector("svg") ?? el).getBoundingClientRect();
    // How far the hull leans, in degrees: its bank in flight with any dance tilt.
    const tiltOf = (el) => {
      const deg = Number(/rotate\((-?[\d.]+)deg\)/.exec(el.querySelector("svg.ship")?.style.transform ?? "")?.[1] ?? 0);
      return Math.abs((((deg % 360) + 540) % 360) - 180);
    };
    const marked = (el) => !!el?.querySelector('[data-testid="stage-mark"]');
    // A saucer with no showpiece cued or playing and no reaction: one with either may lean, lift or
    // turn its hull, even under reduced motion. A showpiece's cue sets `show` two beats before `data-move`.
    const calm = (el) => !el.classList.contains("show") && !el.dataset.move && !el.dataset.react;
    // Stops the sky while `hold(true)`: a frame asked for waits until `hold(false)`, and a timer set
    // from here on (the one that draws parked saucers) skips its ticks. A flying saucer turns edge-on
    // in a few frames, and verify.sh takes its screenshot some time after a report, so only a held
    // pose is the pose in the shot. The sky takes the wait as one long frame.
    const hold = (() => {
      const raf = window.requestAnimationFrame.bind(window), cancel = window.cancelAnimationFrame.bind(window);
      const interval = window.setInterval.bind(window), asked = new Map();
      let held = false, id = 1e9; // over the ids of the frames already asked for
      const wait = (n) => raf((t) => {
        if (held) return wait(n);
        const cb = asked.get(n);
        asked.delete(n);
        cb?.(t);
      });
      window.requestAnimationFrame = (cb) => { asked.set(++id, cb); wait(id); return id; };
      window.cancelAnimationFrame = (n) => { if (!asked.delete(n)) cancel(n); };
      window.setInterval = (cb, ms, ...args) => interval(() => { if (!held) cb(...args); }, ms);
      return (on) => { held = on; };
    })();
    // Whether a screenshot of this pose can show an alien in its seat. The dance's spin squeezes the
    // ship to a line twice a turn: under 0.7 of its width the 7 px dot has too few solid pixels for
    // seat.py. A flip near the top of the room swings the dome behind the header, or out of the window.
    // The nod and the shake move the rider in its dome on purpose, so its seat is judged between them.
    const SQUEEZE_MIN = 0.7, REST_UNITS = 1.5, REST_DEG = 2;
    const readable = (el, rider, seat) => {
      const scale = /scale\((-?[\d.]+)(?:, (-?[\d.]+))?\)/.exec(el.querySelector("svg.ship").style.transform);
      if (!scale || Math.abs(scale[1] / (scale[2] ?? scale[1])) < SQUEEZE_MIN) return false;
      const m = rider.parentElement.getCTM().inverse().multiply(rider.getCTM());
      const at = seat.transform.baseVal.getItem(0).matrix, x = at.e + seat.x.baseVal.value + 13, y = at.f + seat.y.baseVal.value + 13;
      if (Math.hypot(m.a * x + m.c * y + m.e - x, m.b * x + m.d * y + m.f - y) > REST_UNITS) return false;
      if (Math.abs((Math.atan2(m.b, m.a) * 180) / Math.PI) > REST_DEG) return false;
      const b = seat.getBoundingClientRect();
      return [[b.left, b.top], [b.right, b.top], [b.left, b.bottom], [b.right, b.bottom]].every(([px, py]) => {
        const over = document.elementFromPoint(px, py); // null out of the window
        return over && !over.closest("header, .toasts");
      });
    };
    // Marks where `who`'s alien is drawn and where it belongs, in colors nothing else on screen
    // uses, and holds them while verify.sh screenshots t-seat-<phase>: a magenta dot at the centre
    // of the alien's own SVG, and a green square around its seat, drawn in the dome outside the
    // rider, so a rider off its seat leaves the square behind. WebKit lays out HTML in a
    // foreignObject where it belongs and may paint it elsewhere, so only the pixels tell. Until the
    // shot is taken, dj's saucer flies over the others at full opacity, the sky lies over the page as
    // it does with "Keep aliens off the controls" off, so no card covers the saucer, and the bubbles'
    // layer, the dome's front glass and the name tag, which a flip swings the dome behind, hide, so
    // nothing covers or fades the two. Samples the saucer every 100 ms over up to 10 s of the sky's
    // own time for the pose `ready` asks for, `readable` too, and holds the first such frame for the
    // shot. `posed=false` says that none came.
    // With `out`, the rider is put out as at work in a menu (Saucer's `out`, which T's MENU step sees
    // on mo), and verify.sh looks for the dot in the whole window: the empty dome shows no alien, nor
    // the green square, which the rider then carries. A blue square drawn over the seat outside the
    // rider shows that the dome itself is in the shot.
    const POSE_SKY_MS = 10000, POSE_CAP_MS = 25000;
    const pin = async (who, phase, ready, out = false) => {
      await until(() => !!saucerOf(who), 10000);
      const el = saucerOf(who), a = el?.querySelector("svg.alien"), g = el?.querySelector(".rider")?.firstElementChild;
      if (!a || !g) return report(`SEATSHOT phase=${phase} found=false`);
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
      const square = ring(out ? rider : rider.parentElement, "#0f0", seat);
      const ref = out ? ring(rider.parentElement, "#00f", `${rider.getAttribute("transform") ?? ""} ${seat}`) : null;
      const veils = [document.querySelector(".talk"), rider.parentElement.nextElementSibling, el.querySelector(".tag")];
      if (out) rider.classList.add("out");
      Object.assign(el.style, { opacity: "1", zIndex: "1" });
      sky().style.zIndex = "30";
      for (const x of veils) if (x) x.style.visibility = "hidden";
      if (out) await until(() => getComputedStyle(rider).opacity === "0", 2000); // its fade ends
      const clock = skyClock();
      const posed = await untilSky(clock, () => ready(el) && readable(el, rider, square), POSE_SKY_MS, POSE_CAP_MS);
      hold(true); // in the same task as the last sample, so no frame comes between
      try {
        clock.stop();
        const tilt = tiltOf(el), move = el.dataset.move || "-", react = el.dataset.react || "-";
        await sleep(300); // the held frame is painted
        const b = out ? { left: 0, top: 0, width: innerWidth, height: innerHeight } : art(el), pad = out ? 0 : 80;
        await report(`SEATSHOT phase=${phase} marked=${marked(el)} posed=${posed} move=${move} react=${react} tilt=${tilt.toFixed(0)} rider=${getComputedStyle(rider).opacity}` +
          ` view=${innerWidth}x${innerHeight}@${devicePixelRatio} near=${[b.left - pad, b.top - pad, b.width + 2 * pad, b.height + 2 * pad].map(Math.round).join(",")}`);
        await sleep(2500);
      } finally {
        hold(false); // a report that fails must not leave the page stopped
      }
      dot.remove();
      square.remove();
      ref?.remove();
      if (out) rider.classList.remove("out");
      Object.assign(el.style, { opacity: "", zIndex: "" });
      sky().style.zIndex = "";
      for (const x of veils) if (x) x.style.visibility = "";
    };
    const trailBox = (el) => el.querySelector('svg.ship g[transform="translate(-82 10)"]');
    const trailWorn = () => saucers().filter((el) => trailBox(el)?.childElementCount > 0);
    // Whether a saucer's trail shows beside its art at this instant: drawn, not cut off at the art's box,
    // and more than 10 px past it on either side. A hidden trail's box is empty and sits at 0,0.
    const leavesArt = (el) => {
      const a = art(el), t = trailBox(el).getBoundingClientRect(), css = getComputedStyle(trailBox(el));
      return t.width > 0 && css.visibility === "visible" && getComputedStyle(el.querySelector("svg.ship")).overflow === "visible" &&
        (t.left < a.left - 10 || t.right > a.right + 10);
    };
    // How many of `els` have a trail that leaves the art at some sample within 8 s of the sky's time. One
    // instant cannot tell: a saucer that spins is squeezed edge-on twice a turn, its trail with it, and one
    // that flips holds its trail straight up or down for a moment. A trail drawn inside the art stays
    // inside it in every pose. 8 s covers the longest showpiece (8 beats) down to 60 beats a minute.
    const TRAIL_SKY_MS = 8000, TRAIL_CAP_MS = 15000;
    const trailsOutside = async (els) => {
      const clock = skyClock(), out = new Set();
      await untilSky(clock, () => {
        for (const el of els) if (leavesArt(el)) out.add(el);
        return out.size === els.length;
      }, TRAIL_SKY_MS, TRAIL_CAP_MS);
      clock.stop();
      return out.size;
    };
    // The art box and the trail's together, to show what counting a trail as crowding would cost.
    const withTrail = (el) => {
      const a = art(el), t = trailBox(el)?.childElementCount ? trailBox(el).getBoundingClientRect() : a;
      return { left: Math.min(a.left, t.left), right: Math.max(a.right, t.right), top: Math.min(a.top, t.top), bottom: Math.max(a.bottom, t.bottom),
        get width() { return this.right - this.left; }, get height() { return this.bottom - this.top; } };
    };
    // The hull a saucer draws, read from the rim's clip ellipse, whose width is the hull's own (`RIM` in saucerArt.ts).
    const HULLS = { 54: "classic", 58: "flat", 36: "ringed", 40: "pod", 46: "bell", 50: "stacked", 52: "wedge", 30: "teacup", 48: "jelly", 42: "orb" };
    const OLD_HULLS = ["classic", "flat", "ringed", "pod"];
    const HULL_IDS = ["classic", "flat", "ringed", "pod", "bell", "stacked", "wedge", "teacup", "jelly", "orb"];
    const hullOf = (el) => HULLS[Number(el.querySelector("clipPath ellipse")?.getAttribute("rx"))];
    const trailRunning = () => document.getAnimations().filter((a) => a.playState === "running" && trailWorn().some((el) => trailBox(el).contains(a.effect?.target))).length;
    // Whether two saucers crowd: one covers the other by more than a tenth of the smaller of the
    // two. A pair that is crashing is left out.
    const covers = (a, b) => {
      if (a.crash && b.crash) return false;
      const w = Math.min(a.box.right, b.box.right) - Math.max(a.box.left, b.box.left);
      const h = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top);
      const small = Math.min(a.box.width * a.box.height, b.box.width * b.box.height);
      return w > 0 && h > 0 && (w * h) / small > 0.1;
    };
    const sample = (boxOf) => saucers().map((el) => ({ id: el.dataset.member, box: boxOf(el), crash: el.dataset.crash === "true" }));
    // The share of saucers another saucer crowds, sampled every 100 ms for `ms`.
    const crowding = async (ms, boxOf = art) => {
      let crowded = 0, seen = 0;
      for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
        const all = sample(boxOf);
        seen += all.length;
        crowded += all.filter((a) => all.some((b) => a !== b && covers(a, b))).length;
      }
      return seen ? ((100 * crowded) / seen).toFixed(1) : "none";
    };
    // The sky's own clock. The sky moves each frame by the time since the last, capped at 50 ms
    // (`step` in flight.ts), so below 20 frames a second it flies slower than the page's clock.
    // This counts the same frames the same way, so a wait in sky time gives the saucers the same
    // flight on a slow runner as on a fast one.
    const skyClock = () => {
      const start = performance.now();
      let sky = 0, frames = 0, last = start, on = true;
      const tick = (now) => {
        sky += Math.max(0, Math.min(now - last, 50));
        last = now;
        frames++;
        if (on) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
      return { sky: () => sky, real: () => performance.now() - start, fps: () => (1000 * frames) / Math.max(1, performance.now() - start), stop: () => (on = false) };
    };
    // A wait in sky time ends after `capMs` of real time at most, since a page that stops drawing
    // stops the sky's clock too. 60 s gives a settle its 10 s of sky time down to 3.3 frames a
    // second, a sixth of the sky's speed; a page slower than that ends the check in a minute.
    const SETTLE_SKY_MS = 10000, SETTLE_CAP_MS = 60000, CROWD_SKY_MS = 3000, CROWD_CAP_MS = 20000;
    const untilSky = async (clock, ok, skyMs, capMs) => {
      const sky0 = clock.sky(), real0 = clock.real();
      while (!ok() && clock.sky() - sky0 < skyMs && clock.real() - real0 < capMs) await sleep(100);
      return ok();
    };
    // The pairs that crowd over `skyMs` of the sky's time, sampled every 100 ms. A pair's run lasts
    // from the first crowded sample of an unbroken run to its last, in sky time, so one sample is
    // 0 s at any frame rate. A pair counts once a run reaches 0.2 s: a pair passing by brushes for
    // a moment, a pair parked on another crowds the whole time. The line gives the pairs that count,
    // the brushes, the longest run, and each pair with its longest run, in tenths cut down, so 1.96
    // reads 1.9 and 0.19 reads 0.1. `capped` means the real-time cap ended it short of `skyMs`.
    const COUNT_MS = 200;
    const crowdedPairs = async (clock, skyMs, capMs) => {
      const start = new Map(), best = new Map();
      let samples = 0;
      const sky0 = clock.sky(), real0 = clock.real();
      for (; clock.sky() - sky0 < skyMs && clock.real() - real0 < capMs; await sleep(100)) {
        samples++;
        const all = sample(art), now = new Set(), at = clock.sky();
        for (let i = 0; i < all.length; i++) for (let j = i + 1; j < all.length; j++) if (covers(all[i], all[j])) now.add(all[i].id + "+" + all[j].id);
        for (const k of [...start.keys()]) if (!now.has(k)) start.delete(k);
        for (const k of now) {
          if (!start.has(k)) start.set(k, at);
          best.set(k, Math.max(best.get(k) ?? 0, at - start.get(k)));
        }
      }
      const tenths = (ms) => (Math.floor(ms / 100) / 10).toFixed(1) + "s";
      const counted = [...best.values()].filter((ms) => ms >= COUNT_MS).length;
      const line = "pairs=" + counted + " brushes=" + (best.size - counted) + " longest=" + tenths(Math.max(0, ...best.values())) + " samples=" + samples +
        (best.size ? " crowding=" + [...best].map(([k, ms]) => k + "/" + tenths(ms)).join(",") : "");
      return { line, capped: clock.sky() - sky0 < skyMs };
    };
    // Where each calm saucer is, by member.
    const places = () => new Map(saucers().filter(calm).map((el) => {
      const b = art(el);
      return [el.dataset.member, `${Math.round(b.x)},${Math.round(b.y)},${Math.round(b.width)}x${Math.round(b.height)}`];
    }));

    // 1. Settings, Profile, the maker's Saucer tab. Each pick is a radio focused and checked, as an
    // arrow key does in a radio group (a script cannot send a trusted key). The app saves it at
    // once, keeps the focus on the pick and announces it in `avatar-said`.
    await click("settings-button");
    await click("settings-tab-profile");
    await wait("avatar-maker");
    await click("maker-tab-saucer");
    const picks = [];
    const pick = async (id, said) => {
      const r = await wait(id);
      const label = (r.getAttribute("aria-label") ?? "").replace(/, \d+ of \d+$/, "").replace(/, classic$/, "");
      // A pick that is already checked changes nothing and says nothing, and the alien a new install
      // starts from is random: go to another option first.
      if (r.checked) {
        const other = [...document.querySelectorAll(`input[name="${r.name}"]`)].find((x) => x !== r);
        other.click();
        await sleep(500);
      }
      r.focus();
      r.click();
      await sleep(250);
      for (let i = 0; i < 20 && q("avatar-said")?.textContent.trim() !== label; i++) await sleep(100);
      picks.push(document.activeElement === r && r.checked && q("avatar-said")?.textContent.trim() === label);
      return label;
    };
    const hullName = await pick("saucer-tile-hull-ringed");
    await pick("saucer-swatch-206"); // Hull's paint: the classic cherry
    await click("saucer-part-lights");
    const lightsName = await pick("saucer-swatch-205"); // Lights' color: the classic rainbow
    let s = await saved();
    for (let i = 0; i < 50 && s.saucer?.lights !== "rainbow"; i++) { await sleep(100); s = await saved(); }
    q("maker-tab-saucer").scrollIntoView({ block: "start" });
    const makerBytes = s.saucerLook ?? [];
    await report("MAKER saved=" + [s.saucer?.hull, s.saucer?.paint, s.saucer?.lights].join("/") + " bytes=" + makerBytes.join(",") +
      " focus=" + (picks.length === 3 && picks.every(Boolean)) + " said=" + [hullName, lightsName].join("+") +
      " preview=" + (q("avatar-preview")?.dataset.saucerLook === makerBytes.join(",")) +
      " randomize=" + (q("avatar-randomize")?.textContent.trim() === "Randomize saucer") + " errors=" + thrown());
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
    // Both the wait and the second are the sky's own time, so a slow runner gets the same flight.
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: "wave" }));
    await until(() => sky()?.dataset.pattern === "wave", 10000);
    const clock = skyClock();
    const trail = [];
    const settled = await untilSky(clock, () => {
      const now = clock.sky(), xs = saucers().map((el) => { const b = art(el); return b.left + b.width / 2; });
      trail.push({ now, xs });
      while (trail[0].now < now - 1000) trail.shift();
      const then = trail[0];
      return now - then.now >= 900 && then.xs.length === xs.length && xs.every((x, i) => Math.abs(x - then.xs[i]) <= 10);
    }, SETTLE_SKY_MS, SETTLE_CAP_MS);
    const waited = " sky=" + (clock.sky() / 1000).toFixed(1) + "s real=" + (clock.real() / 1000).toFixed(1) + "s fps=" + clock.fps().toFixed(1), settleCapped = !settled && clock.sky() < SETTLE_SKY_MS;
    // Who still moved sideways in the last second, so an unsettled wave names the saucers that kept drifting.
    const drifting = settled ? "" : " drifting=" + saucers().map((el, i) => (trail[0].xs[i] !== undefined && Math.abs(art(el).left + art(el).width / 2 - trail[0].xs[i]) > 10 ? `m${el.dataset.member}/${el.dataset.move || "-"}/${el.dataset.react || "-"}` : null)).filter(Boolean).join(",");
    const pairs = await crowdedPairs(clock, CROWD_SKY_MS, CROWD_CAP_MS);
    clock.stop();
    await report("CROWD saucers=" + saucers().length + " pattern=" + sky()?.dataset.pattern + " settled=" + settled + waited + (settleCapped || pairs.capped ? " capped=true" : "") + " " + pairs.line + drifting);
    await sleep(300); // verify.sh screenshots t-swarm

    // The room holds every look as it was sent, and draws it. `current_room` carries each member's
    // 13 saucer look bytes and its nearest #153 saucer.
    const room = await members();
    const of = (name) => room.find((m) => m.name === name);
    const bytesOf = (m) => (m?.saucerLook ?? []).join(",");
    const guests = Object.entries(LOOKS);
    const exact = guests.filter(([n, g]) => bytesOf(of(n)) === g.look.join(",")).length;
    const nearest = guests.filter(([n, g]) => {
      const sc = of(n)?.saucer;
      return [sc?.hull, sc?.paint, sc?.lights, sc?.dome, sc?.trim].join(",") === g.saucer;
    }).length;
    const adaBytes = (await saved()).saucerLook ?? [];
    const oldLook = of("old")?.saucerLook ?? [];
    // old sends no saucer look: the room flies the saucer its alien draws, which wears nothing new.
    const oldPlain = oldLook.length === 13 && [1, 2, 3, 4].every((i) => oldLook[i] === 0) && [10, 11, 12].every((i) => oldLook[i] === 200);
    await report("LOOKS members=" + room.length + " guests=" + guests.length + " exact=" + exact + " nearest=" + nearest +
      " ada=" + (bytesOf(of("ada")) === adaBytes.join(",") && adaBytes.length === 13) + " old=" + oldPlain +
      " distinct=" + new Set(room.map(bytesOf)).size + " errors=" + thrown());
    // Every saucer draws the hull its member's look names, and a trail exactly where its look has one.
    const drawn = saucers().map((el) => {
      const m = room.find((x) => String(x.idx) === el.dataset.member);
      return { hull: hullOf(el), want: HULL_IDS[m?.saucerLook?.[0]], trail: trailBox(el)?.childElementCount > 0, wants: (m?.saucerLook?.[4] ?? 0) > 0 };
    });
    await report("DRAWN saucers=" + drawn.length + " hulls=" + drawn.filter((d) => d.hull === d.want).length + " distinct=" + new Set(drawn.map((d) => d.hull)).size +
      " trails=" + drawn.filter((d) => d.trail === d.wants).length + " worn=" + drawn.filter((d) => d.trail).length + " errors=" + thrown());
    // A trail leaves the art box and is not crowding: the art is the 120 x 100 box and the trail
    // lies outside it. `withTrails` says what counting the trail as part of a saucer would cost.
    const worn = trailWorn();
    const px = (el) => { const c = getComputedStyle(el.querySelector("svg")); return Math.round(parseFloat(c.width)) + "x" + Math.round(parseFloat(c.height)); };
    await report("TRAILS worn=" + worn.length + " svgIsArt=" + saucers().every((el) => el.querySelector("svg") === el.querySelector("svg.ship")) +
      " size=" + [...new Set(saucers().map(px))].join("|") +
      " outside=" + (await trailsOutside(worn)) +
      " crowded=" + (await crowding(2000)) + "% withTrails=" + (await crowding(2000, withTrail)) + "% running=" + trailRunning() + " errors=" + thrown());
    // The room with its 16 saucers and name tags in the wave.
    const tags = saucers().map((el) => el.querySelector(".nm")?.textContent ?? "");
    await report("ROOM16 saucers=" + saucers().length + " tags=" + new Set(tags.filter(Boolean)).size + " pattern=" + sky()?.dataset.pattern);
    await sleep(2500); // verify.sh screenshots t-room-16

    // dj is on stage and wears a mark, in the jelly saucer with the cage dome, a pattern, a decal and a trail: the
    // mark draws on its rider, inside the saucer's dome. `box` is the saucer, its trail and its name tag, for the close-up.
    const djEl = saucerOf(await idxOf("dj"));
    const markEl = djEl?.querySelector('[data-testid="stage-mark"]');
    const artBox = djEl && art(djEl), markBox = (markEl?.querySelector(".alien") ?? markEl)?.getBoundingClientRect();
    const parts = [artBox, markBox, djEl?.querySelector(".tag")?.getBoundingClientRect(), djEl && trailBox(djEl)?.getBoundingClientRect()].filter(Boolean);
    const lo = (k) => Math.min(...parts.map((r) => r[k])), hi = (k) => Math.max(...parts.map((r) => r[k]));
    const x0 = Math.max(0, Math.floor(lo("left") - 30)), y0 = Math.max(0, Math.floor(lo("top") - 30));
    const x1 = Math.min(innerWidth, Math.ceil(hi("right") + 30)), y1 = Math.min(innerHeight, Math.ceil(hi("bottom") + 30));
    const off = artBox && markBox ? [(markBox.left + markBox.width / 2 - artBox.left - artBox.width / 2) / artBox.width, (markBox.top + markBox.height / 2 - artBox.top) / artBox.height] : [NaN, NaN];
    await report("MARKED member=dj mark=" + markEl?.dataset.mark + " seen=" + !!markEl + " hull=" + (djEl && hullOf(djEl)) + " trail=" + (djEl ? trailBox(djEl)?.childElementCount > 0 : false) +
      " dx=" + off[0].toFixed(2) + " dy=" + off[1].toFixed(2) +
      " errors=" + thrown() + " box=" + [x0, y0, x1 - x0, y1 - y0].join(","));
    await sleep(2500); // verify.sh screenshots t-marked

    // A build before the saucer look draws every saucer from bytes 1 to 5: no trail, and one of
    // #153's four hulls, the one its member's nearest saucer names.
    window.dispatchEvent(new CustomEvent("mosh-e2e:old-saucers", { detail: true }));
    await until(() => trailWorn().length === 0, 5000);
    await sleep(800);
    const older = saucers().map((el) => ({ hull: hullOf(el), want: room.find((x) => String(x.idx) === el.dataset.member)?.saucer?.hull }));
    await report("OLDVIEW saucers=" + older.length + " trails=" + trailWorn().length + " hulls=" + older.filter((d) => d.hull === d.want).length +
      " four=" + older.every((d) => OLD_HULLS.includes(d.hull)) + " errors=" + thrown());
    await sleep(2500); // verify.sh screenshots t-old-view
    window.dispatchEvent(new CustomEvent("mosh-e2e:old-saucers", { detail: false }));
    await until(() => trailWorn().length === worn.length, 5000);
    await sleep(500);
    await report("OLDVIEW_OFF trails=" + trailWorn().length + " hulls=" + saucers().filter((el, i) => hullOf(el) === drawn[i].hull).length + " errors=" + thrown());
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
    const dj = await idxOf("dj");
    // Still in the pit: its rushes keep a saucer banking, and a calm pattern can fly level for 10 s.
    await pin(dj, "flight", (el) => tiltOf(el) >= 6 && calm(el));
    window.dispatchEvent(new CustomEvent("mosh-e2e:swarm", { detail: null }));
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
      " steady=" + steady.length + " held=" + held + " running=" + running + " trails=" + trailWorn().length + " trailRunning=" + trailRunning() + " crowded=" + (await crowding(500)) + "% errors=" + thrown() + shifted);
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

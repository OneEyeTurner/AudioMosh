// R: a Multi stage. The app hosts "ada" and records what it hears, then picks Multi from the mode chip.
// Two `mosh join` peers, bo sharing 440 Hz and cy sharing 660 Hz, join after that, and each share
// takes a free seat on its own. The app, as host, drags bo's seat level to 25%, then drags Your level
// to 50%, as a person does: input events a drag sends, then the change when the slider is let go.
// bo, a guest, then sets cy's seat level to 40% from its own keys, and the app shows it.
// Then the host takes cy off the stage and cy's tile shrinks out. dee joins with a queue of a 150 Hz
// song, which takes a seat, and the app joins with its own queue of a 3 kHz song: three seats, each
// with its own bars, and a heart on each seat with a song. The app hearts dee's song and opens
// Everyone here, where each member on stage wears the eq badge. eve joins with 1400 Hz for a full
// stage. With one seat and with four, verify.sh reads the app's CPU while the bars move, then under
// reduced motion, when the page asks for no levels.
// verify.sh shots the window after each line it names, starts a peer after TICKET, BO_SEAT, LEFT
// and BADGES, and sends bo the command on the BO line. Every step reports the time its drag began
// in epoch ms, which `multi.py` reads from STEPS to cut the recordings. The TICKET line carries the
// room secret. verify.sh strips it from stdout before anything is stored.
const MODE_SHOT_MS = 2500;
const STEP_SHOT_MS = 5500;
const CPU_HOLD_MS = __CPU_WINDOW_S__ * 1000 + 800;
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await clickIn("mode-chip", "mode-multi");
    await wait("stage-chip");
    const text = (id) => q(id)?.textContent.trim().replace(/\s+/g, " ") ?? "none";
    const tiles = () => [...document.querySelectorAll("[data-seat]")];
    await report("MODE mode=" + (q("room-mode")?.dataset.mode ?? "none") + " chip=" + text("stage-chip") +
      " empty=" + text("stage-empty") + " seats=" + tiles().length);
    await sleep(MODE_SHOT_MS);
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const seen = () => "chip=" + text("stage-chip") + " seats=" + tiles().length + " layout=" + (q("stage-seats")?.dataset.layout ?? "none") + " free=" + text("stage-free");
    for (let i = 0; i < 600 && tiles().length < 1; i++) await sleep(100);
    const bo = tiles()[0].dataset.testid.replace("seat-", "");
    const root = document.documentElement;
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
    const withoutInvisibles = (s) => s.replace(/[\u2066-\u2069\u00a0]/g, "");
    const said = () => withoutInvisibles(q("stage-said")?.textContent ?? "");
    const eqs = () => tiles().map((t) => q("seat-eq-" + t.dataset.testid.replace("seat-", "")));
    const on = () => eqs().map((e) => (e ? e.classList.contains("on") : "none")).join(",");
    const cpu = async (name) => {
      for (let i = 0; i < 100 && !eqs().every((e) => e?.classList.contains("on")); i++) await sleep(100);
      await sleep(2000);
      await report(name + " seats=" + tiles().length + " on=" + on());
      await sleep(CPU_HOLD_MS);
      const was = await setMotion("reduce");
      await sleep(1500);
      await report(name + "_STILL seats=" + tiles().length + " motion=" + root.dataset.motion);
      await sleep(CPU_HOLD_MS);
      await setMotion(was || "system");
    };
    await cpu("CPU_ONE");
    await report("BO_SEAT " + seen() + " owner=" + text("stage-owner"));
    for (let i = 0; i < 600 && tiles().length < 2; i++) await sleep(100);
    const cy = tiles()[1].dataset.testid.replace("seat-", "");
    await sleep(3500);
    const seated = Date.now();
    const fits = () => {
      const bottom = (id) => Math.round(q(id).getBoundingClientRect().bottom);
      const last = Math.max(...tiles().map((t) => Math.round(t.getBoundingClientRect().bottom)));
      const free = bottom("stage-free");
      const statusBarTop = Math.round(q("connection-state").getBoundingClientRect().top);
      return "compact=" + tiles().every((t) => t.classList.contains("compact")) + " seatsEnd=" + last + " freeEnd=" + free +
        " edge=" + statusBarTop + " whole=" + (free <= statusBarTop && last <= free);
    };
    const levels = () => tiles().map((t) => text("seat-level-" + t.dataset.testid.replace("seat-", "") + "-pct")).join(",");
    await report("SEATS " + seen() + " owners=" + text("stage-owner-" + bo) + "," + text("stage-owner-" + cy) +
      " levels=" + levels() + " yours=" + text("your-level-slider-pct") + " " + fits() + " sets=" + (q("seat-set-by-" + bo) ? "shown" : "none"));
    await sleep(STEP_SHOT_MS);

    const drag = async (id, from, to) => {
      const e = q(id);
      e.focus();
      const began = Date.now();
      const n = 6;
      for (let i = 1; i <= n; i++) {
        e.value = String(Math.round(from + ((to - from) * i) / n));
        e.dispatchEvent(new Event("input", { bubbles: true }));
        await sleep(80);
      }
      e.dispatchEvent(new Event("change", { bubbles: true }));
      return began;
    };
    const room = async () => (await invoke("current_room")).room;
    const level = await drag("seat-level-" + bo, 100, 25);
    let seats = [];
    for (let i = 0; i < 50; i++) { seats = (await room()).seats; if (seats[0]?.level === 25) break; await sleep(100); }
    await sleep(500);
    const levelsSet = () => seats.map((s) => `${s.key.member}:${s.level}:${s.setBy}`).join(",");
    await report("LEVEL seats=" + levelsSet() +
      " by=" + text("seat-set-by-" + bo) + " pct=" + text("seat-level-" + bo + "-pct") + " cy=" + text("seat-level-" + cy + "-pct"));
    await sleep(STEP_SHOT_MS);

    const yours = await drag("your-level-slider", 100, 50);
    let saved = 0;
    for (let i = 0; i < 50 && saved !== 50; i++) { saved = (await invoke("get_settings")).settings.stageLevel; await sleep(100); }
    await sleep(500);
    seats = (await room()).seats;
    await report("YOURS saved=" + saved + " shows=" + text("your-level-slider-pct") + " seats=" + seats.map((s) => s.level).join(",") +
      " by=" + text("seat-set-by-" + bo));
    await sleep(STEP_SHOT_MS);
    const end = Date.now();
    await report("STEPS seated=" + seated + " level=" + level + " yours=" + yours + " end=" + end);
    await sleep(1000);

    await report("BO seat-level " + cy.replace(":", " ") + " 40");
    for (let i = 0; i < 100; i++) { seats = (await room()).seats; if (seats[1]?.level === 40) break; await sleep(100); }
    await sleep(500);
    await report("GUEST_LEVEL seats=" + levelsSet() + " by=" + text("seat-set-by-" + cy) + " pct=" + text("seat-level-" + cy + "-pct"));
    await sleep(MODE_SHOT_MS);

    await report("LEAVE_START");
    await sleep(1500);
    const cyTile = q("seat-" + cy);
    const scaleOf = (t) => (t === "none" ? 1 : Number(t.match(/^matrix\(([^,]+)/)?.[1] ?? NaN));
    const frames = [];
    const t0 = performance.now();
    q("seat-leave-" + cy).click();
    while (cyTile.isConnected && performance.now() - t0 < 3000) {
      const cs = getComputedStyle(cyTile);
      frames.push([Math.round(performance.now() - t0), Number(cs.opacity), scaleOf(cs.transform)]);
      await new Promise(requestAnimationFrame);
    }
    const moving = frames.filter(([, o]) => o < 0.99);
    const outro = moving.length ? moving[moving.length - 1][0] - moving[0][0] : 0;
    await report("LEFT gone=" + !cyTile.isConnected + " seats=" + tiles().length + " shrank=" + (moving.some(([, o, k]) => o < 0.6 && k < 0.98)) +
      " outro=" + (outro >= 100 && outro <= 400) + " said=" + said() + " frames=" + frames.map((f) => f[0] + ":" + f[1].toFixed(2) + ":" + f[2].toFixed(3)).join(","));

    for (let i = 0; i < 300 && tiles().length < 2; i++) await sleep(100);
    const dee = tiles()[1].dataset.testid.replace("seat-", "");
    await invoke("enqueue_files", { paths: ["__HIGH__"] });
    await click("stage-join");
    for (let i = 0; i < 100 && tiles().length < 3; i++) await sleep(100);
    const ada = tiles()[2].dataset.testid.replace("seat-", "");
    await click("stage-favorite-" + dee);
    for (let i = 0; i < 50 && q("stage-favorite-" + dee)?.getAttribute("aria-pressed") !== "true"; i++) await sleep(100);
    for (let i = 0; i < 100 && !eqs().every((e) => e?.classList.contains("on")); i++) await sleep(100);
    await sleep(1500);
    const loudestBands = () => tiles().map((t) => {
      const id = t.dataset.testid.replace("seat-", "");
      const h = [...(q("seat-eq-" + id)?.children ?? [])].map((c) => Number(c.style.transform.match(/scaleY\(([^)]+)\)/)?.[1] ?? 0));
      return id + ":" + h.indexOf(Math.max(...h)) + ":" + Math.max(...h).toFixed(2);
    }).join(",");
    const hearts = () => tiles().map((t) => {
      const id = t.dataset.testid.replace("seat-", "");
      const h = q("stage-favorite-" + id);
      return id + ":" + (h ? h.getAttribute("aria-pressed") + ":" + h.getAttribute("aria-label") : "none");
    }).join(",");
    await report("THREE " + seen() + " owners=" + [bo, dee, ada].map((id) => text("stage-owner-" + id)).join(",") + " on=" + on() + " bars=" + loudestBands() + " hearts=" + hearts() + " said=" + said());
    await sleep(STEP_SHOT_MS);

    await openIn("crew-button", "member-0");
    await sleep(500);
    const badges = [...document.querySelectorAll("[data-testid^='on-stage-']")];
    await report("BADGES on=" + badges.map((b) => b.dataset.testid.replace("on-stage-", "")).join(",") + " read=" + (badges[0]?.getAttribute("aria-label") ?? "none") +
      " members=" + (await room()).members.map((m) => m.idx + ":" + m.name).join(","));
    await sleep(STEP_SHOT_MS - 2500);
    await closeIn("crew-button");

    for (let i = 0; i < 300 && tiles().length < 4; i++) await sleep(100);
    await cpu("CPU_FOUR");
    await report("FOUR " + seen() + " bars=" + loudestBands());
    await sleep(1000);
    // The wave look on four seats: each seat's wave draws with a gradient of its own.
    for (let i = 0; i < 14 && tiles()[0]?.querySelector("[data-look]")?.dataset.look !== "wave"; i++) { await click("stage-bars-style"); await sleep(400); }
    await sleep(800);
    const waves = tiles().map((t) => [t.querySelector("linearGradient")?.id, getComputedStyle(t.querySelector("[data-testid^='seat-wave-']") ?? t).stroke]);
    const ids = [...document.querySelectorAll("[id]")].map((e) => e.id);
    await report("WAVE look=" + tiles().map((t) => t.querySelector("[data-look]")?.dataset.look).join(",") +
      " own=" + waves.every(([id, stroke]) => !!id && stroke === `url("#${id}")`) + " dupIds=" + ids.filter((x, i) => ids.indexOf(x) !== i).join(","));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

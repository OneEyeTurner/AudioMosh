// R: a Multi stage. The app hosts "ada" and records what it hears, then picks Multi from the mode chip.
// Two `mosh join` peers, bo sharing 440 Hz and cy sharing 660 Hz, join after that, and each share
// takes a free seat on its own. The app, as host, drags bo's seat level to 25%, then drags Your level
// to 50%, as a person does: input events a drag sends, then the change when the slider is let go.
// verify.sh shots the window after each line it names and starts a peer after TICKET and BO_SEAT.
// Every step reports the time its drag began in epoch ms, which `multi.py` reads from STEPS to cut the recordings.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
const MODE_SHOT_MS = 2500;
const STEP_SHOT_MS = 5500;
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
    await report("LEVEL seats=" + seats.map((s) => `${s.key.member}:${s.level}:${s.setBy}:${s.canLevel}`).join(",") +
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
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

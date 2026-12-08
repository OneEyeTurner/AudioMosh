// The app joins a `mosh host --mode queue --queue <beat>` room and samples its stage bars while the
// beat plays. MOSH_E2E_OUTPUT records what the app hears, which beat.py compares the bars against.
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
    await type("ticket-input", "__TICKET__");
    await click("join-button");
    await wait("member-0", 30000);
    await report("JOINED");
    const eq = await wait("stage-eq", 30000);
    const live = () => q("stage-card")?.dataset.state === "playing" && eq.classList.contains("on");
    for (let i = 0; i < 300 && !live(); i++) await sleep(100);
    await report("PLAYING state=" + q("stage-card")?.dataset.state + " on=" + eq.classList.contains("on"));
    // verify.sh records the stage card alone from here and screenshots the room.
    const card = q("stage-card").getBoundingClientRect();
    await report("CARD card=" + [card.x, card.y, card.width, card.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    await sleep(1500);
    // Each bar's height as the screen shows it, mid transition included.
    const height = (bar) => {
      const m = /matrix\(([^)]+)\)/.exec(getComputedStyle(bar).transform);
      return m ? Number(m[1].split(",")[3]) : 1;
    };
    const samples = [];
    const t0 = performance.now();
    for (let t = 0; t < 10000; t = performance.now() - t0) {
      samples.push(Math.round(t) + ":" + [...eq.children].map((b) => height(b).toFixed(3)).join(","));
      await sleep(15);
    }
    for (let i = 0; i < samples.length; i += 25) await report("BEATS " + samples.slice(i, i + 25).join(";"));
    await report("SAMPLED n=" + samples.length + " animated=" + [...eq.children].some((b) => getComputedStyle(b).animationName !== "none"));
    await click("leave-button");
    await wait("name-input");
    await report("LEFT");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

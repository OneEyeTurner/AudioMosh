// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    const room = async () => (await invoke("current_room")).room;
    const stageOf = async () => {
      const r = await room();
      return r.stage ? r.stage.member + ":" + r.stage.source : "none";
    };
    const tallyOf = (r, member, source) => r.members.filter((m) => m.vote?.member === member && m.vote?.source === source).length;
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "523");
    await click("share-submit");
    for (let i = 0; i < 100 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    await clickIn("mode-chip", "mode-elected");
    for (let i = 0; i < 50 && (await room()).mode.kind !== "elected"; i++) await sleep(100);
    await report("ELECTED mode=" + (await room()).mode.kind + " stage=" + (await stageOf()) + " rule=" + q("room-mode")?.dataset.mode);
    await click("vote-0-0");
    for (let i = 0; i < 50 && tallyOf(await room(), 0, 0) !== 1; i++) await sleep(100);
    const t0 = performance.now();
    const timeline = [];
    // An abort signal, not a `let` flag: WebKitGTK 2.52's DFG JIT kept reading the flag as true
    // after it was cleared, so the sampler never stopped and TIMELINE never came.
    const sampling = new AbortController();
    const sampler = (async () => {
      let last = null;
      while (!sampling.signal.aborted) {
        const s = await stageOf();
        if (s !== last) { timeline.push([Math.round(performance.now() - t0), s]); last = s; }
        await sleep(50);
      }
    })();
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    let r = await room();
    for (let i = 0; i < 600 && !(tallyOf(r, 1, 255) === 1 && tallyOf(r, 0, 0) === 1 && r.members.length === 2); i++) { await sleep(100); r = await room(); }
    const vote = await wait("vote-1-255", 10000);
    await sleep(500);
    await report("TIE stage=" + (await stageOf()) + " queue=" + tallyOf(r, 1, 255) + " share=" + tallyOf(r, 0, 0) +
      " label=" + vote.getAttribute("aria-label") + " pressed=" + vote.getAttribute("aria-pressed") +
      " tally=" + q("tally-1-255")?.textContent.trim() + " rows=" + [...document.querySelectorAll('[data-testid^="source-"]')].filter((e) => /^source-\d+-\d+$/.test(e.dataset.testid)).length);
    await report("RUNNER_UP next=" + !!q("source-1-255")?.classList.contains("next") + " hint=" + (q("one-more-1-255")?.textContent.trim() ?? "none") +
      " voters=" + q("voters-1-255")?.getAttribute("aria-label") + " share=" + (q("source-0-0")?.querySelector(".share i")?.style.width || "none"));
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await holdForShot();
    const seen = { sharePlus: "", queuePlus: "", drop: false, flash: false, ghost: false, landed: false };
    const watch = new MutationObserver(() => {
      seen.sharePlus ||= document.querySelector('[data-testid="source-0-0"] .plus1')?.textContent.trim() ?? "";
      seen.queuePlus ||= document.querySelector('[data-testid="source-1-255"] .plus1')?.textContent.trim() ?? "";
      seen.drop ||= !!document.querySelector('[data-testid="source-1-255"] .voter.fresh');
      seen.flash ||= !!q("source-1-255")?.classList.contains("won");
      seen.ghost ||= !!q("win-ghost");
      seen.landed ||= !!q("stage-card")?.classList.contains("landed");
    });
    watch.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["class"] });
    await report("ARMED");
    for (let i = 0; i < 600 && !(tallyOf(r, 0, 0) === 2 && r.members.length === 3); i++) { await sleep(100); r = await room(); }
    await sleep(1500);
    vote.click();
    for (let i = 0; i < 300 && (await stageOf()) !== "1:255"; i++) await sleep(100);
    for (let i = 0; i < 50 && q("stage-card")?.dataset.state !== "playing"; i++) await sleep(100);
    r = await room();
    await report("WON stage=" + (await stageOf()) + " state=" + q("stage-card")?.dataset.state + " queue=" + tallyOf(r, 1, 255) +
      " pressed=" + q("vote-1-255")?.getAttribute("aria-pressed") + " tally=" + q("tally-1-255")?.textContent.trim());
    watch.disconnect();
    await report("WIN share_plus=" + (seen.sharePlus || "none") + " queue_plus=" + (seen.queuePlus || "none") + " drop=" + seen.drop + " flash=" + seen.flash + " ghost=" + seen.ghost +
      " landed=" + seen.landed + " voters=" + q("voters-1-255")?.getAttribute("aria-label") + " said=" + q("win-said")?.textContent.trim());
    await holdForShot();
    for (let i = 0; i < 300 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    for (let i = 0; i < 30 && q("source-1-255"); i++) await sleep(100);
    r = await room();
    const mine = r.members.find((m) => m.idx === r.me)?.vote;
    await report("FELL stage=" + (await stageOf()) + " myvote=" + (mine ? mine.member + ":" + mine.source : "none") +
      " queued=" + r.queue.length + " row=" + !!q("source-1-255") + " share=" + q("tally-0-0")?.textContent.trim());
    await holdForShot();
    sampling.abort();
    await sampler;
    timeline.push([Math.round(performance.now() - t0), "end"]);
    await report("TIMELINE " + JSON.stringify(timeline));
    for (let i = 0; i < 300 && (await room()).members.some((m) => m.idx === 1); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

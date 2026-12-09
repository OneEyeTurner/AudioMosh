// L: a queue wins the vote in Elected mode, then falls to the next vote. The app (ada) hosts,
// shares a 523 Hz tone, which takes the empty stage, and switches to Elected mode. A `mosh join`
// guest queues two short tones, shares a 392 Hz tone and votes for its own queue. A second peer,
// bo, shares a 330 Hz tone and votes for ada's share, so the share keeps the stage on a tie. The
// app's vote then makes the guest's queue the most voted: it takes the stage, and the guest's
// engine plays it. When its last track ends, the stage falls to ada's share, and ada's vote for the
// empty queue stays. The app samples the stage for the timeline chart, as H does.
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
    // The share holds the stage before the mode changes and before the guest can join.
    for (let i = 0; i < 100 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    await clickIn("mode-chip", "mode-elected");
    for (let i = 0; i < 50 && (await room()).mode.kind !== "elected"; i++) await sleep(100);
    await report("ELECTED mode=" + (await room()).mode.kind + " stage=" + (await stageOf()) + " rule=" + q("room-mode")?.dataset.mode);
    // Who holds the stage, each change with its time in ms, from the share on.
    const t0 = performance.now();
    const timeline = [];
    let sampling = true;
    const sampler = (async () => {
      let last = null;
      while (sampling) {
        const s = await stageOf();
        if (s !== last) { timeline.push([Math.round(performance.now() - t0), s]); last = s; }
        await sleep(50);
      }
    })();
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    // The guest (member 1) votes for its own queue and bo (member 2) for ada's share: a tie, which
    // the share on stage keeps.
    let r = await room();
    for (let i = 0; i < 600 && !(tallyOf(r, 1, 255) === 1 && tallyOf(r, 0, 0) === 1 && r.members.length === 3); i++) { await sleep(100); r = await room(); }
    const vote = await wait("vote-1-255", 10000);
    await sleep(500);
    await report("TIE stage=" + (await stageOf()) + " queue=" + tallyOf(r, 1, 255) + " share=" + tallyOf(r, 0, 0) +
      " label=" + vote.getAttribute("aria-label") + " pressed=" + vote.getAttribute("aria-pressed") +
      " tally=" + q("tally-1-255")?.textContent.trim() + " rows=" + [...document.querySelectorAll('[data-testid^="source-"]')].filter((e) => /^source-\d+-\d+$/.test(e.dataset.testid)).length);
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots l-tie
    vote.click();
    for (let i = 0; i < 300 && (await stageOf()) !== "1:255"; i++) await sleep(100);
    // The app records the stage, so its card plays once the guest's first packets arrive.
    for (let i = 0; i < 50 && q("stage-card")?.dataset.state !== "playing"; i++) await sleep(100);
    r = await room();
    await report("WON stage=" + (await stageOf()) + " state=" + q("stage-card")?.dataset.state + " queue=" + tallyOf(r, 1, 255) +
      " pressed=" + q("vote-1-255")?.getAttribute("aria-pressed") + " tally=" + q("tally-1-255")?.textContent.trim());
    await sleep(2500); // verify.sh screenshots l-won
    for (let i = 0; i < 300 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    for (let i = 0; i < 30 && q("source-1-255"); i++) await sleep(100);
    r = await room();
    const mine = r.members.find((m) => m.idx === r.me)?.vote;
    await report("FELL stage=" + (await stageOf()) + " myvote=" + (mine ? mine.member + ":" + mine.source : "none") +
      " queued=" + r.queue.length + " row=" + !!q("source-1-255") + " share=" + q("tally-0-0")?.textContent.trim());
    await sleep(2500); // verify.sh screenshots l-fell
    sampling = false;
    await sampler;
    timeline.push([Math.round(performance.now() - t0), "end"]);
    await report("TIMELINE " + JSON.stringify(timeline));
    // stay until the guest's recording ends, so the app is still sending while it records
    for (let i = 0; i < 300 && (await room()).members.some((m) => m.idx === 1); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

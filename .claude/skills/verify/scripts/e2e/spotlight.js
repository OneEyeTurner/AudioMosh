// H: Open mode's personal queue. The app hosts and shares a 523 Hz tone, which takes the empty
// stage, and only then makes the invite. A `mosh join` peer queues two short tones, and the app
// puts the peer's queue on stage from its row, so the peer's engine starts it. Both play, the
// stage is left free for anyone, the spotlight toast shows here, and its button takes the stage
// with the tone. The app samples the stage for the timeline chart.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "523");
    await click("share-submit");
    await openIn("audio-toggle", "my-share-0", 10000);
    const stageOf = async () => {
      const r = (await invoke("current_room")).room;
      return r.stage ? r.stage.member + ":" + r.stage.source : "none";
    };
    // The share holds the stage before the guest can join, so the timeline starts with it.
    for (let i = 0; i < 100 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    // Who holds the stage, each change with its time in ms, from the share on.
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
    await openIn("crew-button", "member-1", 60000);
    await report("GUEST_JOINED stage=" + (await stageOf()));
    // The guest's queue row, with its stage button, shows once its tracks are in the queue.
    const pick = await wait("stage-1-255", 30000);
    await report("PICK label=" + pick.getAttribute("aria-label") + " disabled=" + pick.disabled);
    await sleep(2500); // verify.sh screenshots h-pick
    pick.click();
    for (let i = 0; i < 300 && (await stageOf()) !== "1:255"; i++) await sleep(100);
    const card = () => q("source-1-255");
    for (let i = 0; i < 50 && !card()?.classList.contains("stage"); i++) await sleep(100);
    // The app records the stage, so its card plays once the guest's first packets arrive.
    for (let i = 0; i < 30 && q("stage-card")?.dataset.state !== "playing"; i++) await sleep(100);
    // The app's queue drops down from its bar: open it for the count and the note, then shut it.
    await openIn("queue-toggle", "queue-panel");
    await report("TURN stage=" + (await stageOf()) + " state=" + q("stage-card")?.dataset.state + " card=" + q("source-next-1-255")?.textContent.trim() +
      " on=" + !!card()?.classList.contains("stage") + " panel=" + document.querySelectorAll('[data-testid^="queue-entry-"]').length + " note=" + q("queue-note")?.textContent.trim());
    await closeIn("queue-toggle");
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots h-turn
    const SPOT = '[data-testid="toast"][data-kind="spotlight"]';
    let toast = null;
    for (let i = 0; i < 300 && !(toast = document.querySelector(SPOT)); i++) await sleep(100);
    if (!toast) throw new Error("timeout waiting for the spotlight toast");
    // The shot waits for the toast's fade-in to end.
    await Promise.all(toast.getAnimations().map((a) => a.finished));
    const button = toast.querySelector('[data-testid="toast-action"]');
    const count = () => document.querySelectorAll(SPOT).length;
    await report("SPOTLIGHT stage=" + (await stageOf()) + " role=" + toast.getAttribute("role") +
      " text=" + toast.querySelector(".text").textContent.trim() + " button=" + button.getAttribute("aria-label") +
      " focus=" + toast.contains(document.activeElement) + " count=" + count());
    await sleep(2500); // verify.sh screenshots h-spotlight
    // Still free, and still one toast: a share that was already live does not take the stage.
    await report("STILL_FREE stage=" + (await stageOf()) + " count=" + count());
    // As a keyboard user presses it: the toast closes, and the focus moves to the stage heading.
    button.focus();
    button.click();
    for (let i = 0; i < 100 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    await report("CLAIMED stage=" + (await stageOf()) + " toast=" + count() + " focus=" + document.activeElement?.id);
    // The timeline ends with the claim, so it is out before the guest leaves.
    sampling.abort();
    await sampler;
    timeline.push([Math.round(performance.now() - t0), "end"]);
    await report("TIMELINE " + JSON.stringify(timeline));
    await sleep(2500); // verify.sh screenshots h-claimed
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 300 && crewCount() > 1; i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

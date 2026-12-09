// M: round robin turns follow the song. The app (ada) hosts and queues a 10 s track and short ones.
// bo and cy join with queues, and the app picks Round robin from the mode chip: In turn, one song
// each. While ada's long song plays, the app builds a custom sequence in the sequencer, "A A BBB C":
// it adds ada's block from the tray, moves it with the keyboard (Space, an arrow, Space), raises bo's
// block with + and saves. The saved sequence waits for the next round. In round 2 the songs end on
// their own and take their check; the app presses Skip on ada's second song, and Pass on bo's
// second, which takes the rest of bo's block. dee joins mid-round and gets a block at the end of
// the round, then leaves before it plays: the block goes grey and takes the eject mark.
// verify.sh replaces __LONG__ with the 10 s track and __SHORT__ with a 3 s one; it starts bo and cy
// after the TICKET, and dee after PASSED.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  const t0 = Date.now();
  async function until(fn, ms, what) {
    const end = Date.now() + ms;
    for (let v; Date.now() < end; await sleep(100)) if ((v = await fn())) return v;
    throw new Error("timeout waiting for " + what);
  }
  const room = async () => (await invoke("current_room")).room;
  const norm = (s) => (s ?? "").replace(/\s+/g, " ").trim();
  // The bar's slots, one word each: "ada:ended ada:skipped bo:passed gone:left cy:now dee:plan".
  const WORD = {
    "song ended": "ended", "song skipped": "skipped", "member skipped": "absent", "paused for 30 seconds": "paused",
    "cut when time was up": "cut", "cut at the long-song limit": "limit", passed: "passed", "share stopped": "stopped",
    "connection dropped": "dropped", "left the room": "left", "on stage now": "now", "still to come": "plan",
  };
  const barSlots = () =>
    [...document.querySelectorAll('[data-testid="round-bar"] li')].map((li) => {
      const m = /^Slot (\d+) of (\d+), (.+), ([^,]+)\.$/.exec(li.getAttribute("aria-label") ?? "");
      return m ? `${m[3] === "a member who left" ? "gone" : m[3]}:${WORD[m[4]] ?? m[4]}` : "?";
    });
  const bar = () => barSlots().join(" ");
  const roundOf = () => /^Round (\d+),/.exec(q("round-bar")?.getAttribute("aria-label") ?? "")?.[1] ?? "";
  const stageOf = async () => {
    const r = await room();
    return r.stage ? r.stage.member + ":" + r.stage.source : "none";
  };
  const turnsOf = () => ["0", "1", "2", "3"].map((m) => m + "=" + (norm(q(`turns-${m}-255`)?.textContent) || "-")).join(" ");
  const status = () => norm(q("rr-status")?.querySelector(".sr-only")?.textContent);
  const chip = () => norm(q("mode-chip")?.textContent).replace(/^Room mode: ?/, "");
  const toReady = () => q("ready-list")?.scrollIntoView({ block: "start" });
  const key = (id, k) => q(id).dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  const slotAt = (i) => barSlots()[i - 1];
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    // ada's alien stays quiet, so no bubble covers a row in the shots.
    await click("settings-button");
    await click("settings-tab-profile");
    (await wait("settings-chatter-off")).click();
    await sleep(300);
    await click("settings-close");
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const bad = await invoke("enqueue_files", { paths: ["__LONG__", "__SHORT__", "__SHORT__", "__SHORT__", "__SHORT__"] });
    await report("QUEUED failed=" + bad.length);

    // bo (member 1) and cy (member 2) join with their queues: 3 and 2 tracks.
    await until(async () => { const r = await room(); return r.members.length === 3 && r.queue.filter((e) => e.owner === 1).length === 3 && r.queue.filter((e) => e.owner === 2).length === 2; }, 60000, "bo and cy with their queues");
    let r = await room();
    await report("MEMBERS " + r.members.map((m) => m.idx + ":" + m.name).join(",") + " queues=" + [0, 1, 2].map((m) => r.queue.filter((e) => e.owner === m).length).join(","));

    // Round robin from the mode chip: In turn, one song each, the app's defaults.
    await clickIn("mode-chip", "mode-roundRobin");
    await until(() => q("rr-status") && roundOf() === "1" && slotAt(1) === "ada:now", 30000, "round 1 on stage");
    toReady();
    await sleep(600);
    const stages = [];
    let last = "";
    // An abort signal, not a `let` flag: WebKitGTK's DFG JIT kept reading such a flag as true.
    const watch = new AbortController();
    const t1 = performance.now();
    const sampler = (async () => {
      while (!watch.signal.aborted) {
        try {
          const s = await stageOf();
          if (s !== last) { stages.push([Math.round(performance.now() - t1), s]); last = s; }
        } catch { /* the next sample tries again */ }
        await sleep(50);
      }
    })();
    await report("ROUND1 round=" + roundOf() + " slots=" + bar() + " chip=" + chip() + " status=" + status() + " turns=" + turnsOf());
    await report("SUMMARY " + q("round-bar").getAttribute("aria-label"));

    // The sequencer, while ada's long song plays.
    const heard = [];
    await click("seq-open");
    const dlg = await wait("sequencer");
    new MutationObserver(() => { const t = norm(q("seq-live")?.textContent); if (t && heard[heard.length - 1] !== t) heard.push(t); })
      .observe(q("seq-live"), { childList: true, characterData: true, subtree: true });
    const letters = () => q("seq-letters").querySelector(".spell").getAttribute("aria-label").replace("Sequence letters: ", "");
    const slotCount = () => norm(q("seq-letters").querySelector(".count")?.textContent);
    await report("SEQ_OPEN focus=" + (document.activeElement?.id || document.activeElement?.tagName) + " letters=" + letters() + " kind=" + norm(q("seq-kind").textContent) + " count=" + slotCount());
    await click("seq-tray-0"); // ada: a block at the end, A B C A
    const added = letters();
    const pick = (k) => { q("seq-block-3").focus(); key("seq-block-3", k); };
    pick(" "); // picks the last block up
    await sleep(200);
    key("seq-block-3", "ArrowLeft"); // A B A C
    await sleep(250);
    key("seq-block-2", "ArrowLeft"); // A A B C
    await sleep(250);
    key("seq-block-1", " "); // drops it
    await sleep(250);
    const moved = letters();
    // bo's block, now the third, grows with +, twice.
    const plus = () => [...dlg.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === "bo, one more");
    plus().click();
    await sleep(250);
    plus().click();
    await sleep(250);
    // The dialog's body must show the row: a collapsed body is a strip of a few pixels.
    const body = q("sequencer").querySelector(".body");
    body.scrollTo(0, 0);
    const box = (e) => e.getBoundingClientRect();
    const row = box(q("seq-block-0")), win = box(body);
    await report("SEQ_BOX body=" + Math.round(win.height) + " dialog=" + Math.round(box(q("sequencer")).height) + " row=" + (row.top >= win.top && row.bottom <= win.bottom) + " window=" + innerHeight);
    await report("SEQ_BUILT added=" + added + " moved=" + moved + " letters=" + letters() + " kind=" + norm(q("seq-kind").textContent) + " count=" + slotCount() + " save=" + !q("seq-save").disabled);
    await report("SEQ_HEARD " + heard.join(" | "));
    await sleep(2500); // verify.sh screenshots m-sequence
    const roundBefore = roundOf();
    await click("seq-save");
    await until(() => !q("sequencer"), 5000, "the sequencer to close");
    await until(() => /A A BBB C/.test(chip()), 5000, "the chip to read the saved sequence");
    toReady();
    await sleep(300);
    await report("SAVED round=" + roundOf() + " chip=" + chip() + " note=" + norm(q("rr-status")?.querySelector(".note")?.textContent) +
      " status=" + status() + " slots=" + bar() + " focus=" + document.activeElement?.id + " stage=" + (await stageOf()) + " before=" + roundBefore);
    await sleep(1500); // verify.sh screenshots m-ready

    // Round 2 plays the saved sequence: ada ada bo bo bo cy. Each song ends by itself.
    await until(() => roundOf() === "2", 60000, "round 2");
    toReady();
    await report("ROUND2 slots=" + bar() + " chip=" + chip() + " note=" + (norm(q("rr-status")?.querySelector(".note")?.textContent) || "none") + " turns=" + turnsOf() + " " + q("round-bar").getAttribute("aria-label"));
    await until(() => slotAt(1) === "ada:ended" && slotAt(2) === "ada:now", 30000, "ada's first song to end");
    await sleep(700);
    const skipEnabled = !!q("stage-skip");
    await click("stage-skip");
    await until(() => slotAt(2) === "ada:skipped", 10000, "the skip's mark");
    await report("SKIPPED slots=" + bar() + " skip=" + skipEnabled);
    await until(() => slotAt(3) === "bo:ended" && slotAt(4) === "bo:now", 30000, "bo's first song to end");
    await sleep(700);
    await click("pass-turn");
    await until(() => slotAt(4) === "bo:passed" && slotAt(5) === "bo:passed" && slotAt(6) === "cy:now", 10000, "the pass's marks");
    toReady();
    await sleep(300);
    await report("PASSED slots=" + bar() + " status=" + status() + " turns=" + turnsOf() + " notes=" + [0, 1, 2].map((m) => norm(q(`note-${m}-255`)?.textContent) || "-").join("|"));
    await sleep(2500); // verify.sh screenshots m-marks, then starts dee

    // dee (member 3) joins mid-round with one track: a block x1 at the end of the round.
    await until(async () => { const r = await room(); return r.members.length === 4 && r.queue.some((e) => e.owner === 3); }, 30000, "dee with a queue");
    await until(() => barSlots().length === 7 && q("turns-3-255"), 10000, "dee's block");
    toReady();
    await sleep(300);
    await report("JOINED slots=" + bar() + " turns=" + turnsOf() + " summary=" + q("round-bar").getAttribute("aria-label") + " stage=" + (await stageOf()));
    await sleep(2500); // verify.sh screenshots m-join, then stops dee

    // dee leaves before its block: its slot goes grey with the eject mark, and cy's turn goes on.
    await until(async () => (await room()).members.length === 3, 30000, "dee to leave");
    await until(() => barSlots()[6] === "gone:left", 10000, "dee's slot to take the eject mark");
    toReady();
    await sleep(300);
    const cyOn = barSlots()[5];
    await report("LEFT slots=" + bar() + " turns=" + turnsOf() + " cy=" + cyOn + " stage=" + (await stageOf()) + " round=" + roundOf());
    await sleep(2500); // verify.sh screenshots m-leave
    watch.abort();
    await sampler;
    await report("STAGES " + JSON.stringify(stages));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

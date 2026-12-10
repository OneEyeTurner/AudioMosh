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
    // The sampler learns to stop from an await, not from a flag it reads: WebKitGTK 2.52's optimizing
    // JIT kept reading a cleared `let` flag as true in this loop, and H hung until its timeout.
    let stop;
    const stopped = new Promise((r) => (stop = r));
    const sampler = (async () => {
      let last = null;
      do {
        const s = await stageOf();
        if (s !== last) { timeline.push([Math.round(performance.now() - t0), s]); last = s; }
      } while (!(await Promise.race([stopped, sleep(50).then(() => false)])));
    })();
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const failed = await invoke("enqueue_files", { paths: ["__ONE__", "__TWO__", "__ONE__"] });
    const mineNow = async () => (await invoke("current_room")).room.queue.filter((e) => e.owner === 0);
    let mine = await mineNow();
    for (let i = 0; i < 100 && mine.length < 3; i++) { await sleep(100); mine = await mineNow(); }
    const [a, b, c] = mine;
    const letter = Object.fromEntries(mine.map((e, i) => [e.id, "abc"[i]]));
    const roomOrder = async () => (await mineNow()).map((e) => letter[e.id]).join(",");
    const foldOrder = () => [...document.querySelectorAll("#songs-0-255 [data-entry]")].map((e) => letter[e.dataset.entry]).join(",");
    const waitOrder = async (want) => { for (let i = 0; i < 50 && (await roomOrder()) !== want; i++) await sleep(100); };
    const chevron = await wait("fold-0-255");
    if (chevron.getAttribute("aria-expanded") !== "true") chevron.click();
    const gc = await wait("fold-grip-" + c.id);
    await report("QUEUED failed=" + failed.length + " room=" + (await roomOrder()) + " grips=" + document.querySelectorAll('[data-testid^="fold-grip-"]').length);
    // Your own queue's button keeps its name, and a track that repeats shows its chip in the fold.
    await report("OWN_PLAY label=" + q("stage-0-255")?.getAttribute("aria-label") + " title=" + q("stage-0-255")?.getAttribute("title"));
    await invoke("room_intent", { intent: { kind: "setRepeat", id: a.id, repeat: { kind: "times", more: 2 } } });
    const rep = await wait("fold-repeat-" + a.id);
    await report("FOLD_REPEAT chip=" + rep.textContent.trim() + " sr=" + rep.closest("li").querySelector(".t .sr-only")?.textContent.trim());
    await invoke("room_intent", { intent: { kind: "setRepeat", id: a.id, repeat: { kind: "off" } } });
    for (let i = 0; i < 50 && q("fold-repeat-" + a.id); i++) await sleep(100);
    const key = (el, k) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    gc.focus();
    key(gc, " ");
    await sleep(150);
    key(gc, "ArrowUp");
    await sleep(150);
    key(gc, "ArrowUp");
    await sleep(300);
    await report("LIFTED pressed=" + gc.getAttribute("aria-pressed") + " shown=" + foldOrder() + " room=" + (await roomOrder()) +
      " focus=" + (document.activeElement === gc) + " label=" + gc.getAttribute("aria-label").replace(/h-\w+/, "<title>") +
      " help=" + document.getElementById(gc.getAttribute("aria-describedby"))?.textContent + " said=" + q("fold-said-0-255")?.textContent.trim());
    await holdForShot("h-move");
    key(gc, " ");
    await waitOrder("c,a,b");
    await sleep(300);
    await report("KEYS room=" + (await roomOrder()) + " shown=" + foldOrder() + " pressed=" + gc.getAttribute("aria-pressed") + " focus=" + (document.activeElement === gc) +
      " said=" + q("fold-said-0-255")?.textContent.trim());
    const gb = await wait("fold-grip-" + b.id);
    const at = (el) => { const r = el.getBoundingClientRect(); return { clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }; };
    const pointer = (type, where) => new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, isPrimary: true, button: 0, ...where });
    gb.dispatchEvent(pointer("pointerdown", at(gb)));
    await sleep(150);
    const during = gb.getAttribute("aria-pressed");
    const aim = at(document.querySelector('#songs-0-255 [data-entry="' + a.id + '"]'));
    window.dispatchEvent(pointer("pointermove", aim));
    await sleep(250);
    const over = foldOrder();
    window.dispatchEvent(pointer("pointerup", aim));
    await waitOrder("c,b,a");
    await sleep(300);
    await report("DRAG pressed=" + during + " over=" + over + " room=" + (await roomOrder()) + " shown=" + foldOrder() + " pressed_after=" + gb.getAttribute("aria-pressed"));
    const where = () => {
      const e = document.activeElement;
      return String(e?.dataset?.testid ?? (e?.id || e?.tagName)).replace(/-(\d+)$/, (m, d) => (letter[d] ? "-" + letter[d] : m));
    };
    q("fold-remove-" + c.id).click();
    for (let i = 0; i < 50 && (await mineNow()).length > 2; i++) await sleep(100);
    await sleep(300);
    const focus1 = where();
    q("fold-remove-" + b.id).click();
    for (let i = 0; i < 50 && q("fold-0-255"); i++) await sleep(100);
    await sleep(300);
    const focus2 = where();
    await invoke("room_intent", { intent: { kind: "removeQueued", id: a.id } });
    for (let i = 0; i < 50 && (await mineNow()).length > 0; i++) await sleep(100);
    await report("MOVED left=" + (await mineNow()).length + " focus1=" + focus1 + " focus2=" + focus2);
    await openIn("crew-button", "member-1", 60000);
    await report("GUEST_JOINED stage=" + (await stageOf()));
    const line = (m) => q("member-line-" + m)?.textContent.trim();
    for (let i = 0; i < 100 && line(1) !== "2 queued"; i++) await sleep(100);
    await report("CREW guest=" + line(1) + " ada=" + line(0) + " quiet=" + (q("crew-quiet")?.textContent.trim() ?? "none"));
    await closeIn("crew-button");
    const pick = await wait("stage-1-255", 30000);
    // The app's tone share shows no song: its row says so.
    await report("NO_SONG sub=" + q("source-0-0")?.querySelector(".cover .sub")?.textContent.trim());
    await report("PICK label=" + pick.getAttribute("aria-label") + " disabled=" + pick.disabled);
    await holdForShot();
    pick.click();
    for (let i = 0; i < 300 && (await stageOf()) !== "1:255"; i++) await sleep(100);
    const card = () => q("source-1-255");
    for (let i = 0; i < 50 && !card()?.classList.contains("stage"); i++) await sleep(100);
    // The app records the stage, so its card plays once the guest's first packets arrive.
    for (let i = 0; i < 30 && q("stage-card")?.dataset.state !== "playing"; i++) await sleep(100);
    await openIn("queue-toggle", "queue-panel");
    await report("TURN stage=" + (await stageOf()) + " state=" + q("stage-card")?.dataset.state + " card=" + q("source-next-1-255")?.textContent.trim() +
      " on=" + !!card()?.classList.contains("stage") + " panel=" + document.querySelectorAll('[data-testid^="queue-entry-"]').length + " note=" + q("queue-note")?.textContent.trim());
    await closeIn("queue-toggle");
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots h-turn
    // The list's chevron folds it to pucks, each with its one button. A click on a puck unfolds the list and marks its row.
    const foldBtn = await wait("list-fold");
    foldBtn.click();
    const puck = await wait("puck-1-255");
    await sleep(300);
    const rowCount = () => [...document.querySelectorAll('[data-testid^="source-"]')].filter((e) => /^source-\d+-\d+$/.test(e.dataset.testid)).length;
    const puckCount = () => document.querySelectorAll('[data-testid^="puck-"]').length;
    await report("PUCKS expanded=" + foldBtn.getAttribute("aria-expanded") + " rows=" + rowCount() + " pucks=" + puckCount() +
      " name=" + puck.getAttribute("aria-label") + " play=" + q("stage-1-255")?.getAttribute("aria-label") + " mark=" + puck.querySelector(".sr-only")?.textContent.trim());
    await sleep(2500); // verify.sh screenshots h-pucks
    // The guest's two songs may end during the shot, so the click goes to the app's own share, which stays.
    // As a keyboard user presses it: the puck has the focus, so the row it sends the focus to shows it.
    const ownPuck = await wait("puck-0-0");
    ownPuck.focus();
    ownPuck.click();
    await sleep(300);
    const marked = q("source-0-0");
    await report("PUCK_CLICK expanded=" + foldBtn.getAttribute("aria-expanded") + " pucks=" + puckCount() + " marked=" + !!marked?.classList.contains("picked") + " focus=" + (document.activeElement === marked));
    // The mark lasts 1.4 s. The row keeps the focus after it, and must still show where the keyboard is.
    for (let i = 0; i < 40 && marked?.classList.contains("picked"); i++) await sleep(100);
    const ring = marked ? getComputedStyle(marked) : null;
    await report("PUCK_FOCUS marked=" + !!marked?.classList.contains("picked") + " focus=" + (document.activeElement === marked) +
      " keyboard=" + !!marked?.matches(":focus-visible") + " ring=" + ring?.outlineStyle + " " + ring?.outlineWidth);
    await holdForShot("h-focus");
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
    await openIn("crew-button", "member-line-1");
    for (let i = 0; i < 50 && line(1) !== "Not sharing"; i++) await sleep(100);
    await report("CREW_QUIET guest=" + line(1) + " quiet=" + (q("crew-quiet")?.textContent.trim() ?? "none"));
    await holdForShot();
    await closeIn("crew-button");
    // As a keyboard user presses it: the toast closes, and the focus moves to the stage heading.
    button.focus();
    button.click();
    for (let i = 0; i < 100 && (await stageOf()) !== "0:0"; i++) await sleep(100);
    await report("CLAIMED stage=" + (await stageOf()) + " toast=" + count() + " focus=" + document.activeElement?.id);
    await sleep(2500); // verify.sh screenshots h-claimed
    stop(true);
    await sampler;
    timeline.push([Math.round(performance.now() - t0), "end"]);
    await report("TIMELINE " + JSON.stringify(timeline));
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 300 && crewCount() > 1; i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

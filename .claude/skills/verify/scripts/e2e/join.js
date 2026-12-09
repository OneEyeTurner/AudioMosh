// The app joins a `mosh host --publish tone:440` room. MOSH_E2E_OUTPUT records what it plays.
// verify.sh replaces __TICKET__ in a private copy that it deletes after the run.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "tester");
    // Screenshots and the CI recording run while the ticket sits in this field, so paste only when
    // the field masks it.
    const field = await wait("ticket-input");
    if (field.type !== "password") { await report("FAIL the ticket field does not mask the ticket"); await report("EXIT 4"); return; }
    await report("MASKED type=" + field.type);
    await type("ticket-input", "__TICKET__");
    await click("join-button");
    await openIn("crew-button", "member-0", 30000);
    await report("JOINED");
    const locked = !!q("mode-label") && !q("mode-chip") && !["open", "elected", "roundRobin", "queue"].some((k) => q("mode-" + k));
    await report("MODE locked=" + locked + " why=" + q("mode-why")?.textContent.trim());
    // A guest's mode chip opens the room's rule.
    await click("mode-label");
    await wait("mode-rule");
    await report("RULE expanded=" + q("mode-label").getAttribute("aria-expanded") + " rule=" + q("mode-rule").textContent.trim() + " who=" + document.getElementById("mode-pop")?.querySelector(".who")?.textContent.trim());
    await holdForShot("b-rule");
    await click("mode-label");
    await invoke("room_intent", { intent: { kind: "setMode", mode: "elected" } });
    const toasts = () => [...document.querySelectorAll('[data-testid="toast"]')].map((t) => t.textContent.trim());
    for (let i = 0; i < 50 && !toasts().some((t) => t.includes("host")); i++) await sleep(100);
    await report("MODE_REFUSED toasts=" + toasts().join("|") + " mode=" + q("room-mode").dataset.mode);
    const failed = await invoke("enqueue_files", { paths: ["__TRACK__"] });
    const owners = async () => new Set((await invoke("current_room")).room.queue.map((e) => e.owner));
    for (let i = 0; i < 50 && (await owners()).size < 2; i++) await sleep(100);
    for (let i = 0; i < 30 && !q("source-next-1-255"); i++) await sleep(100);
    const row = (m) => (q(`source-${m}-255`)?.querySelector(".via")?.textContent.trim() ?? "none") + "|" + (q(`source-next-${m}-255`)?.textContent.trim() ?? "none");
    await openIn("queue-toggle", "queue-panel");
    const panel = [...document.querySelectorAll('[data-testid^="queue-entry-"] .title')].map((t) => t.textContent.trim()).join(",");
    await closeIn("queue-toggle");
    await report("MY_QUEUE failed=" + failed.length + " mine=" + row(1) + " host=" + row(0) + " panel=" + panel);
    await sleep(8000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ rx: st.packetsReceived, underruns: st.underruns, streams: st.streams.length, lost: st.streams.map((s) => s.lost) }));
    await report("UI in=" + q("stat-in").textContent.trim() + " underruns=" + q("stat-underruns").textContent.trim() + " stage=" + q("stage-card").dataset.state);
    // A new install shows Halo + Ribbons: two canvases over the card, with ink on them while the tone
    // plays and no bars. verify.sh takes the card's close-up of it meanwhile.
    const first = ink();
    const look = q("stage-card").getBoundingClientRect();
    await report("LOOK default=" + q("stage-card").dataset.look + " canvases=" + [q("stage-visual-back"), q("stage-visual-front")].filter(Boolean).length + " bars=" + !!q("stage-eq") + " drawn=" + (first !== null && first.drawn >= 0.01) +
      " card=" + [look.x, look.y, look.width, look.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    await sleep(1500);
    // The stage bars follow what the app hears: the 440 Hz tone lifts the band that holds it, the
    // bass and treble bars rest on the floor, and no animation moves them.
    await pickLook("bars");
    await sleep(1000);
    const bars = [...q("stage-eq").children];
    const heights = bars.map((i) => Number(/scaleY\(([\d.]+)\)/.exec(i.style.transform)?.[1] ?? -1));
    const animated = bars.some((i) => getComputedStyle(i).animationName !== "none");
    const card = q("stage-card").getBoundingClientRect();
    await report("BARS h=" + heights.map((h) => h.toFixed(2)).join(",") + " animated=" + animated + " card=" + [card.x, card.y, card.width, card.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    // verify.sh takes the stage card's close-up for the gallery meanwhile.
    await sleep(1500);
    await report("READY");
    await sleep(2000);
    await click("leave-button");
    await wait("name-input");
    await report("LEFT");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

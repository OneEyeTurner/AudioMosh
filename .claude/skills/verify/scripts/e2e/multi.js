// Prepended with lib.js and run in the app webview through MOSH_E2E_SCRIPT, by multi.sh. The app
// hosts a room, switches it to Multi and waits for two `mosh` peers that share a tone each: a new
// share takes a free seat on its own. It sets a seat level as the host, sets Your level, and takes
// a member off the stage, reporting what the stage card shows after each. multi.sh screenshots the
// window after the lines SEATS and HOST_LEVEL.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await click("mode-multi");
    // Shrink the page so the stage column is wide enough for two columns of seats in the shot.
    document.documentElement.style.zoom = "0.7";
    await wait("stage-chip");
    await report("MULTI chip=" + q("stage-chip").textContent.trim() + " empty=" + (q("stage-empty")?.textContent.trim() ?? "none") + " free=" + (q("stage-free")?.textContent.trim() ?? "none"));
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    const tiles = () => document.querySelectorAll("[data-seat]");
    for (let i = 0; i < 300 && tiles().length < 2; i++) await sleep(100);
    await sleep(1500);
    const text = (id) => q(id)?.textContent.trim() ?? "none";
    const seen = () => "chip=" + text("stage-chip") + " tiles=" + tiles().length + " layout=" + (q("stage-seats")?.dataset.layout ?? "none") + " free=" + text("stage-free");
    await report("SEATS " + seen() + " yourLevel=" + text("your-level-slider-pct"));
    await sleep(2500);
    // The host sets the second seat's level, which the room shows as "Set by ada" on every screen.
    const set = (id, value) => { const e = q(id); e.value = String(value); e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true })); };
    const second = tiles()[1].dataset.testid.replace("seat-", "");
    set("seat-level-" + second, 60);
    let room = null;
    for (let i = 0; i < 50; i++) { room = (await invoke("current_room")).room; if (room.seats[1]?.level === 60) break; await sleep(100); }
    await sleep(500);
    const state = room.seats.map((s) => `${s.key.member}:${s.level}:${s.setBy}:${s.canLevel}`).join(",");
    await report("HOST_LEVEL seats=" + state + " by=" + text("seat-set-by-" + second) + " pct=" + text("seat-level-" + second + "-pct"));
    await sleep(2500);
    // Your level is this device's: it plays at once and is saved.
    set("your-level-slider", 150);
    let saved = 0;
    for (let i = 0; i < 50 && saved !== 150; i++) { saved = (await invoke("get_settings")).settings.stageLevel; await sleep(100); }
    await report("YOUR_LEVEL saved=" + saved + " shows=" + text("your-level-slider-pct") + " toasts=" + JSON.stringify([...document.querySelectorAll('[data-testid="toast"]')].map((t) => t.textContent.trim())));
    // The host takes the second member off the stage, and the free seat shows.
    await click("seat-leave-" + second);
    for (let i = 0; i < 50 && tiles().length > 1; i++) await sleep(100);
    await sleep(500);
    await report("TAKEN_OFF " + seen());
    await sleep(2500);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

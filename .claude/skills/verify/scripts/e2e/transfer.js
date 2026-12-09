// The app hosts a room, shares a 523 Hz tone and puts a `mosh join` guest's 330 Hz tone on stage.
// Two more guests, bo and cy, hold what they hear 250 ms and 600 ms, so Everyone here shows each
// level of latency to the host. Then the host hands the room to the guest through the member's host
// menu, and stays as a guest.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // The UI never shows a link. The debug hook hands one to verify.sh, which files it away.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: true })));
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "523");
    await click("share-submit");
    await openIn("audio-toggle", "my-share-0", 10000);
    await closeIn("audio-toggle");
    // The link asks first, so each guest knocks and waits for Admit. A card ignores clicks for
    // CLICK_GUARD_MS (400 ms) after the cards move, and bo's and cy's knocks come close together, so
    // a click waits that out and comes again until the guest is in.
    const admit = async (idx) => {
      const end = Date.now() + 60000;
      while (crewCount() <= idx) {
        if (Date.now() > end) throw new Error("timeout waiting to let member " + idx + " in");
        const knock = document.querySelector('[data-testid^="knock-admit-"]');
        if (!knock) { await sleep(100); continue; }
        await sleep(500);
        knock.click();
        for (let i = 0; i < 30 && crewCount() <= idx; i++) await sleep(100);
      }
    };
    await admit(1);
    // verify.sh starts bo and cy now, who hold what they hear 250 ms and 600 ms, so Everyone here
    // shows each level of latency to the host. The guest joined first, so it is member 1.
    await report("GUEST");
    await admit(2);
    await admit(3);
    // A name sits in <bdi>, and a toast's text carries direction marks around a name, which the check does not read.
    const bare = (s) => (s ?? "").replace(/[⁨⁩]/g, "").trim();
    await click("stage-1-0");
    for (let i = 0; i < 50 && bare(q("stage-owner")?.textContent) !== "guest"; i++) await sleep(100);
    await sleep(3000);
    // What the page shows of the room: who hosts and who is me in Everyone here, my share, the host's controls, who holds the stage.
    const nameOf = (idx) => bare(q("member-" + idx)?.querySelector(".name bdi")?.textContent) || "none";
    // Your audio and Everyone here are popovers, and one opens at a time: read the share, then the members.
    const seen = async () => {
      const share = (await openIn("audio-toggle", "my-share-0")).dataset.state;
      await openIn("crew-button", "member-1");
      const host = [...document.querySelectorAll('[data-testid^="member-"]')].find((m) => m.querySelector(".chip-host"));
      const me = [...document.querySelectorAll('[data-testid^="member-"]')].find((m) => m.querySelector(".chip-you"));
      const next = document.querySelector('[data-testid^="next-host-"]');
      return "host=" + (host ? bare(host.querySelector(".name bdi")?.textContent) : "none") +
        " me=" + (me ? me.dataset.testid.replace("member-", "") + ":" + bare(me.querySelector(".name bdi")?.textContent) : "none") +
        " share=" + share +
        " copyInvite=" + !!q("copy-invite") +
        " modeChip=" + !!q("mode-chip") +
        " why=" + (q("mode-why") ? JSON.stringify(bare(q("mode-why").textContent)) : "none") +
        " hostMenu=" + !!q("host-menu-1") +
        " next=" + (next ? next.dataset.testid.replace("next-host-", "") + ":" + JSON.stringify(bare(next.title)) : "none") +
        " stage=" + JSON.stringify(bare(q("stage-owner")?.textContent) || "none");
    };
    await report("BEFORE " + (await seen()));
    const shown = async (line) => { await report(line); await sleep(2500); };
    // Each row's latency to the host: its level, how many bars light, the counter and the accessible
    // name, and with `title` its title too.
    const rowOf = (name) => [...document.querySelectorAll('[data-testid^="member-"]')].find((m) => bare(m.querySelector(".name bdi")?.textContent) === name);
    const barsOf = (name) => rowOf(name)?.querySelector('[data-testid^="latency-"]');
    const bars = (name, title = false) => {
      const b = barsOf(name);
      if (!b) return name + "=none";
      return name + "=" + b.dataset.level + ":" + b.querySelectorAll(".bar.lit").length + ":" + JSON.stringify(bare(b.querySelector(".ms")?.textContent)) +
        ":" + JSON.stringify(b.getAttribute("aria-label")) + (title ? ":" + JSON.stringify(bare(b.title)) : "");
    };
    // The host reads round trips and the guests say their own delay every 2 s.
    await openIn("crew-button", "member-3");
    const levels = () => ["guest", "bo", "cy"].map((n) => barsOf(n)?.dataset.level ?? "none").join(",");
    for (let i = 0; i < 150 && levels() !== "good,fair,poor"; i++) await sleep(100);
    // The list's box in device pixels, for verify.sh's close-up.
    const r = document.getElementById("crew-title").closest("section").getBoundingClientRect();
    const card = [r.x, r.y, r.width, r.height].map((v) => Math.round(v * devicePixelRatio)).join(",");
    await shown("LATENCY " + ["guest", "bo", "cy"].map((n) => bars(n)).join(" ") + " host=" + (barsOf("ada") ? "bars" : "none") + " card=" + card);
    await click("host-menu-1");
    await wait("make-host-1");
    const item = q("make-host-1");
    await shown("MENU expanded=" + q("host-menu-1").getAttribute("aria-expanded") + " label=" + JSON.stringify(bare(item.querySelector(".label")?.textContent)) +
      " sub=" + JSON.stringify(bare(item.querySelector(".sub")?.textContent)) + " disabled=" + (item.getAttribute("aria-disabled") === "true") +
      " next=" + !!q("make-next-host-1"));
    await click("make-host-1");
    const confirm = await wait("transfer-confirm-1");
    await shown("CONFIRM lines=" + JSON.stringify([...confirm.querySelectorAll("li")].map((li) => bare(li.textContent))) +
      " go=" + JSON.stringify(bare(q("transfer-go-1")?.textContent)) + " focus=" + document.activeElement?.dataset.testid);
    await click("transfer-go-1");
    // The room moves: the guest's chip reads Host, and a toast says so.
    const moved = () => !!q("member-1")?.querySelector(".chip-host") && !!document.querySelector('[data-testid="toast"]');
    for (let i = 0; i < 300 && !moved(); i++) await sleep(100);
    if (!moved()) throw new Error("timeout waiting for the guest to host, the page reads " + (await seen()));
    for (let i = 0; i < 100 && (await openIn("audio-toggle", "my-share-0")).dataset.state !== "live"; i++) await sleep(100);
    const toasts = [...document.querySelectorAll('[data-testid="toast"] .text')].map((t) => bare(t.textContent));
    await shown("HANDED " + (await seen()) + " confirm=" + !!q("transfer-confirm-1") + " toasts=" + JSON.stringify(toasts));
    // verify.sh measures what each side hears from here on, so stay and keep sending.
    await sleep(9000);
    const st = await invoke("stats");
    await report("STILL " + (await seen()) + " rx=" + (st.packetsReceived > 0) + " tx=" + (st.packetsSent > 0));
    // Now a guest itself, the app reads its own latency from the new host's table.
    await report("YOU " + bars("ada", true));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

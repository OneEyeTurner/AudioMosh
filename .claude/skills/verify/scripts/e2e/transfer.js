// The app hosts a room, shares a 523 Hz tone and listens solo to a `mosh join` guest's 330 Hz tone.
// Then the host hands the room to the guest through the member's host menu, and stays as a guest.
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
    await wait("my-share-0", 10000);
    // The link asks first, so the guest knocks and waits for Admit.
    let knock = null;
    for (let i = 0; i < 300 && !knock; i++) { knock = document.querySelector('[data-testid^="knock-admit-"]'); if (!knock) await sleep(100); }
    if (!knock) throw new Error("timeout waiting for a knock");
    knock.click();
    await wait("member-1", 30000);
    await click("solo-1-0");
    await sleep(3000);
    // What the page shows of the room: who hosts, who is me, my share, the host's controls, the stage card's solo note.
    // A name sits in <bdi>, and a toast's text carries direction marks around a name, which the check does not read.
    const bare = (s) => (s ?? "").replace(/[⁨⁩]/g, "").trim();
    const nameOf = (idx) => bare(q("member-" + idx)?.querySelector(".name bdi")?.textContent) || "none";
    const seen = () => {
      const host = [...document.querySelectorAll('[data-testid^="member-"]')].find((m) => m.querySelector(".chip-host"));
      const me = [...document.querySelectorAll('[data-testid^="member-"]')].find((m) => m.querySelector(".chip-you"));
      const modes = ["open", "elected", "roundRobin", "queue"].map((k) => q("mode-" + k));
      return "host=" + (host ? bare(host.querySelector(".name bdi")?.textContent) : "none") +
        " me=" + (me ? me.dataset.testid.replace("member-", "") + ":" + bare(me.querySelector(".name bdi")?.textContent) : "none") +
        " share=" + (q("my-share-0")?.dataset.state ?? "none") +
        " copyInvite=" + !!q("copy-invite") +
        " modesDisabled=" + modes.filter((b) => b?.disabled).length + "/" + modes.filter(Boolean).length +
        " why=" + (q("mode-why") ? JSON.stringify(bare(q("mode-why").textContent)) : "none") +
        " hostMenu=" + !!q("host-menu-1") +
        " solo=" + JSON.stringify(bare(q("listen-solo-note")?.textContent) || "none");
    };
    await report("BEFORE " + seen());
    const shown = async (line) => { await report(line); await sleep(2500); };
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
    if (!moved()) throw new Error("timeout waiting for the guest to host, the page reads " + seen());
    for (let i = 0; i < 100 && q("my-share-0")?.dataset.state !== "live"; i++) await sleep(100);
    const toasts = [...document.querySelectorAll('[data-testid="toast"] .text')].map((t) => bare(t.textContent));
    await shown("HANDED " + seen() + " confirm=" + !!q("transfer-confirm-1") + " toasts=" + JSON.stringify(toasts));
    // verify.sh measures what each side hears from here on, so stay and keep sending.
    await sleep(9000);
    const st = await invoke("stats");
    await report("STILL " + seen() + " rx=" + (st.packetsReceived > 0) + " tx=" + (st.packetsSent > 0));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

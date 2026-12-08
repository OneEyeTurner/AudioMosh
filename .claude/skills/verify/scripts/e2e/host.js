// The app hosts a room and shares a 523 Hz tone. A `mosh join` peer records it.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    // With MOSH_E2E_MOVED=1 the app acts as AudioMosh Dev's last build, which shows its move
    // notice once. verify.sh screenshots the lobby with it, then Settings, Updates.
    const moved = (await invoke("update_info")).moved;
    if (moved) await wait("move-notice");
    await report("LOBBY");
    // verify.sh screenshots the lobby within 2.5 s of LOBBY, before Settings covers it.
    await sleep(moved ? 2500 : 1500);
    if (moved) {
      await click("settings-button");
      const section = await wait("update-moved");
      section.scrollIntoView({ block: "center" });
      await report("MOVED_SETTINGS releases=" + !!q("update-moved-releases") + " check=" + !!q("update-check"));
      await sleep(2500);
      await click("settings-close");
      await click("move-close");
      await report("MOVED notice=" + !!q("move-notice") + " seen=" + localStorage.getItem("mosh.devMovedSeen"));
    }
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // The UI never shows a link. The debug hook hands one to verify.sh, which files it away.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: true })));
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "523");
    await click("share-submit");
    const mine = await wait("my-share-0", 10000);
    await report("SHARED state=" + mine.dataset.state);
    // The link asks first, so the guest knocks and waits for Admit.
    let knock = null;
    for (let i = 0; i < 300 && !knock; i++) { knock = document.querySelector('[data-testid^="knock-admit-"]'); if (!knock) await sleep(100); }
    if (!knock) throw new Error("timeout waiting for a knock");
    const card = knock.closest('[role="group"]');
    await report("KNOCK name=" + card.querySelector("bdi").textContent.trim() + " device=" + (card.querySelector("code")?.textContent.trim().length ?? 0));
    knock.click();
    await wait("member-1", 30000);
    await report("GUEST_JOINED");
    await sleep(5000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ rx: st.packetsReceived, tx: st.packetsSent, underruns: st.underruns }));
    await report("READY");
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 300 && q("member-1"); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

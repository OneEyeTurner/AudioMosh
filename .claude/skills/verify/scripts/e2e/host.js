// The app hosts a room and shares a 523 Hz tone. A `mosh join` peer records it. Then the app shows the
// room in Solo, Mix, Elected and Queue for verify.sh's screenshots.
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
    // verify.sh screenshots the window after READY and after each line below, so each waits for that.
    const shown = async (line) => { await report(line); await sleep(2500); };
    await sleep(2500);
    // The room in each listen and room mode, for the proof gallery. The guest shares a tone (1:0) and
    // queued one track. Its recording listens solo to the app's tone, so none of this changes it.
    const owner = () => q("stage-owner")?.textContent.trim() ?? "";
    async function onStage(name) {
      for (let i = 0; i < 100 && !owner().includes(name); i++) await sleep(100);
      if (!owner().includes(name)) throw new Error(`timeout waiting for ${name} on stage, it reads "${owner()}"`);
    }
    // A zoom narrows the page into the 2-column and 1-column layouts, whatever the window's width.
    const zoom = async (value) => { await invoke("plugin:webview|set_webview_zoom", { label: "main", value }); await sleep(500); };
    const full = innerWidth;
    // The narrow layouts move "Your audio" and "In the room" below the fold. Scroll the page to the
    // panel that holds the element given, and report whether that element is drawn there whole.
    const panel = async (id) => {
      const aside = q(id).closest("aside");
      aside.scrollIntoView({ block: "start" });
      // scrollIntoView also scrolls every box around the page's own scroll box, which the app never
      // does, and that pushes the header off screen. Put those back.
      let box = aside.parentElement;
      while (box && !/(auto|scroll)/.test(getComputedStyle(box).overflowY)) box = box.parentElement;
      for (let el = box?.parentElement; el; el = el.parentElement) el.scrollTop = 0;
      await sleep(300);
      // Drawn, not just inside the window: the header and the status bar cover the page's edges.
      const r = q(id).getBoundingClientRect(), x = (r.left + r.right) / 2;
      const hit = (y) => q(id).contains(document.elementFromPoint(x, y));
      return hit(r.top + 2) && hit(r.bottom - 2);
    };
    await click("solo-1-0");
    await shown("SOLO width=" + innerWidth);
    await zoom(full / 860);
    await shown("SOLO_2COL width=" + innerWidth);
    await shown("SOLO_2COL_AUDIO seen=" + (await panel("my-share-0")));
    for (let el = q("stage-card"); el; el = el.parentElement) el.scrollTop = 0;
    await zoom(full / 640);
    await shown("SOLO_1COL width=" + innerWidth);
    await shown("SOLO_1COL_AUDIO seen=" + (await panel("my-share-0")));
    await shown("SOLO_1COL_ROOM seen=" + (await panel("member-0")));
    for (let el = q("stage-card"); el; el = el.parentElement) el.scrollTop = 0;
    await zoom(1);
    await click("listen-mix");
    await shown("MIX volumes=" + document.querySelectorAll('[data-testid^="volume-"]').length);
    await click("listen-stage");
    // The host's vote moves the stage to the guest's tone, then back to its own.
    await click("mode-elected");
    await click("vote-1-0");
    await onStage("guest");
    await shown("ELECTED_OTHER owner=" + owner());
    await click("vote-0-0");
    await onStage("ada");
    await shown("ELECTED_ME owner=" + owner());
    // The guest's track is the only one queued, so it takes the stage.
    await click("mode-queue");
    await onStage("guest");
    await shown("QUEUE_OTHER owner=" + owner());
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 600 && q("member-1"); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

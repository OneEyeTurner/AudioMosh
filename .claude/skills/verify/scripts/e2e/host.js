// The app hosts a room and shares a 523 Hz tone. A `mosh join` peer records it. Then the app shows the
// room in Solo, Mix, Elected and Queue for verify.sh's screenshots.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    // verify.sh screenshots the lobby within 2.5 s of LOBBY, before Settings covers it.
    await sleep(2500);
    // Settings opens on Profile with the focus on its tab. The keyboard reaches About, where
    // Updates lives: End on the focused tab.
    await click("settings-button");
    const tabNow = () => document.querySelector('[role=tab][aria-selected=true]')?.dataset.testid;
    const focusNow = () => document.activeElement?.dataset.testid;
    await wait("settings-tab-profile");
    await sleep(300);
    await report("SETTINGS_OPEN tab=" + tabNow() + " focus=" + focusNow());
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await sleep(300);
    await report("SETTINGS_KEYS tab=" + tabNow() + " focus=" + focusNow());
    // Settings, About, Updates: "Get dev builds (from main)" off, then on, then off again.
    // verify.sh screenshots both states. A debug build never checks, so this touches no feed.
    (await wait("update-settings")).scrollIntoView({ block: "center" });
    const dev = await wait("update-dev");
    const saved = async () => (await invoke("get_settings")).settings.updateChannel;
    await report("UPDATES_OFF dev=" + dev.checked + " disabled=" + dev.disabled + " saved=" + (await saved()));
    await sleep(2500);
    dev.click();
    for (let i = 0; i < 50 && (await saved()) !== "dev"; i++) await sleep(100);
    await sleep(300);
    await report("UPDATES_ON dev=" + q("update-dev").checked + " saved=" + (await saved()) + " help=" + JSON.stringify(q("update-dev-help").textContent));
    await sleep(2500);
    q("update-dev").click();
    for (let i = 0; i < 50 && (await saved()) !== "stable"; i++) await sleep(100);
    await report("UPDATES_RESET dev=" + q("update-dev").checked + " saved=" + (await saved()));
    await click("settings-close");
    const shown = async (line) => { await report(line); await sleep(2500); };
    // An alien's SVG without its ids, so two drawings of one alien compare equal.
    const norm = (svg) => svg.innerHTML.replace(/ id="[^"]*"/g, "").replace(/url\(#[^)]*\)/g, "");
    // The aliens' steps report what failed and go on, so a broken maker costs its own checks only,
    // not the room and the sound after them.
    let myAlien = null;
    try {
      // The alien maker, opened from the lobby's alien. Each step and swatch saves at once. A run
      // starts on a first run, so the alien is random: the head must move on from where it was.
      await click("lobby-alien");
      await wait("avatar-maker", 10000);
      const before = q("avatar-head-value").dataset.value;
      await click("avatar-head-next");
      await click("avatar-look-next");
      await click("avatar-skin-orchid");
      const after = q("avatar-head-value").dataset.value;
      let saved = null;
      for (let i = 0; i < 50 && !(saved?.head === after && saved?.skin === "orchid"); i++) {
        await sleep(100);
        saved = (await invoke("get_settings")).settings.avatar;
      }
      await shown("MAKER stepped=" + (!!after && after !== before) + " saved=" + (saved?.head === after && saved?.skin === "orchid") + " focus=" + document.activeElement?.dataset.testid);
      // Eight aliens side by side: the preview after each Randomize, copied with its ids renamed.
      const copies = [];
      for (let i = 0; i < 8; i++) {
        await click("avatar-randomize");
        await sleep(250);
        const c = q("avatar-preview").querySelector("svg").cloneNode(true);
        for (const el of c.querySelectorAll("[id]")) {
          const id = el.id + "-copy" + i;
          for (const r of c.querySelectorAll(`[clip-path="url(#${el.id})"]`)) r.setAttribute("clip-path", `url(#${id})`);
          el.id = id;
        }
        c.setAttribute("class", c.getAttribute("class").replace(/mood-\w+/, "mood-idle"));
        c.setAttribute("width", "132"); c.setAttribute("height", "132");
        copies.push(c);
      }
      await sleep(1500);
      myAlien = norm(q("avatar-preview").querySelector("svg"));
      saved = (await invoke("get_settings")).settings.avatar;
      await report("ALIEN " + ["head", "eyes", "look", "mouth", "top", "extra", "skin", "backdrop"].map((f) => saved[f]).join("/"));
      await click("settings-close");
      const strip = document.createElement("div");
      strip.style.cssText = "position:fixed;inset:0;z-index:99999;display:grid;grid-template-columns:repeat(4,132px);place-content:center;gap:28px;background:#0b0d12";
      strip.append(...copies);
      document.body.append(strip);
      await shown("ALIENS " + copies.length + " focus=" + document.activeElement?.dataset.testid);
      strip.remove();
    } catch (e) {
      await report("MAKER_FAIL " + String(e?.message ?? e));
      if (q("settings-close")) await click("settings-close");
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
    const mine = await openIn("audio-toggle", "my-share-0", 10000);
    await report("SHARED state=" + mine.dataset.state);
    // The link asks first, so the guest knocks and waits for Admit.
    let knock = null;
    for (let i = 0; i < 300 && !knock; i++) { knock = document.querySelector('[data-testid^="knock-admit-"]'); if (!knock) await sleep(100); }
    if (!knock) throw new Error("timeout waiting for a knock");
    const card = knock.closest('[role="group"]');
    await report("KNOCK name=" + card.querySelector("bdi").textContent.trim() + " device=" + (card.querySelector("code")?.textContent.trim().length ?? 0));
    knock.click();
    await openIn("crew-button", "member-1", 30000);
    await report("GUEST_JOINED");
    // The member list draws the app's alien as the maker did, and the CLI guest's default alien.
    const drawn = (idx) => q("member-" + idx).querySelector(".avatar svg");
    const colours = (svg) => svg.querySelector("path.head").getAttribute("fill") + "/" + svg.querySelector("g > circle").getAttribute("fill");
    try {
      await report("ROOM_ALIENS mine=" + (norm(drawn(0)) === myAlien) + " guest=" + colours(drawn(1)));
    } catch (e) { await report("ROOM_ALIENS_FAIL " + String(e?.message ?? e)); }
    await sleep(5000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ rx: st.packetsReceived, tx: st.packetsSent, underruns: st.underruns }));
    const text = (id) => q(id)?.textContent.trim() ?? "none";
    // The app's queue drops down from its bar, so open it for the count and the note, then shut it.
    const queueSeen = async () => {
      await openIn("queue-toggle", "queue-panel");
      const seen = "row=" + (q("source-1-255")?.querySelector(".via")?.textContent.trim() ?? "none") + " next=" + text("source-next-1-255") +
        " stage=" + !!q("stage-1-255") + " panel=" + document.querySelectorAll('[data-testid^="queue-entry-"]').length + " note=" + text("queue-note");
      await closeIn("queue-toggle");
      return seen;
    };
    // The same for a line of "Your audio", which sits in the audio bar's popover.
    const mineIn = async (id) => {
      await openIn("audio-toggle", "my-share-0");
      const seen = text(id);
      await closeIn("audio-toggle");
      return seen;
    };
    for (let i = 0; i < 50 && !(await invoke("current_room")).room.queue.some((e) => e.owner === 1); i++) await sleep(100);
    for (let i = 0; i < 30 && !q("source-next-1-255"); i++) await sleep(100);
    await report("QUEUE_CARD " + (await queueSeen()));
    await report("READY");
    // verify.sh screenshots the window after READY and after each line below; `shown` waits for that.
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
    // The narrow layouts squeeze the top bar's popovers and the list under the stage. With a `toggle`,
    // open the popover that holds the element given. Without one, scroll the page to the card that
    // holds it. Then report whether that element is drawn there whole.
    const panel = async (id, toggle) => {
      if (toggle) await openIn(toggle, id);
      const aside = q(id).closest("section");
      if (!toggle) aside.scrollIntoView({ block: "start" });
      // scrollIntoView also scrolls every box around the page's own scroll box, which the app never
      // does, and that pushes the header off screen. Put those back.
      let box = aside.parentElement;
      while (box && !/(auto|scroll)/.test(getComputedStyle(box).overflowY)) box = box.parentElement;
      if (!toggle) for (let el = box?.parentElement; el; el = el.parentElement) el.scrollTop = 0;
      await sleep(300);
      // Drawn, not just inside the window: the header and the status bar cover the page's edges.
      const r = q(id).getBoundingClientRect(), x = (r.left + r.right) / 2;
      const hit = (y) => q(id).contains(document.elementFromPoint(x, y));
      return hit(r.top + 2) && hit(r.bottom - 2);
    };
    await click("solo-1-0");
    await shown("SOLO width=" + innerWidth + " note=" + (q("listen-solo-note")?.textContent.trim() ?? "none"));
    await zoom(full / 860);
    await shown("SOLO_2COL width=" + innerWidth);
    await shown("SOLO_2COL_AUDIO seen=" + (await panel("my-share-0", "audio-toggle")) + " mine=" + (q("my-stage-0")?.textContent.trim() ?? "none"));
    for (let el = q("stage-card"); el; el = el.parentElement) el.scrollTop = 0;
    await zoom(full / 640);
    await shown("SOLO_1COL width=" + innerWidth);
    await shown("SOLO_1COL_AUDIO seen=" + (await panel("my-share-0", "audio-toggle")) + " mine=" + (q("my-stage-0")?.textContent.trim() ?? "none"));
    await closeIn("audio-toggle");
    await shown("SOLO_1COL_ROOM seen=" + (await panel("room-mode")) + " room=" + q("room-mode").dataset.mode);
    for (let el = q("stage-card"); el; el = el.parentElement) el.scrollTop = 0;
    // Settings at the 1-column width, on the category the alien maker left it: a row of tabs.
    await click("settings-button");
    await wait("settings");
    await shown("SETTINGS_NARROW orient=" + document.querySelector("[role=tablist]").getAttribute("aria-orientation") + " tab=" + tabNow());
    await click("settings-close");
    await zoom(1);
    await click("listen-mix");
    await shown("MIX row=" + !!q("source-1-0")?.querySelector('[data-testid="volume-1-0"]') + " queue=" + !!q("volume-1-255"));
    await click("listen-stage");
    // The host's vote moves the stage to the guest's tone, then back to its own.
    await clickIn("mode-chip", "mode-elected");
    await click("vote-1-0");
    await onStage("guest");
    const mineNow = await mineIn("my-stage-0"), seenNow = await queueSeen();
    await shown("ELECTED_OTHER owner=" + owner() + " room=" + q("room-mode")?.dataset.mode + " bar=" + !!q("stage-bar") + " mine=" + mineNow + " " + seenNow + " vote=" + (q("vote-1-255")?.getAttribute("aria-label") ?? "none") + " tally=" + text("tally-1-255"));
    await click("vote-0-0");
    await onStage("ada");
    // The app's own live share: "Your audio" marks it On stage, and the stage bar leaves out its label and song.
    const mineMe = await mineIn("my-stage-0"), noteMe = await mineIn("my-stage-note-0");
    await shown("ELECTED_ME owner=" + owner() + " bar=" + !!q("stage-bar") + " barSong=" + (q("stage-song")?.textContent.trim() ?? "none") + " mine=" + mineMe + " note=" + noteMe);
    // The guest's track is the only one queued, so it takes the stage.
    await clickIn("mode-chip", "mode-queue");
    await onStage("guest");
    await shown("QUEUE_OTHER owner=" + owner() + " room=" + q("room-mode")?.dataset.mode);
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 600 && crewCount() > 1; i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

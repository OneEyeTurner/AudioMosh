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
    // verify.sh shoots the window when the line lands, so the line waits until the webview has painted.
    const painted = () => Promise.race([new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))), sleep(1000)]);
    const shown = async (line) => { await painted(); await report(line); await sleep(2500); };
    // An alien's SVG without its ids and Svelte's empty anchors, so two drawings of one alien compare equal.
    const norm = (svg) => svg.innerHTML.replace(/<!--.*?-->/g, "").replace(/ id="[^"]*"/g, "").replace(/url\(#[^)]*\)/g, "");
    const enlarged = (svg, tag) => {
      const c = svg.cloneNode(true);
      for (const el of c.querySelectorAll("[id]")) {
        const id = el.id + "-" + tag;
        for (const r of c.querySelectorAll(`[clip-path="url(#${el.id})"]`)) r.setAttribute("clip-path", `url(#${id})`);
        el.id = id;
      }
      c.setAttribute("class", c.getAttribute("class").replace(/mood-\w+/, "mood-idle"));
      c.setAttribute("width", "132"); c.setAttribute("height", "132");
      return c;
    };
    const strip = (svgs) => {
      const el = document.createElement("div");
      el.style.cssText = `position:fixed;inset:0;z-index:99999;display:grid;grid-template-columns:repeat(${Math.min(svgs.length, 4)},132px);place-content:center;gap:28px;background:#0b0d12`;
      el.append(...svgs);
      document.body.append(el);
      return el;
    };
    // The aliens' steps report what failed and go on, so a broken maker costs its own checks only,
    // not the room and the sound after them.
    let myAlien = null, oldAlien = null, lookInPlace2 = null;
    const settingsNow = async () => (await invoke("get_settings")).settings;
    const until = async (ok) => {
      let s = await settingsNow();
      for (let i = 0; i < 50 && !ok(s); i++) { await sleep(100); s = await settingsNow(); }
      return s;
    };
    try {
      await click("lobby-alien");
      await wait("avatar-maker", 10000);
      const heads = [...document.querySelectorAll('[data-testid^="look-tile-head-"]')];
      const headByte = heads.findLastIndex((r) => !r.checked);
      const head = heads[headByte];
      await click(head.dataset.testid);
      const hue = (+q("look-hue").value + 5) % (+q("look-hue").max + 1);
      await type("look-hue", String(hue));
      const skin = hue * 8 + +q("look-tone").value;
      let s = await until((s) => s.look[0] === headByte && s.look[11] === skin);
      await shown("MAKER tile=" + head.checked + " hue=" + (s.look[11] === skin) + " saved=" + (s.look[0] === headByte));
      q("look-hue").scrollIntoView({ block: "center" });
      await click("look-swatch-206");
      s = await until((s) => s.look[11] === 206);
      await shown("PICKER classic=" + (s.look[11] === 206) + " old=" + s.avatar.skin + " checked=" + q("look-swatch-206").checked);
      const name = "<b>Party</b> night";
      const kept = s.look.join(",");
      (await wait("saved-look-0")).scrollIntoView({ block: "center" });
      await click("saved-look-0");
      await click("saved-look-more-0");
      await click("saved-look-rename");
      await type("saved-look-rename-input", name);
      await click("saved-look-rename-yes");
      s = await until((s) => s.savedLooks[0]?.name === name);
      const slot = q("saved-look-0");
      await shown("SAVED kept=" + (s.savedLooks[0]?.look.join(",") === kept) + " name=" + (s.savedLooks[0]?.name === name) + " text=" + (slot.querySelector(".nm")?.textContent === name) + " markup=" + !!slot.querySelector(".nm b") + " focus=" + document.activeElement?.dataset.testid);
      // Eight aliens side by side: the preview after each Randomize, copied with its ids renamed.
      const copies = [];
      for (let i = 0; i < 8; i++) {
        await click("avatar-randomize");
        await sleep(250);
        copies.push(enlarged(q("avatar-preview").querySelector("svg"), "copy" + i));
      }
      await sleep(1500);
      lookInPlace2 = (await settingsNow()).look.join(",");
      (await wait("saved-look-1")).scrollIntoView({ block: "center" });
      await click("saved-look-1");
      await until((s) => s.savedLooks[1]?.look.join(",") === lookInPlace2);
      (await wait("saved-look-0")).scrollIntoView({ block: "center" });
      await click("saved-look-0");
      s = await until((s) => s.look.join(",") === kept);
      await shown("WORN look=" + (s.look.join(",") === kept) + " preview=" + (q("avatar-preview").dataset.look === kept) + " label=" + JSON.stringify(q("saved-look-0").getAttribute("aria-label")));
      myAlien = norm(q("avatar-preview").querySelector("svg"));
      oldAlien = norm(q("avatar-maker").querySelector(".old svg"));
      await report("ALIEN " + ["head", "eyes", "look", "mouth", "top", "extra", "skin", "backdrop"].map((f) => s.avatar[f]).join("/"));
      await report("LOOK " + s.look.join(","));
      await click("settings-close");
      const eight = strip(copies);
      await shown("ALIENS " + copies.length + " focus=" + document.activeElement?.dataset.testid);
      eight.remove();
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
    // A card ignores clicks for CLICK_GUARD_MS (400 ms) after the cards move, and this one just came.
    await sleep(500);
    knock.click();
    await openIn("crew-button", "member-1", 30000);
    await report("GUEST_JOINED");
    // The member list draws the app's alien as the maker did, and the CLI guest's default alien.
    // The app's share is on stage, so its alien wears a mark: read the alien, not the mark's layers.
    const drawn = (idx) => q("member-" + idx).querySelector(".avatar svg:not(.layer)");
    const colours = (svg) => svg.querySelector("path.head").getAttribute("fill") + "/" + svg.querySelector("g > circle").getAttribute("fill");
    try {
      for (let i = 0; i < 50 && norm(drawn(0)) !== myAlien; i++) await sleep(100);
      await report("ROOM_ALIENS mine=" + (norm(drawn(0)) === myAlien) + " old=" + (norm(drawn(0)) === oldAlien) + " guest=" + colours(drawn(1)));
    } catch (e) { await report("ROOM_ALIENS_FAIL " + String(e?.message ?? e)); }
    try {
      const plain = "0,1,1,0,1,0,0,0,0,0,0,200,200,200,200,200,200,200,200";
      const guestLook = async () => (await invoke("current_room")).room.members.find((m) => m.idx === 1)?.look.join(",");
      for (let i = 0; i < 50 && (await guestLook()) === plain; i++) await sleep(100);
      await sleep(300);
      const pair = strip([enlarged(drawn(0), "ada"), enlarged(drawn(1), "guest")]);
      await shown("FRIEND look=" + (await guestLook()) + " default=" + (colours(drawn(1)) === "#a3e635/#1e1b4b"));
      pair.remove();
    } catch (e) { await report("FRIEND_FAIL " + String(e?.message ?? e)); }
    try {
      if (lookInPlace2 === null) throw new Error("the maker kept no look in place 2");
      await click("temper-open");
      await click("temper-tab-looks");
      await click("saved-look-1");
      const s = await until((s) => s.look.join(",") === lookInPlace2);
      await sleep(300);
      const slots = q("temper-sheet").querySelectorAll('[data-testid^="saved-look-"]').length;
      await shown("LOOKS_TAB worn=" + (s.look.join(",") === lookInPlace2) + " slots=" + slots + " label=" + JSON.stringify(q("saved-look-1").getAttribute("aria-label")));
      await report("LOOK2 " + s.look.join(","));
      await click("temper-close");
      for (let i = 0; i < 20 && focusNow() !== "temper-open"; i++) await sleep(100);
      await report("LOOKS_CLOSED focus=" + focusNow());
    } catch (e) {
      await report("LOOKS_TAB_FAIL " + String(e?.message ?? e));
      if (q("temper-close")) await click("temper-close");
    }
    await sleep(5000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ rx: st.packetsReceived, tx: st.packetsSent, underruns: st.underruns }));
    const text = (id) => q(id)?.textContent.trim() ?? "none";
    const queueSeen = async () => {
      await openIn("queue-toggle", "queue-panel");
      const seen = "row=" + (q("source-1-255")?.querySelector(".via")?.textContent.trim() ?? "none") + " next=" + text("source-next-1-255") +
        " stage=" + !!q("stage-1-255") + " panel=" + document.querySelectorAll('[data-testid^="queue-entry-"]').length + " note=" + text("queue-note");
      await closeIn("queue-toggle");
      return seen;
    };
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

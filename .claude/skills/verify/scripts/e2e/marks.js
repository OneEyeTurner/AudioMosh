// N: on-stage marks. The app picks Party hat in Settings, Profile, the way the keyboard does: the
// focus on the checked card, then each next card focused and checked in turn, which is what an
// arrow key does in a radio group (a script cannot send a trusted key). The strip above the cards
// shows Party hat at the sizes friends see it. Then it hosts. A `mosh join --mark moon` guest shares
// a tone and the app puts it on stage: its row in Ready to play and the stage card's owner line draw
// the moon around the guest's alien, and the beat loop runs. Everyone here, a popover that opens
// one at a time, draws it too, and nothing on the app's own alien. In round robin the turn line's
// Now pill draws it, and Appearance's "Just the ring" turns it into the ring there. With Motion set
// to Reduced the marks hold their still pose and run nothing. Last, back in Open, a 0.4.0 guest,
// the last stable release's `mosh`, joins and takes the stage: it stays and wears the ring.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  // Every error the page throws, from the start: an effect that loops without end throws here, and
  // the page may stop updating after it, so the journey counts them.
  const errors = [];
  window.addEventListener("error", (e) => errors.push(String(e.message)));
  window.addEventListener("unhandledrejection", (e) => errors.push(String(e.reason?.message ?? e.reason)));
  const thrown = () => errors.length + (errors.length ? ` (${errors[0].slice(0, 120)})` : "");
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    const root = document.documentElement;
    // The beat values the moon on the guest's row reads, on its own element.
    const beatValue = (k) => rowMark(1)?.style.getPropertyValue(`--mk-${k}`).trim();
    const stageOf = async () => {
      const r = (await invoke("current_room")).room;
      return r.stage ? r.stage.member + ":" + r.stage.source : "none";
    };
    const saved = async () => (await invoke("get_settings")).settings;
    const running = (el) => document.getAnimations().filter((a) => a.playState === "running" && el.contains(a.effect?.target)).length;

    // 1. Settings, Profile: from the checked card to Party hat, one card at a time.
    await click("settings-button");
    await click("settings-tab-profile");
    const picker = await wait("mark-picker");
    const radios = [...picker.querySelectorAll('input[type="radio"]')];
    const first = radios.find((r) => r.checked);
    first.focus();
    const goal = radios.findIndex((r) => r.value === "partyHat");
    for (let i = radios.indexOf(first) + 1; i <= goal; i++) {
      radios[i].focus();
      radios[i].click();
      await sleep(150);
    }
    let s = await saved();
    for (let i = 0; i < 50 && s.stageMark !== "partyHat"; i++) { await sleep(100); s = await saved(); }
    for (let i = 0; i < 30 && q("mark-said")?.textContent !== "Saved: Party hat."; i++) await sleep(100);
    const picked = radios.find((r) => r.checked);
    picked.closest("label").scrollIntoView({ block: "center" });
    const dialog = q("settings");
    const frame = dialog.getBoundingClientRect();
    const inFrame = (el) => { const b = el.getBoundingClientRect(); return b.top >= frame.top && b.bottom <= frame.bottom && b.left >= frame.left && b.right <= frame.right; };
    const framed = [q("settings-close"), document.getElementById("settings-title"), document.getElementById("settings-heading")].every(inFrame);
    await report("PICKER first=" + first.value + " cards=" + radios.length + " checked=" + picked.value + " focus=" + document.activeElement?.dataset.testid +
      " said=" + q("mark-said")?.textContent + " saved=" + s.stageMark + " described=" + document.getElementById(picked.getAttribute("aria-describedby"))?.textContent.length +
      " framed=" + framed + " dialogScroll=" + dialog.scrollTop + " errors=" + thrown());
    await sleep(2500); // verify.sh screenshots n-picker

    // The strip above the cards: Party hat at 26, 20 and 16 px, where friends see it, then on the
    // rider of your saucer in the sky, a picture 96 px wide.
    const seen = q("mark-seen");
    seen.scrollIntoView({ block: "center" });
    const seenMarks = [...seen.querySelectorAll("figure")].map((f) => {
      const mark = f.querySelector('[data-testid="stage-mark"]');
      const drawn = f.dataset.size === "sky" ? f.querySelector(".pic") : mark?.querySelector(".alien");
      return f.dataset.size + ":" + mark?.dataset.mark + ":" + Math.round(drawn?.getBoundingClientRect().width ?? 0);
    });
    await report("SEEN mark=" + seen.dataset.mark + " sizes=" + seenMarks.join(",") + " where=" + [...seen.querySelectorAll("figcaption")].map((c) => c.textContent).join("|") +
      " hidden=" + seen.getAttribute("aria-hidden") + " framed=" + inFrame(seen) + " dialogScroll=" + dialog.scrollTop);
    await sleep(2500); // verify.sh screenshots n-seen
    await click("settings-close");

    // 2. Host; the moon guest's tone goes on stage.
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    await wait("stage-1-0", 60000);
    await click("stage-1-0");
    for (let i = 0; i < 100 && (await stageOf()) !== "1:0"; i++) await sleep(100);
    for (let i = 0; i < 100 && q("stage-card")?.dataset.state !== "playing"; i++) await sleep(100);
    // A member's first row in Ready to play, which shows with every popover closed, and its card in
    // Everyone here, which shows only while that popover is open.
    const rowMark = (m) => q(`source-${m}-0`)?.querySelector('[data-testid="stage-mark"]');
    const cardMark = (m) => q(`member-${m}`)?.querySelector('[data-testid="stage-mark"]');
    const ownerMark = () => q("stage-owner")?.querySelector('[data-testid="stage-mark"]');
    // How far the moon sits from the alien's centre, in alien widths: about 0.5 on its orbit, 0 when
    // its place never reached the page and it covers the alien's face.
    const orbit = (mark) => {
      const body = mark?.querySelector('svg.layer [data-css*="--mk-mc"] circle')?.getBoundingClientRect();
      const alien = mark?.querySelector(".alien")?.getBoundingClientRect();
      if (!body || !alien) return "none";
      const dx = body.x + body.width / 2 - (alien.x + alien.width / 2);
      const dy = body.y + body.height / 2 - (alien.y + alien.height / 2);
      return (Math.hypot(dx, dy) / alien.width).toFixed(2);
    };
    for (let i = 0; i < 100 && rowMark(1)?.dataset.mark !== "moon"; i++) await sleep(100);
    // The loop turns the plasma's spin every frame, whatever the song: two reads apart differ.
    const sp1 = beatValue("sp");
    await sleep(400);
    const sp2 = beatValue("sp");
    const moon = rowMark(1);
    await report("ROOM stage=" + (await stageOf()) + " state=" + q("stage-card")?.dataset.state + " row=" + moon?.dataset.mark + " owner=" + ownerMark()?.dataset.mark +
      " layers=" + moon?.querySelectorAll("svg.layer").length + " moons=" + moon?.querySelectorAll('svg.layer g[data-css*="--mk-mc"]').length + " orbit=" + orbit(moon) +
      " hidden=" + [...(moon?.querySelectorAll("svg.layer") ?? [])].every((l) => l.getAttribute("aria-hidden") === "true") +
      " still=" + (moon?.dataset.still !== undefined) + " loop=" + (sp1 !== "" && sp1 !== sp2) + " crew=" + q("crew-button")?.getAttribute("aria-expanded") +
      " crewMarks=" + (q("crew-button")?.querySelectorAll('[data-testid="stage-mark"]').length ?? -1));
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots n-room, with the sky on

    // N's other shots prove marks on the page, and the sky's saucers and bubbles fly over its rows
    // and lines: no pattern keeps them off a given mark, and reduced motion parks them on the rows
    // when the sky has no room. So from here N hides the sky layer and the bubbles, from this script
    // alone. Journey T proves the sky.
    const above = [q("sky"), document.querySelector(".talk")];
    for (const el of above) if (el) el.style.visibility = "hidden";
    await report("SKY hidden=" + above.map((el) => el && getComputedStyle(el).visibility === "hidden").join(","));

    // Everyone here: the guest's card wears the moon, the app's own alien, off stage, nothing.
    await openIn("crew-button", "member-1");
    for (let i = 0; i < 50 && cardMark(1)?.dataset.mark !== "moon"; i++) await sleep(100);
    const card = cardMark(1);
    await report("CREW row=" + card?.dataset.mark + " orbit=" + orbit(card) + " still=" + (card?.dataset.still !== undefined) + " me=" + (cardMark(0) ? cardMark(0).dataset.mark : "none") +
      " owner=" + ownerMark()?.dataset.mark);
    await sleep(2500); // verify.sh screenshots n-crew
    await closeIn("crew-button");

    // Round robin: the turn line's Now pill wears the mark of the member whose turn is on stage,
    // and the Next pill none. The guest is the only one with a source, so every turn is the moon's.
    const turnMark = (pill = "now") => q("rr-status")?.querySelector(`.${pill} [data-testid="stage-mark"]`);
    await clickIn("mode-chip", "mode-roundRobin");
    for (let i = 0; i < 150 && turnMark()?.dataset.mark !== "moon"; i++) await sleep(100);
    // The app's own alien fires at the mode chip it pressed: its shot fades before the screenshots.
    for (let i = 0; i < 80 && q("lasers")?.querySelector(".shot, .mark, .outline"); i++) await sleep(100);
    const turn = turnMark();
    await report("TURN mode=" + q("room-mode")?.dataset.mode + " stage=" + (await stageOf()) + " who=" + q("rr-status")?.querySelector(".now .nm")?.textContent +
      " turn=" + turn?.dataset.mark + " size=" + Math.round(turn?.querySelector(".alien")?.getBoundingClientRect().width ?? 0) + " orbit=" + orbit(turn) +
      " still=" + (turn?.dataset.still !== undefined) + " next=" + (turnMark("next") ? turnMark("next").dataset.mark : "none") + " row=" + rowMark(1)?.dataset.mark + " owner=" + ownerMark()?.dataset.mark);
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots n-turn
    const head = q("ready-list").querySelector(".head").getBoundingClientRect();
    await report("TURN_LINE card=" + [head.x, head.y, head.width, head.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    await sleep(2500); // verify.sh screenshots n-turn-line, cut down to Ready to play's head

    // Appearance, On-stage marks: Just the ring. Every other member's mark is the ring, the turn
    // line's too; then back to each member's pick.
    const othersMarks = async (value) => {
      await click("settings-button");
      await click("settings-tab-appearance");
      await click(`settings-othersMarks-${value}`);
      await click("settings-close");
    };
    await othersMarks("ring");
    for (let i = 0; i < 50 && turnMark()?.dataset.mark !== "ring"; i++) await sleep(100);
    const rings = "RING turn=" + turnMark()?.dataset.mark + " row=" + rowMark(1)?.dataset.mark + " owner=" + ownerMark()?.dataset.mark + " saved=" + (await saved()).othersMarks;
    await othersMarks("theirs");
    for (let i = 0; i < 50 && turnMark()?.dataset.mark !== "moon"; i++) await sleep(100);
    await report(rings + " back=" + turnMark()?.dataset.mark);

    // 3. Motion: Reduced. The marks on the row, the owner line and the turn line hold their still
    // pose and run no animation.
    await click("settings-button");
    await click("settings-tab-appearance");
    await click("settings-motion-reduce");
    await click("settings-close");
    for (let i = 0; i < 50 && root.dataset.motion !== "reduce"; i++) await sleep(100);
    await sleep(300);
    const mc1 = beatValue("mc");
    const sp3 = beatValue("sp");
    await sleep(500);
    const still = rowMark(1);
    await report("STILL motion=" + root.dataset.motion + " row=" + still?.dataset.mark + " still=" + (still?.dataset.still !== undefined) +
      " running=" + (still ? running(still) : -1) + " owner=" + (ownerMark() ? running(ownerMark()) : -1) +
      " turn=" + (turnMark() ? running(turnMark()) : -1) + " turnStill=" + (turnMark()?.dataset.still !== undefined) +
      " mc=" + mc1 + " orbit=" + orbit(still) + " held=" + (mc1 === beatValue("mc") && sp3 === beatValue("sp")));
    await sleep(2500); // verify.sh screenshots n-still
    await click("settings-button");
    await click("settings-tab-appearance");
    await click("settings-motion-full");
    await click("settings-close");
    for (let i = 0; i < 50 && root.dataset.motion !== "full"; i++) await sleep(100);

    // 4. Back in Open, a 0.4.0 guest joins and takes the stage.
    await clickIn("mode-chip", "mode-open");
    for (let i = 0; i < 50 && q("room-mode")?.dataset.mode !== "open"; i++) await sleep(100);
    await report("READY_OLD");
    await wait("stage-2-0", 60000);
    await click("stage-2-0");
    for (let i = 0; i < 100 && (await stageOf()) !== "2:0"; i++) await sleep(100);
    for (let i = 0; i < 100 && rowMark(2)?.dataset.mark !== "ring"; i++) await sleep(100);
    await sleep(3000);
    const ring = rowMark(2);
    const here = !!(await openIn("crew-button", "member-2").catch(() => null));
    await closeIn("crew-button");
    await report("OLD stage=" + (await stageOf()) + " here=" + here + " row=" + ring?.dataset.mark + " owner=" + ownerMark()?.dataset.mark +
      " moon=" + (rowMark(1) ? rowMark(1).dataset.mark : "none") + " still=" + (ring?.dataset.still !== undefined) + " errors=" + thrown());
    q("stage-card")?.closest(".body")?.scrollTo(0, 0);
    await sleep(2500); // verify.sh screenshots n-old
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

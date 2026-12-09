// Journey L: the app's temperament and feeling bubbles. Settings, Profile opens the temperament
// sheet, a preset sets the five traits and Escape gives focus back. The app hosts; cy, AudioMosh 0.4.0's
// `mosh`, sits in the room on `audiomosh/20`, then bo, a `mosh join` of this build, says words in a
// feeling. The status bar's button opens the sheet again to tint the bubbles, and the
// Everyone tab shows each member. The app's own words take the feeling the say box guesses, with
// the tint around them. Then reduced motion: the next bubble holds a still look and runs no
// animation. A member with nothing to play shows its alien, and so its bubbles, only in Everyone
// here, so the script opens that popover to read them. It never logs what a bubble says.
(async () => {
  async function until(fn, ms) {
    const end = Date.now() + ms;
    for (let v; Date.now() < end; await sleep(100)) if ((v = fn())) return v;
    throw new Error("timeout waiting for " + fn.toString().slice(6, 90));
  }
  const settings = async () => (await invoke("get_settings")).settings;
  async function saved(ok) {
    for (let i = 0; i < 50; i++) { const s = await settings(); if (ok(s)) return s; await sleep(100); }
    return settings();
  }
  const traits = (t) => [t.chatty, t.excitable, t.easy, t.party, t.sass].join(",");
  const open = (id) => !!q(id)?.open;
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1000);

    // Settings, Profile: the temperament row, then its sheet over Settings.
    await click("settings-button");
    await click("settings-tab-profile");
    const row = await wait("settings-temperament");
    row.scrollIntoView({ block: "center" });
    await report("ROW " + (row.textContent.includes("Tweak temperament") ? "button=true" : "button=false"));
    await sleep(1500);
    await click("settings-temper-open");
    await until(() => open("temper-sheet"), 5000);
    await click("temper-preset-hype");
    const hype = await saved((s) => traits(s.temperament) === "4,4,4,4,2");
    await report("PRESET traits=" + traits(hype.temperament) + " chatter=" + hype.chatter);
    await sleep(1500);
    // One step down on Party by the keyboard, as a slider takes it.
    const party = await wait("temper-trait-party");
    party.focus();
    party.value = "3";
    party.dispatchEvent(new Event("input", { bubbles: true }));
    party.dispatchEvent(new Event("change", { bubbles: true }));
    const stepped = await saved((s) => s.temperament.party === 3);
    await report("SLIDER party=" + stepped.temperament.party + " text=" + party.getAttribute("aria-valuetext"));
    // Escape on a modal dialog, as the browser does it: `cancel`, then close. A script cannot send
    // a trusted key.
    const sheet = q("temper-sheet");
    if (sheet.dispatchEvent(new Event("cancel", { cancelable: true })) && sheet.open) sheet.close();
    await until(() => !open("temper-sheet"), 5000);
    await sleep(200);
    await report("FOCUS " + document.activeElement?.dataset.testid);
    await click("settings-close");

    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    await openIn("crew-button", "member-0");
    // cy joins first, then bo, who says its words as it joins: watch for them from now.
    const theirs = until(() => q("bubble-2"), 60000).then((b) =>
      report("THEIRS feeling=" + b.dataset.feeling + " kind=" + b.dataset.kind));
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    await wait("member-2", 60000);
    const room = (await invoke("current_room")).room;
    await report("MEMBERS " + room.members.map((m) => m.idx + ":" + m.name).join(","));
    await theirs;
    await sleep(8000);

    // The status bar's button: the tint, then the Everyone tab.
    await click("temper-open");
    await until(() => open("temper-sheet"), 5000);
    await click("tint-finish-glow");
    await click("tint-color-pink");
    const tinted = await saved((s) => s.bubbleTint.finish === "glow" && s.bubbleTint.color === "pink");
    await report("TINT finish=" + tinted.bubbleTint.finish + " color=" + tinted.bubbleTint.color);
    await sleep(1500);
    await click("temper-tab-everyone");
    await sleep(400);
    const rows = [...q("temper-sheet").querySelectorAll('[data-testid^="temper-member-"]')];
    await report("EVERYONE rows=" + rows.length + " shared=" + rows.filter((r) => r.dataset.shared === "true").length);
    await sleep(1500);
    await click("temper-close");
    await until(() => !open("temper-sheet"), 5000);
    await report("CLOSED focus=" + document.activeElement?.dataset.testid);

    // The app's own words: the chip guesses, the bubble shows the feeling inside the tint.
    await type("say-input", "THIS IS A BANGER!!");
    await sleep(300);
    await report("CHIP " + q("feel-chip").dataset.feeling + " auto=" + q("feel-chip").textContent.includes("auto"));
    await click("say-send");
    const mine = await openIn("crew-button", "bubble-0", 5000);
    await report("MINE feeling=" + mine.dataset.feeling + " finish=" + mine.dataset.finish + " tint=" + mine.dataset.tint);
    await sleep(2500);
    await until(() => !q("bubble-0"), 9000);

    // Reduced motion, from Appearance: a still look, no animation.
    await click("settings-button");
    await click("settings-tab-appearance");
    await click("settings-motion-reduce");
    await saved((s) => s.motion === "reduce");
    await click("settings-close");
    await sleep(5500);
    await type("say-input", "huh?? which planet is this");
    await sleep(300);
    await click("say-send");
    const still = await openIn("crew-button", "bubble-0", 5000);
    await sleep(300);
    const moving = document.getAnimations().filter((a) => a.effect?.target && q("member-0").contains(a.effect.target)).length;
    await report("STILL feeling=" + still.dataset.feeling + " motion=" + document.documentElement.dataset.motion + " animations=" + moving);
    await sleep(2500);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

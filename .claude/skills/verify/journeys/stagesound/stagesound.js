// stagesound: the app is a guest in a Queue room that `mosh host` runs, and the member under test.
// run.sh starts this script twice, as PHASE "first" and then "again", on one identity and so one set of
// settings. The ticket sits in a private copy that run.sh deletes.
//
// first: join, set the stage level to 30% as a person does (the stage bar's speaker slider when it
//   shows, else Settings), then watch three songs take the stage in turn: ann's quiet one, bo's loud
//   one and cy's long one, each queued by a peer that run.sh starts after the line before it. The app
//   owns none of them. On cy's song it opens the Effects panel, picks Nightcore and reports what the
//   room shows. It leaves once the queue is empty.
// again: join on the same settings, read the level, and hear one more song, dee's, at 30%.
//
// run.sh takes the shots after EFFECTS and TRACK of the last song, which the script holds still.
const PHASE = "__PHASE__";
const SONG = "stagesound-";
const LEVEL = 30;
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "tester");
    await type("ticket-input", "__TICKET__");
    await click("join-button");
    await openIn("crew-button", "member-0", 30000);
    const room = async () => (await invoke("current_room")).room;
    const saved = async () => (await invoke("get_settings")).settings.stageLevel;
    // A person's drag: input events, then the change when the slider is let go.
    const drag = async (id, to) => {
      const e = q(id);
      e.focus();
      const from = Number(e.value);
      for (let i = 1; i <= 6; i++) {
        e.value = String(Math.round(from + ((to - from) * i) / 6));
        e.dispatchEvent(new Event("input", { bubbles: true }));
        await sleep(80);
      }
      e.dispatchEvent(new Event("change", { bubbles: true }));
    };
    const queued = async (n) => { for (let i = 0; i < 600 && (await room()).queue.length < n; i++) await sleep(100); };
    const queueEmpty = async () => { for (let i = 0; i < 600; i++) { if ((await room()).queue.length === 0) return true; await sleep(200); } return false; };
    const chip = () => q("stage-effects")?.querySelector("span[aria-hidden]")?.textContent.trim();
    const stagePct = () => q("stage-volume")?.querySelector(".pct")?.textContent.trim() ?? "none";
    // Reports each song of `names` once, as it takes the stage, with what the stage bar's slider
    // reads. The guest changes the effects of "fx", and holds the window still on `last`.
    const watch = async (names, last) => {
      const seen = new Set();
      for (let end = Date.now() + 240000; Date.now() < end && seen.size < names.length; await sleep(100)) {
        const r = await room();
        const np = r.nowPlaying;
        const name = np && names.find((n) => np.title === SONG + n);
        if (!name || seen.has(name)) continue;
        seen.add(name);
        for (let i = 0; i < 50 && !q("stage-volume-slider"); i++) await sleep(100);
        const slider = q("stage-volume-slider");
        if (name === last) { slider?.focus(); await sleep(300); }
        await report("TRACK title=" + np.title + " owner=" + (r.members[np.key.member]?.name ?? "?") + " slider=" + (slider?.value ?? "none") +
          " pct=" + stagePct() + " saved=" + (await saved()) + " canEffects=" + np.can.effects);
        if (name === "fx") {
          const button = !!(await wait("stage-effects-open", 5000));
          await click("stage-effects-open");
          await click("stage-fx-preset-nightcore");
          for (let i = 0; i < 50 && chip() !== "Nightcore"; i++) await sleep(100);
          let fx = (await room()).nowPlaying.effects;
          for (let i = 0; i < 50 && fx.speed === 100; i++) { await sleep(100); fx = (await room()).nowPlaying.effects; }
          const entry = (await room()).queue.find((e) => e.id === np.entry);
          await report("EFFECTS button=" + button + " mine=" + (np.key.member === r.me) + " chip=" + chip() + " speed=" + fx.speed + " entry=" + entry?.effects.speed +
            " pressed=" + q("stage-fx-preset-nightcore")?.getAttribute("aria-pressed") + " open=" + q("stage-effects-open").getAttribute("aria-expanded"));
          await holdForShot("stagesound-effects", 3500);
          await click("stage-effects-open");
        }
        if (name === last) await holdForShot("stagesound-level", 3500);
      }
      if (seen.size < names.length) throw new Error("only " + [...seen] + " took the stage");
    };

    await report("JOINED saved=" + (await saved()) + " stage-slider=" + !!q("stage-volume-slider"));
    if (PHASE === "first") {
      // No song is on stage yet, so the stage bar has no speaker and the Settings slider, which sets
      // the same level, is the one a person has.
      const via = q("stage-volume-slider") ? "stage" : "settings";
      if (via === "settings") {
        await click("settings-button");
        await click("settings-tab-audio");
        await wait("settings-volume", 5000);
      }
      const id = via === "settings" ? "settings-volume" : "stage-volume-slider";
      await drag(id, LEVEL);
      for (let i = 0; i < 80 && (await saved()) !== LEVEL; i++) await sleep(100);
      const shows = q(id).value;
      if (via === "settings") await click("settings-close");
      await report("LEVEL_SET via=" + via + " saved=" + (await saved()) + " slider=" + shows);
      const queuing = (async () => {
        for (const n of [1, 2, 3]) { await queued(n); await report("QUEUED " + n); }
      })();
      await watch(["quiet", "loud", "fx"], "");
      await queuing;
    } else {
      await click("settings-button");
      await click("settings-tab-audio");
      const shows = (await wait("settings-volume", 5000)).value;
      await click("settings-close");
      await report("RESTART saved=" + (await saved()) + " settings=" + shows);
      await watch(["after"], "after");
    }
    await queueEmpty();
    await sleep(1500);
    await report("DONE");
    await click("leave-button");
    await wait("name-input");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

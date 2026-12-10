// The app hosts, queues a WAV through the `enqueue_files` command, then switches to Queue mode.
// A `mosh join` peer queues one track, listens to the stage and records it. verify.sh replaces
// __TRACK__ with the generated WAV's path. Last, YouTube links: verify.sh points MOSH_E2E_TOOLS at
// a folder that stands in for the yt-dlp and Deno releases on GitHub, so "Enable YouTube links"
// runs the real download, checksum and signature checks with no network. Then the library:
// verify.sh replaces __LINK__ with a link to a WAV on a local server that counts its downloads, and
// __KEEP_LINK__ with a link to a short WAV on the same server, pasted with Save every download off.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // This link lets the guest straight in, so the run does not stop for a knock.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    // A folder and a missing file must come back as readable lines, not queue anything.
    const bad = await invoke("enqueue_files", { paths: ["/", "/no/such/file.wav"] });
    await report("BAD_FILES " + bad.length);
    const failed = await invoke("enqueue_files", { paths: ["__TRACK__", "__TRACK__", "__TRACK__"] });
    await report("QUEUED failed=" + failed.length);
    await wait("queue-count");
    const skipOutside = (await openIn("queue-toggle", "queue-skip")).disabled;
    await clickIn("mode-chip", "mode-queue");
    await openIn("queue-toggle", "queue-current", 20000);
    await report("SKIP outside=" + skipOutside + " queue=" + q("queue-skip").disabled);
    await report("ON_STAGE");
    await openIn("crew-button", "member-1", 30000);
    await report("GUEST_JOINED");
    // Owners take turns after the playing head, so the guest's track lands behind the host's next one.
    const queueNow = async () => (await invoke("current_room")).room.queue;
    // The line above the stage bar: the share of the song played (its fill), the time left it shows
    // in seconds, the heard length the owner's slider spans, and the stage card for verify.sh's crops.
    const played = () => Number(q("stage-line")?.querySelector(".fill")?.style.getPropertyValue("--f"));
    const leftS = () => { const m = /\u2212(\d+):(\d\d)/.exec(q("stage-left")?.textContent ?? ""); return m ? Number(m[1]) * 60 + Number(m[2]) : NaN; };
    const heardMs = () => Number(q("stage-seek")?.max);
    const cardAt = () => { const c = q("stage-card").getBoundingClientRect(); return "card=" + [c.x, c.y, c.width, c.height].map((v) => Math.round(v * devicePixelRatio)).join(","); };
    let queue = await queueNow();
    for (let i = 0; i < 100 && !queue.some((e) => e.owner === 1); i++) { await sleep(100); queue = await queueNow(); }
    await report("ORDER " + queue.map((e) => e.owner).join(","));
    {
      const [head, next, guest, last] = queue;
      const ownersNow = async () => (await queueNow()).map((e) => e.owner).join(",");
      const idsNow = async () => (await queueNow()).map((e) => e.id).join(",");
      const want = (ids) => ids.map((e) => e.id).join(",");
      const key = (el, k) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
      await openIn("queue-toggle", "queue-panel");
      const headGrip = !!q("queue-grip-" + head.id);
      const grip = await wait("queue-grip-" + guest.id);
      grip.focus();
      key(grip, " ");
      await sleep(150);
      const pressed = grip.getAttribute("aria-pressed");
      key(grip, "ArrowUp");
      await sleep(150);
      const said = q("queue-said")?.textContent.trim();
      key(grip, " ");
      for (let i = 0; i < 50 && (await ownersNow()) !== "0,1,0,0"; i++) await sleep(100);
      await report("MOVE head_grip=" + headGrip + " pressed=" + pressed + " said=" + said + " order=" + (await ownersNow()) +
        " ids=" + ((await idsNow()) === want([head, guest, next, last])));
      await invoke("room_intent", { intent: { kind: "moveQueued", id: head.id, to: last.id } });
      const refusal = () => [...document.querySelectorAll('[data-testid="toast"]')].find((x) => x.textContent.includes("stays where it is"));
      for (let i = 0; i < 50 && !refusal(); i++) await sleep(100);
      await report("MOVE_REFUSED toast=" + refusal()?.querySelector(".text")?.textContent.trim() + " order=" + (await ownersNow()));
      await report("MOVE_SHOWN");
      await holdForShot("c-move");
      const again = q("queue-grip-" + guest.id);
      again.focus();
      key(again, " ");
      await sleep(150);
      key(again, "ArrowDown");
      await sleep(150);
      key(again, " ");
      for (let i = 0; i < 50 && (await idsNow()) !== want(queue); i++) await sleep(100);
      await report("MOVE_BACK order=" + (await ownersNow()) + " ids=" + ((await idsNow()) === want(queue)));
    }
    // The host may remove anyone's entry.
    const theirs = queue.find((e) => e.owner === 1);
    const removeTheirs = theirs && (await openIn("queue-toggle", "queue-remove-" + theirs.id));
    removeTheirs?.click();
    for (let i = 0; i < 50 && theirs && q("queue-entry-" + theirs.id); i++) await sleep(100);
    await report("HOST_REMOVED button=" + !!removeTheirs + " gone=" + !(theirs && q("queue-entry-" + theirs.id)));
    // The shots show the stage playing, so wait for its first second of packets.
    for (let i = 0; i < 30 && q("stage-card").dataset.state !== "playing"; i++) await sleep(100);
    // The line runs: read 2 s apart, its fill grows by the time between and the time left counts
    // down. The owner's slider spans the track's heard length. verify.sh screenshots the card after
    // LINE_SHOWN, and checks that the guest prints the same length.
    await wait("stage-line", 10000);
    const first = (await queueNow())[0];
    const f1 = played(), l1 = leftS(), t1 = performance.now();
    await report("LINE_SHOWN " + cardAt());
    await sleep(2000);
    const f2 = played(), l2 = leftS(), dt = performance.now() - t1;
    const grew = (f2 - f1) * heardMs();
    await report("PROGRESS runs=" + (Math.abs(grew - dt) <= 500) + " counts=" + (l1 - l2 >= 1 && l1 - l2 <= 3) + " max=" + heardMs() +
      " heard=" + Math.floor((first.durationMs * 100) / first.effects.speed) + " seekable=" + q("stage-line").classList.contains("seekable") +
      " grew=" + Math.round(grew) + "ms/" + Math.round(dt) + "ms left=" + l1 + "s," + l2 + "s");
    // The owner seeks with the keyboard: ArrowRight on the slider moves the track 5 s on. The line
    // jumps at once, and the guest, still in the room, prints a `progress` line where it landed.
    const slider = q("stage-seek");
    slider.focus();
    const from = played() * heardMs();
    slider.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
    await sleep(150);
    const jump = played() * heardMs() - from;
    slider.blur();
    await report("SEEK key=ArrowRight jumped=" + (Math.abs(jump - 5000) <= 600) + " jump=" + Math.round(jump) + "ms to=" + Math.round(from + 5000));
    await sleep(1500);
    // Loop the track on stage from the stage bar, then set the next entry to play 3 times with
    // Play again. Each press waits for the room, which counts from the repeat it last showed.
    // Looping changes the room, so the host fires the app's own alien at the loop button.
    await report("LASER_ARM");
    await sleep(800);
    await click("stage-loop");
    for (let i = 0; i < 50 && (await queueNow())[0].repeat.kind !== "loop"; i++) await sleep(100);
    await report("LOOP pressed=" + q("stage-loop").getAttribute("aria-pressed") + " head=" + (await queueNow())[0].repeat.kind);
    const sky = (part) => q("lasers")?.querySelector(part);
    for (let i = 0; i < 60 && !sky(".shot, .mark"); i++) await sleep(50);
    await report("LASER_SHOWN fired=" + !!sky(".shot, .mark") + " type=" + (sky(".shot")?.dataset.type ?? "-") + " impact=" + (sky(".mark")?.dataset.impact ?? "-"));
    await sleep(1500);
    const next = (await queueNow())[1];
    for (const chip of ["×2", "×3"]) {
      await clickIn("queue-toggle", "queue-again-" + next.id);
      for (let i = 0; i < 50 && q("queue-repeat-" + next.id)?.textContent.trim() !== chip; i++) await sleep(100);
    }
    await report("AGAIN chip=" + q("queue-repeat-" + next.id)?.textContent.trim() + " fewer=" + (!!q("queue-fewer-" + next.id) && q("queue-fewer-" + next.id).getAttribute("aria-disabled") !== "true"));
    // verify.sh screenshots the window after each of these lines: the stage bar, then the queue
    // entry, which sits below the fold. Then the room scrolls back to the top for c-queue.
    await report("REPEAT_SHOWN");
    await sleep(2500);
    q("queue-entry-" + next.id).scrollIntoView({ block: "center" });
    await report("AGAIN_SHOWN");
    await sleep(2500);
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    await sleep(1500);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ tx: st.packetsSent, underruns: st.underruns }));
    await report("UI stage=" + q("stage-card").dataset.state + " queue-share=" + (q("my-share-255") ? "shown" : "hidden"));
    await report("READY");
    for (let i = 0; i < 300 && crewCount() > 1; i++) await sleep(100);
    // Two presses before the next state arrives both name the same head, as when two members press
    // Skip at once. The host skips that track once, though it loops: Skip ends it, repeats and all.
    const skip = await openIn("queue-toggle", "queue-skip");
    skip.click();
    skip.click();
    await sleep(1500);
    await report("SKIPPED left=" + (await queueNow()).length);
    // The scrubber on the next track: the keyboard on the slider opens the line, the pointer aims
    // across it and the bubble names the time under it, then a click back at 30% seeks there.
    // verify.sh records the card from SCRUB_START and screenshots it after SCRUB.
    const scrub = await wait("stage-seek");
    await report("SCRUB_START " + cardAt());
    await sleep(500);
    scrub.focus();
    const rail = scrub.parentElement.getBoundingClientRect();
    const aim = (p) => q("stage-line").dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: rail.left + p * rail.width, clientY: rail.top + rail.height / 2 }));
    // 61.25% of 40 s is 24.5 s, half a second from either whole second, so a pixel either way reads the same.
    for (let p = 0.1; p < 0.6; p += 0.05) { aim(p); await sleep(80); }
    aim(0.6125);
    await sleep(200);
    const track = q("stage-line").querySelector(".track");
    await report("SCRUB aiming=" + q("stage-line").classList.contains("aiming") + " open=" + getComputedStyle(track).height +
      " thumb=" + getComputedStyle(q("stage-line").querySelector(".thumb")).opacity + " bubble=" + q("stage-line").querySelector(".bubble").textContent.trim() +
      " left=" + q("stage-left").textContent.trim());
    await sleep(2000);
    for (let p = 0.55; p > 0.3; p -= 0.05) { aim(p); await sleep(60); }
    const to = Math.round((0.3 * heardMs()) / 1000) * 1000;
    aim(to / heardMs());
    // A click on the line is the range input's input, then change, at that point.
    scrub.value = String(to);
    scrub.dispatchEvent(new Event("input", { bubbles: true }));
    scrub.dispatchEvent(new Event("change", { bubbles: true }));
    await sleep(800);
    q("stage-line").dispatchEvent(new PointerEvent("pointerleave"));
    scrub.blur();
    await sleep(100); // Svelte draws the change on the next microtask
    const landed = played() * heardMs();
    await report("SCRUB_SEEK landed=" + (Math.abs(landed - to) <= 1500) + " to=" + to + " line=" + Math.round(landed) + " aiming=" + q("stage-line").classList.contains("aiming"));
    // Effects, once the guest has left with its recording, so its 660 Hz check hears none: the
    // Nightcore preset on the track on stage from the stage bar, its pitch set apart from its
    // speed, then Slowed + reverb on the next entry from its row. verify.sh screenshots each.
    // The stage chip holds its words for a screen reader too; the queue chip is all visible text.
    const chip = (id) => (id === "stage-effects" ? q(id)?.querySelector("span[aria-hidden]") : q(id))?.textContent.trim();
    // The speed changes mid-song, so the line keeps its place while its length becomes 100/125 of
    // what it was. A sampler watches the fill every 50 ms for a jump until the length changes. The
    // time left over the share still to play is the length it counts against, before and after.
    const was = { f: played(), left: leftS(), max: heardMs() };
    // An abort signal, not a `let` flag: WebKitGTK 2.52's DFG JIT can keep reading the flag as true.
    const sampling = new AbortController();
    let step = 0;
    const sampler = (async () => {
      for (let prev = was.f; !sampling.signal.aborted; await sleep(50)) {
        const f = played();
        if (Number.isNaN(f)) continue;
        step = Math.max(step, Math.abs(f - prev));
        prev = f;
      }
    })();
    await click("stage-effects-open");
    await click("stage-fx-preset-nightcore");
    for (let i = 0; i < 50 && chip("stage-effects") !== "Nightcore"; i++) await sleep(100);
    for (let i = 0; i < 50 && heardMs() === was.max; i++) await sleep(100);
    await sleep(300);
    sampling.abort();
    await sampler;
    const now = { f: played(), left: leftS(), max: heardMs() };
    const fits = (s) => Math.abs(s.left / (1 - s.f) - s.max / 1000) <= 3;
    await report("SPEED kept=" + (step <= 0.03) + " length=" + was.max + "," + now.max + " fits=" + (fits(was) && fits(now)) +
      " played=" + was.f.toFixed(3) + "," + now.f.toFixed(3) + " step=" + step.toFixed(3) + " left=" + was.left + "s," + now.left + "s");
    const head = (await queueNow())[0];
    await report("STAGE_FX chip=" + chip("stage-effects") + " speed=" + head.effects.speed + " pressed=" + q("stage-fx-preset-nightcore")?.getAttribute("aria-pressed") + " open=" + q("stage-effects-open").getAttribute("aria-expanded"));
    await sleep(2500);
    // The chip's tip, which every member sees: a click on the chip opens it. The panel closes first
    // so verify.sh's screenshot after FX_TIP shows the tip alone, then opens again for the pitch.
    await click("stage-effects-open");
    await click("stage-effects");
    const tip = q("stage-fx-tip");
    for (let i = 0; i < 10 && getComputedStyle(tip).opacity !== "1"; i++) await sleep(100);
    const cells = [...tip.querySelectorAll(".rows > span")].map((s) => s.textContent.trim());
    const tipRows = cells.filter((_, i) => i % 2 === 0).map((name, i) => name + " " + cells[2 * i + 1]);
    await report("FX_TIP shown=" + (getComputedStyle(tip).opacity === "1") + " preset=" + tip.querySelector("b")?.textContent.trim() + " rows=" + tipRows.join(",") + " " + cardAt());
    await sleep(2500);
    await click("stage-effects");
    await click("stage-effects-open");
    // The pitch apart from the speed: untick "Pitch moves with speed", then raise the pitch 2
    // semitones as a slider let go of there would.
    await click("stage-fx-pitch-follows");
    for (let i = 0; i < 50 && (await queueNow())[0].effects.pitch !== 0; i++) await sleep(100);
    const pitch = q("stage-fx-pitch");
    pitch.value = "2";
    pitch.dispatchEvent(new Event("input", { bubbles: true }));
    pitch.dispatchEvent(new Event("change", { bubbles: true }));
    for (let i = 0; i < 50 && chip("stage-effects") !== "125% · pitch +2"; i++) await sleep(100);
    const apart = (await queueNow())[0].effects;
    await report("PITCH_FX chip=" + chip("stage-effects") + " effects=" + [apart.speed, apart.pitch].join(",") + " follows=" + q("stage-fx-pitch-follows").checked);
    await sleep(2500);
    await click("stage-effects-open");
    const later = (await queueNow())[1];
    await clickIn("queue-toggle", "queue-fx-" + later.id);
    await click("queue-fx-panel-" + later.id + "-preset-slowed-reverb");
    for (let i = 0; i < 50 && chip("queue-effects-" + later.id) !== "Slowed + reverb"; i++) await sleep(100);
    q("queue-fx-panel-" + later.id).scrollIntoView({ block: "center" });
    const fx = (await queueNow())[1].effects;
    await report("QUEUE_FX chip=" + chip("queue-effects-" + later.id) + " effects=" + [fx.speed, fx.bassDb, fx.reverb].join(","));
    await sleep(2500);
    await click("queue-fx-" + later.id);
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    let removed = 0;
    for (let e; removed < 5 && (e = document.querySelector('[data-testid^="queue-remove-"]')); removed++) { e.click(); await sleep(500); }
    await report("REMOVABLE " + removed);
    await wait("queue-empty", 10000);
    await report("REMOVED focus=" + document.activeElement?.id);
    // Queue mode with an empty queue: a live share holds the stage until someone queues a song.
    // The app shares a tone, the stage card says so, a queued song takes the stage back, and its
    // removal gives the stage to the share again. Bounded waits, so a build without the rule still
    // runs on and shows its empty stage.
    const stageOf = async () => {
      const r = (await invoke("current_room")).room;
      return r.stage ? r.stage.member + ":" + r.stage.source : "none";
    };
    const noteOf = () => q("stage-queue-note")?.textContent.trim() ?? "none";
    // The stage comes from the room watch, the card from a later room://state event, so wait for
    // both: the stage to reach `stage` and the note to pass `ok`.
    const settle = async (stage, ok) => {
      for (let i = 0; i < 100 && ((await stageOf()) !== stage || !ok(noteOf())); i++) await sleep(100);
    };
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "523");
    await click("share-submit");
    await openIn("audio-toggle", "my-share-0", 10000);
    for (let i = 0; i < 50 && !q("stage-queue-note"); i++) await sleep(100);
    for (let i = 0; i < 30 && q("stage-card").dataset.state !== "playing"; i++) await sleep(100);
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    // verify.sh screenshots the window after FALLBACK and after QUEUE_BACK.
    await report("FALLBACK mode=" + (await invoke("current_room")).room.mode.kind + " stage=" + (await stageOf()) + " state=" + q("stage-card").dataset.state + " note=" + noteOf());
    await sleep(2500);
    // Before the head plays, the card says "until the next song starts", so wait for no note.
    const again = await invoke("enqueue_files", { paths: ["__TRACK__"] });
    await settle("0:255", (n) => n === "none");
    // The song is the queue's last, so the share it took the stage from plays next.
    const shareState = () => q("source-0-0")?.querySelector(".state")?.textContent.trim() || "none";
    for (let i = 0; i < 30 && shareState() !== "Next"; i++) await sleep(100);
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    await report("QUEUE_BACK failed=" + again.length + " stage=" + (await stageOf()) + " note=" + noteOf() + " share=" + shareState());
    await sleep(2500);
    // A second song means the share no longer plays next, so its row leaves the list for the dashed card at the end.
    const extra = await invoke("enqueue_files", { paths: ["__TRACK__"] });
    for (let i = 0; i < 50 && !(extra.length === 0 && q("waiting-card")); i++) await sleep(100);
    await closeIn("audio-toggle");
    q("waiting-card")?.scrollIntoView({ block: "center" });
    await sleep(300);
    const card = q("waiting-card");
    await report("WAITING title=" + card?.querySelector("h3")?.textContent.trim() + " items=" + (card?.querySelectorAll('[data-testid^="waiting-"]').length ?? 0) +
      " who=" + card?.querySelector(".name")?.textContent.trim() + " row=" + !!q("source-0-0"));
    await sleep(2500); // verify.sh screenshots c-waiting
    for (let el = q("stage-card"); el; el = el.parentElement) el.scrollTop = 0;
    // The open mode chip groups the modes.
    q("mode-chip").click();
    await wait("mode-group-one");
    const names = (id) => [...q("mode-group-" + id).querySelectorAll("button")].map((b) => b.getAttribute("aria-label")).join(",");
    await report("MENU groups=" + [...document.querySelectorAll('[data-testid^="mode-group-"]')].map((g) => document.getElementById(g.getAttribute("aria-labelledby")).textContent.trim()).join("|") +
      " one=" + names("one") + " all=" + names("all") + " options=" + document.querySelectorAll("#mode-pop button").length +
      " pressed=" + document.querySelector('#mode-pop button[aria-pressed="true"]')?.getAttribute("aria-label"));
    await sleep(2500); // verify.sh screenshots c-menu
    q("mode-chip").click();
    await sleep(300);
    const second = (await queueNow())[1];
    if (second) (await openIn("queue-toggle", "queue-remove-" + second.id)).click();
    for (let i = 0; i < 30 && (await queueNow()).length > 1; i++) await sleep(100);
    const playing = (await queueNow())[0];
    if (playing) (await openIn("queue-toggle", "queue-remove-" + playing.id)).click();
    await settle("0:0", (n) => n !== "none");
    await report("SHARE_BACK stage=" + (await stageOf()) + " note=" + noteOf());
    const before = noteOf();
    await clickIn("audio-toggle", "stop-share-0");
    const live = () => !!q("audio-toggle");
    for (let i = 0; i < 50 && live(); i++) await sleep(100);
    await settle("none", (n) => n !== before);
    await report("SHARE_STOPPED live=" + live() + " stage=" + (await stageOf()) + " note=" + noteOf());
    // verify.sh screenshots the window after each YT_ line, so each one waits for that.
    const shown = async (line) => { await report(line); await sleep(2500); };
    q("queue-link-input").focus();
    const optin = await wait("youtube-enable");
    optin.scrollIntoView({ block: "center" });
    const hint = q("queue-link-ytdlp");
    await shown("YT_OFFER notice=" + !!q("youtube-notice") + " commands=" + !!hint + " open=" + hint?.open);
    await click("youtube-enable");
    await wait("youtube-on", 30000);
    await sleep(300); // focus moves to the paste box once the button's block is gone
    const tools = await invoke("tools_status");
    q("queue-link-input").scrollIntoView({ block: "center" });
    await shown("YT_ON offer=" + !!q("youtube-optin") + " ytdlp=" + tools.ytdlp + " versions=" + tools.managed?.ytdlp + "," + tools.managed?.deno + " focus=" + document.activeElement?.id);
    // Search: words in the link box, with YouTube links on. verify.sh names a script in
    // MOSH_FAKE_YTDLP that answers in place of the installed fake, and the thumbnails come from the
    // tools folder, so nothing reaches YouTube.
    {
      const box = q("queue-link-input");
      const options = () => [...document.querySelectorAll('[data-testid^="queue-search-option-"]')];
      const rowText = (o) => [...o.querySelectorAll("bdi, .num")].map((e) => e.textContent.trim()).join(" / ");
      const key = async (k) => { box.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true })); await sleep(200); };
      const said = () => document.getElementById("queue-link-status").textContent.replace(/\s+/g, " ").trim();
      const at = () => (box.getAttribute("aria-activedescendant") ?? "none").replace("queue-search-option-", "");
      const pics = () => [...q("queue-search-results").querySelectorAll("img")].map((i) => i.getAttribute("src") ?? "");
      const drawn = () => pics().filter((src) => src.startsWith("data:image/jpeg;base64,")).length;
      const typedAt = performance.now();
      await type("queue-link-input", "night drive");
      await wait("queue-search-option-0", 10000);
      const paused = performance.now() - typedAt >= 500;
      for (let i = 0; i < 50 && drawn() < 2; i++) await sleep(100);
      q("queue-search-results").scrollIntoView({ block: "center" });
      const found = "SEARCH count=" + options().length + " role=" + box.getAttribute("role") + " expanded=" + box.getAttribute("aria-expanded") +
        " controls=" + (box.getAttribute("aria-controls") === q("queue-search-results").id) + " list=" + q("queue-search-results").getAttribute("role") +
        " paused=" + paused + " thumbs=" + drawn() + " remote=" + pics().filter((src) => !src.startsWith("data:")).length + " button=" + q("queue-link-add").textContent.trim() +
        " marked=" + options().filter((o) => o.getAttribute("aria-selected") === "true").length + " said=" + said() + " rows=" + options().map(rowText).join(" | ");
      // The arrow keys walk the three results. The shot shows the first one marked. The third is
      // live: Enter on it queues nothing and says why.
      const walk = [];
      await key("ArrowDown"); walk.push(at());
      await shown(found);
      for (let i = 0; i < 2; i++) { await key("ArrowDown"); walk.push(at()); }
      const marked = options().filter((o) => o.getAttribute("aria-selected") === "true").map((o) => o.id.replace("queue-search-option-", "")).join(",");
      const liveOff = options()[2]?.getAttribute("aria-disabled");
      await key("Enter");
      await sleep(500);
      await report("SEARCH_KEYS walk=" + walk.join(",") + " marked=" + marked + " live=" + liveOff + " queued=" + (await queueNow()).length + " error=" + (q("queue-link-error")?.textContent.trim() ?? "none"));
      // One more ArrowDown wraps to the first result, and Enter queues it as a pasted link is queued.
      await key("ArrowDown");
      const wrapped = at();
      await key("Enter");
      for (let i = 0; i < 150 && (await queueNow()).length === 0; i++) await sleep(100);
      const got = (await queueNow())[0];
      await report("SEARCH_PICK wrapped=" + wrapped + " queued=" + got?.title + " text=" + JSON.stringify(box.value) + " list=" + !!q("queue-search-results") + " focus=" + document.activeElement?.id);
      if (got) (await openIn("queue-toggle", "queue-remove-" + got.id)).click();
      for (let i = 0; i < 50 && (await queueNow()).length > 0; i++) await sleep(100);
      await closeIn("queue-toggle");
      // Words that look like an option stay words. Enter searches at once, and Escape closes the list
      // and keeps the words.
      await type("queue-link-input", "--exec touch pwned");
      await key("Enter");
      await wait("queue-search-option-0", 10000);
      await key("Escape");
      await report("SEARCH_ESC expanded=" + box.getAttribute("aria-expanded") + " list=" + !!q("queue-search-results") + " text=" + box.value + " queue=" + (await queueNow()).length);
      await type("queue-link-input", "");
    }
    await click("settings-button");
    await click("settings-tab-library");
    const section = await wait("youtube-settings");
    await wait("youtube-ytdlp-version");
    section.scrollIntoView({ block: "center" });
    await shown("YT_SETTINGS ytdlp=" + q("youtube-ytdlp-version").textContent + " deno=" + q("youtube-deno-version").textContent);
    await click("youtube-update");
    for (let i = 0; i < 100 && !q("youtube-result").textContent.trim(); i++) await sleep(100);
    await report("YT_UPDATE " + q("youtube-result").textContent.trim());
    await click("youtube-remove");
    await click("youtube-remove-confirm");
    for (let i = 0; i < 100 && q("youtube-settings").dataset.installed !== "false"; i++) await sleep(100);
    await report("YT_REMOVED installed=" + q("youtube-settings").dataset.installed + " left=" + (await invoke("tools_status")).managed);
    await click("settings-close");
    q("queue-link-input").focus();
    await wait("youtube-enable");
    await report("YT_OFFER_AGAIN");
    // The Keep button. Save every download is still off, so the pasted song is a temporary
    // download. It plays at once, so its row and the stage bar both offer Keep. Keep in the stage
    // bar copies it into the library, and both say Kept.
    const queueSize = async () => (await queueNow()).length;
    await type("queue-link-input", "__KEEP_LINK__");
    await click("queue-link-add");
    for (let i = 0; i < 300 && (await queueSize()) === 0; i++) await sleep(100);
    const mine = (await queueNow())[0];
    const keepFirst = (await openIn("queue-toggle", "queue-keep-" + mine.id, 10000)).dataset.state;
    await closeIn("queue-toggle");
    const stageFirst = (await wait("stage-keep", 10000)).dataset.state;
    q("stage-card").scrollIntoView({ block: "center" });
    await click("stage-keep");
    for (let i = 0; i < 100 && q("stage-keep")?.dataset.state !== "kept"; i++) await sleep(100);
    const pressed = (b) => "state=" + b?.dataset.state + " pressed=" + b?.getAttribute("aria-pressed") + " disabled=" + b?.getAttribute("aria-disabled");
    await shown("STAGE_KEEP first=" + stageFirst + " " + pressed(q("stage-keep")) + " " + cardAt());
    await openIn("queue-toggle", "queue-keep-" + mine.id);
    q("queue-panel").scrollIntoView({ block: "center" });
    await shown("KEEP_PRESSED first=" + keepFirst + " " + pressed(q("queue-keep-" + mine.id)));
    // The song ends and leaves the queue. The library holds it, its file there.
    for (let i = 0; i < 300 && (await queueSize()) > 0; i++) await sleep(100);
    const held = (await invoke("library_list")).entries;
    const copy = held.find((e) => e.kind === "download");
    await report("KEEP_LISTED left=" + (await queueSize()) + " entries=" + held.length + " file=" + (copy && !copy.missing && copy.bytes > 0));
    // Queue it from the Library panel: it plays like any saved download.
    await click("library-button");
    await click("library-queue-" + copy.id);
    for (let i = 0; i < 50 && (await queueSize()) === 0; i++) await sleep(100);
    await click("library-close");
    await report("KEEP_REQUEUED queued=" + (await queueSize()) + " stage=" + (await stageOf()));
    await openIn("queue-toggle", "queue-panel");
    // Empty the queue, so nothing holds the file, then remove the entry: the checks below expect
    // an empty library.
    for (let n = 0, e; n < 10 && (e = document.querySelector('[data-testid^="queue-remove-"]')); n++) { e.click(); await sleep(500); }
    await wait("queue-empty", 10000);
    await click("library-button");
    await click("library-remove-" + copy.id);
    await click("library-remove-confirm-" + copy.id);
    for (let i = 0; i < 50 && q("library-entry-" + copy.id); i++) await sleep(100);
    await click("library-close");
    await report("KEEP_CLEARED queue=" + (await queueSize()) + " library=" + (await invoke("library_list")).entries.length);
    // The library. Saving downloads is off until the user turns it on in Settings.
    // Library's footer link opens Settings on Library, with the focus on Save every download.
    await click("library-button");
    await click("library-settings-link");
    await wait("settings");
    await sleep(500);
    await report("LIB_KEEP_OPEN tab=" + document.querySelector("[role=tab][aria-selected=true]")?.dataset.testid + " focus=" + document.activeElement?.dataset.testid);
    const keep = await wait("library-keep");
    keep.scrollIntoView({ block: "center" });
    const keepBefore = keep.checked;
    keep.click();
    const kept = async () => (await invoke("get_settings")).settings.keepDownloads;
    for (let i = 0; i < 50 && !(await kept()); i++) await sleep(100);
    q("library-cap").scrollIntoView({ block: "center" });
    await report("LIB_KEEP before=" + keepBefore + " after=" + (await kept()));
    await sleep(2500); // verify.sh screenshots the Library section after LIB_KEEP
    await click("settings-close");
    // A pasted link to a file on a local server: verify.sh counts the server's GETs.
    const paste = async () => {
      const before = (await queueNow()).length;
      await type("queue-link-input", "__LINK__");
      await click("queue-link-add");
      for (let i = 0; i < 300 && (await queueNow()).length === before; i++) await sleep(100);
      return (await queueNow()).length - before;
    };
    // Save every download is on, so the new row says Kept.
    const pasted = await paste();
    const row = (await queueNow()).at(-1);
    await openIn("queue-toggle", "queue-panel");
    for (let i = 0; i < 50 && q("queue-keep-" + row?.id)?.dataset.state !== "kept"; i++) await sleep(100);
    await report("LIB_LINK queued=" + pasted + " keep=" + q("queue-keep-" + row?.id)?.dataset.state);
    // A local file is listed where it is. A folder and a missing file are refused.
    const added = await invoke("library_add_files", { paths: ["__TRACK__", "/", "/no/such/file.wav"] });
    const entries = added.library.entries;
    const dl = entries.find((e) => e.kind === "download");
    const local = entries.find((e) => e.kind === "local");
    await report("LIB_ADD failed=" + added.failed.length + " entries=" + entries.length + " download=" + (dl?.bytes > 0) + " local=" + local?.fileName);
    await click("library-button");
    await wait("library-entry-" + dl.id);
    await wait("library-entry-" + local.id);
    const sizes = [dl, local].map((e) => q("library-size-" + e.id).textContent.trim());
    // A row counts as shown only with real height inside the table's visible box, so a panel whose
    // list collapses (a WebKitGTK flex quirk once did) fails while the rows are still in the DOM.
    const box = q("library-table").parentElement.getBoundingClientRect();
    const rows = [...document.querySelectorAll('[data-testid^="library-entry-"]')];
    const visible = rows.filter((r) => { const b = r.getBoundingClientRect(); return b.height > 0 && b.top >= box.top - 1 && b.bottom <= box.bottom + 1; }).length;
    await report("LIB_PANEL rows=" + rows.length + " shown=" + visible + " summary=" + q("library-summary").textContent.trim() + " sizes=" + sizes.join(","));
    await sleep(2500); // verify.sh screenshots the panel after LIB_PANEL
    // Queue the saved download from the panel, then paste its link again: neither downloads.
    const inQueue = (await queueNow()).length;
    await click("library-queue-" + dl.id);
    for (let i = 0; i < 50 && (await queueNow()).length === inQueue; i++) await sleep(100);
    await click("library-close");
    const pastedAgain = await paste();
    await openIn("queue-toggle", "queue-panel");
    q("queue-panel").scrollIntoView({ block: "center" });
    await report("LIB_AGAIN queued=" + ((await queueNow()).length - inQueue) + " pasted=" + pastedAgain);
    await sleep(2500); // verify.sh screenshots the queue after LIB_AGAIN
    // Empty the queue, so nothing holds the saved file, then remove both entries.
    for (let n = 0, e; n < 10 && (e = document.querySelector('[data-testid^="queue-remove-"]')); n++) { e.click(); await sleep(500); }
    await wait("queue-empty", 10000);
    await click("library-button");
    for (const e of [dl, local]) {
      await click("library-remove-" + e.id);
      if (e.kind === "download") await click("library-remove-confirm-" + e.id); // a local file goes at once
      for (let i = 0; i < 50 && q("library-entry-" + e.id); i++) await sleep(100);
    }
    await wait("library-empty");
    await report("LIB_REMOVED left=" + (await invoke("library_list")).entries.length + " summary=" + q("library-summary").textContent.trim());
    await click("library-close");
    {
      // bo is a `mosh join` that verify.sh starts after SEAT_ARM. It types each `BO` line's command on bo's stdin.
      await clickIn("mode-chip", "mode-multi");
      await report("SEAT_ARM");
      const tiles = () => [...document.querySelectorAll("[data-seat]")];
      const marks = () => [...(q("lasers")?.querySelectorAll(".mark") ?? [])];
      const scorch = async (before) => {
        for (let i = 0; i < 100; i++) {
          const m = marks().find((x) => !before.includes(x));
          const at = /translate\(([-\d.]+)[ ,]+([-\d.]+)\)/.exec(m?.getAttribute("transform") ?? "");
          if (at) return { x: Number(at[1]), y: Number(at[2]) };
          await sleep(50);
        }
        return null;
      };
      const inside = (p, r) => !!p && p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom;
      const heard = async (words) => {
        for (let i = 0; i < 100 && !q("laser-said")?.textContent.includes(words); i++) await sleep(50);
        return JSON.stringify(q("laser-said")?.textContent.trim() ?? "");
      };
      const shotShown = async () => { for (let i = 0; i < 60 && !q("lasers")?.querySelector(".shot"); i++) await sleep(50); return !!q("lasers")?.querySelector(".shot"); };
      // Where the newest beam started, and whether that is on `el`, padded by `pad` px. A saucer drifts
      // while it flies, so its box grows by 30 px for the time between the launch and this read.
      const from = () => {
        const at = /^(-?\d+),(-?\d+)$/.exec([...(q("lasers")?.querySelectorAll(".shot") ?? [])].pop()?.dataset.from ?? "");
        return at && { x: Number(at[1]), y: Number(at[2]) };
      };
      const onEl = (el, pad) => {
        const p = from(), r = el?.getBoundingClientRect();
        return !!p && !!r && inside(p, { left: r.left - pad, right: r.right + pad, top: r.top - pad, bottom: r.bottom + pad });
      };
      const saucerOf = (idx) => document.querySelector('[data-saucer][data-alien="' + idx + '"]');
      const at = () => { const p = from(); return "at=" + (p ? p.x + "," + p.y : "none"); };
      const fromSaucer = (idx) => "saucer=" + onEl(saucerOf(idx), 30) + " " + at();
      const mid = (el) => { const r = el.getBoundingClientRect(); return { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }; };
      for (let i = 0; i < 600 && tiles().length < 1; i++) await sleep(100);
      const boIdx = (await invoke("current_room")).room.members.find((m) => m.name === "bo")?.idx;
      const seatAim = tiles()[0]?.dataset.aim;
      await heard("bo shared");
      for (let i = 0; i < 40 && q("lasers")?.querySelector(".shot"); i++) await sleep(50);
      let box = tiles()[0].getBoundingClientRect();
      let before = marks();
      await report("BO leave-stage aim=" + seatAim);
      const leftAt = await scorch(before);
      await report("SEAT_LEFT seats=" + tiles().length + " landed=" + inside(leftAt, box) + " said=" + (await heard("left the stage")));
      await sleep(4000);
      before = marks();
      await report("BO join-stage");
      for (let i = 0; i < 100 && tiles().length < 1; i++) await sleep(50);
      const shown = await shotShown();
      await report("SEAT_SHOWN shot=" + shown);
      await report("SEAT_FROM " + fromSaucer(boIdx));
      box = tiles()[0].getBoundingClientRect();
      const takenAt = await scorch(before);
      await report("SEAT_TAKEN aim=" + tiles()[0]?.dataset.aim + " landed=" + inside(takenAt, box) + " said=" + (await heard("on stage")));
      await report("BO seat-level " + boIdx + " 0 40");
      await report("SEAT_LEVEL said=" + (await heard("their seat to 40%")));
      await sleep(3000);
      await click("settings-button");
      await click("settings-tab-library");
      await click("favorites-open");
      await wait("favorites");
      await sleep(1500);
      await report("FAVORITES mine=" + !!q("favorites")?.querySelector('[data-testid="my-menu-alien"]') +
        " spot=" + (document.querySelector('[data-opens~="favorites"]')?.dataset.testid ?? "none"));
      await sleep(2500);
      await click("favorites-close");
      await sleep(1000);
      await openIn("crew-button", "member-" + boIdx);
      await click("host-menu-" + boIdx);
      await click("make-host-" + boIdx);
      await wait("transfer-go-" + boIdx);
      before = marks();
      await report("HOST_ARM");
      await sleep(800);
      // The sky flies the app's saucer where it likes, so the open panel follows it each frame, inside
      // the window, until the beam launches. The beam must start at the app's avatar on the panel, not
      // on the panel's face. `covered` and `clear` are read at the launch.
      const me = (await invoke("current_room")).room.me, pop = document.getElementById("crew-pop");
      const home = pop.getBoundingClientRect();
      let dx = 0, dy = 0, follow = true, atLaunch = "covered=none clear=none";
      const place = () => {
        const pr = pop.getBoundingClientRect(), sm = mid(saucerOf(me));
        dx += Math.round(Math.max(0, Math.min(innerWidth - pr.width, sm.x - pr.width / 2)) - pr.left);
        dy += Math.round(Math.max(0, Math.min(innerHeight - pr.height, sm.y - pr.height / 2)) - pr.top);
        pop.style.translate = dx + "px " + dy + "px";
      };
      const launched = new MutationObserver(() => {
        if (!follow || !q("lasers")?.querySelector(".shot")) return;
        follow = false;
        atLaunch = "covered=" + inside(mid(saucerOf(me)), pop.getBoundingClientRect()) + " clear=" + saucerOf(me).classList.contains("clear");
      });
      launched.observe(q("lasers"), { childList: true, subtree: true });
      const tick = () => { if (follow) { place(); requestAnimationFrame(tick); } };
      tick();
      await click("transfer-go-" + boIdx);
      await report("HOST_SHOWN shot=" + (await shotShown()));
      follow = false;
      launched.disconnect();
      await report("HOST_FROM avatar=" + onEl(pop.querySelector('[data-testid="alien-' + me + '"]'), 4) + " " + atLaunch + " " + fromSaucer(me) +
        " moved=" + Math.round(pop.getBoundingClientRect().left - home.left) + "," + Math.round(pop.getBoundingClientRect().top - home.top));
      const hostAt = await scorch(before);
      let host = null;
      for (let i = 0; i < 100 && host !== boIdx; i++) { host = (await invoke("current_room")).room.host; await sleep(100); }
      const rowAfterMove = q("member-" + boIdx).getBoundingClientRect();
      await report("HANDED host=" + (host === boIdx ? "bo" : host) + " landed=" + inside(hostAt, rowAfterMove) + " at=" + (hostAt ? Math.round(hostAt.x) + "," + Math.round(hostAt.y) : "none"));
      await sleep(2500);
    }
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

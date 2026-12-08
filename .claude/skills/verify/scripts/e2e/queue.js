// The app hosts, queues a WAV through the `enqueue_files` command, then switches to Queue mode.
// A `mosh join` peer queues one track, listens to the stage and records it. verify.sh replaces
// __TRACK__ with the generated WAV's path. Last, YouTube links: verify.sh points MOSH_E2E_TOOLS at
// a folder that stands in for the yt-dlp and Deno releases on GitHub, so "Enable YouTube links"
// runs the real download, checksum and signature checks with no network.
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
    // The host refuses Skip outside Queue mode, so the panel enables it only there.
    await wait("queue-count");
    const skipOutside = q("queue-skip").disabled;
    await click("mode-queue");
    await wait("queue-current", 20000);
    await report("SKIP outside=" + skipOutside + " queue=" + q("queue-skip").disabled);
    await report("ON_STAGE");
    await wait("member-1", 30000);
    await report("GUEST_JOINED");
    // Owners take turns after the playing head, so the guest's track lands behind the host's next one.
    const queueNow = async () => (await invoke("current_room")).room.queue;
    let queue = await queueNow();
    for (let i = 0; i < 100 && !queue.some((e) => e.owner === 1); i++) { await sleep(100); queue = await queueNow(); }
    await report("ORDER " + queue.map((e) => e.owner).join(","));
    // The host may remove anyone's entry.
    const theirs = queue.find((e) => e.owner === 1);
    const removeTheirs = theirs && q("queue-remove-" + theirs.id);
    removeTheirs?.click();
    for (let i = 0; i < 50 && theirs && q("queue-entry-" + theirs.id); i++) await sleep(100);
    await report("HOST_REMOVED button=" + !!removeTheirs + " gone=" + !(theirs && q("queue-entry-" + theirs.id)));
    // Loop the track on stage from the stage bar, then set the next entry to play 3 times with
    // Play again. Each press waits for the room, which counts from the repeat it last showed.
    // The shot shows the stage playing, so wait for its first second of packets.
    for (let i = 0; i < 30 && q("stage-card").dataset.state !== "playing"; i++) await sleep(100);
    await click("stage-loop");
    for (let i = 0; i < 50 && (await queueNow())[0].repeat.kind !== "loop"; i++) await sleep(100);
    await report("LOOP pressed=" + q("stage-loop").getAttribute("aria-pressed") + " head=" + (await queueNow())[0].repeat.kind);
    const next = (await queueNow())[1];
    for (const chip of ["×2", "×3"]) {
      await click("queue-again-" + next.id);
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
    await report("UI stage=" + q("stage-card").dataset.state + " queue-share=" + (q("my-share-255") ? "shown" : "hidden") + " hint=" + q("stage-card").querySelector(".hint")?.textContent.trim());
    await report("READY");
    for (let i = 0; i < 300 && q("member-1"); i++) await sleep(100);
    // Two presses before the next state arrives both name the same head, as when two members press
    // Skip at once. The host skips that track once, though it loops: Skip ends it, repeats and all.
    const skip = q("queue-skip");
    skip.click();
    skip.click();
    await sleep(1500);
    await report("SKIPPED left=" + (await queueNow()).length);
    // Effects, once the guest has left with its recording, so its 660 Hz check hears none: the
    // Nightcore preset on the track on stage from the stage bar, its pitch set apart from its
    // speed, then Slowed + reverb on the next entry from its row. verify.sh screenshots each.
    // The stage chip holds its words for a screen reader too; the queue chip is all visible text.
    const chip = (id) => (id === "stage-effects" ? q(id)?.querySelector("span[aria-hidden]") : q(id))?.textContent.trim();
    await click("stage-effects-open");
    await click("stage-fx-preset-nightcore");
    for (let i = 0; i < 50 && chip("stage-effects") !== "Nightcore"; i++) await sleep(100);
    const head = (await queueNow())[0];
    await report("STAGE_FX chip=" + chip("stage-effects") + " speed=" + head.effects.speed + " pressed=" + q("stage-fx-preset-nightcore")?.getAttribute("aria-pressed") + " open=" + q("stage-effects-open").getAttribute("aria-expanded"));
    await sleep(2500);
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
    await click("queue-fx-" + later.id);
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
    await wait("my-share-0", 10000);
    for (let i = 0; i < 50 && !q("stage-queue-note"); i++) await sleep(100);
    for (let i = 0; i < 30 && q("stage-card").dataset.state !== "playing"; i++) await sleep(100);
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    // verify.sh screenshots the window after FALLBACK and after QUEUE_BACK.
    await report("FALLBACK mode=" + (await invoke("current_room")).room.mode.kind + " stage=" + (await stageOf()) + " state=" + q("stage-card").dataset.state + " note=" + noteOf());
    await sleep(2500);
    // Before the head plays, the card says "until the next song starts", so wait for no note.
    const again = await invoke("enqueue_files", { paths: ["__TRACK__"] });
    await settle("0:255", (n) => n === "none");
    q("stage-card").closest(".body")?.scrollTo(0, 0);
    await report("QUEUE_BACK failed=" + again.length + " stage=" + (await stageOf()) + " note=" + noteOf());
    await sleep(2500);
    const playing = (await queueNow())[0];
    if (playing) q("queue-remove-" + playing.id)?.click();
    await settle("0:0", (n) => n !== "none");
    await report("SHARE_BACK stage=" + (await stageOf()) + " note=" + noteOf());
    // A stopped share stays listed under "Your audio", no longer live.
    const before = noteOf();
    await click("stop-share-0");
    const live = () => q("my-share-0")?.dataset.state === "live";
    for (let i = 0; i < 50 && live(); i++) await sleep(100);
    await settle("none", (n) => n !== before);
    await report("SHARE_STOPPED live=" + live() + " stage=" + (await stageOf()) + " note=" + noteOf());
    // verify.sh screenshots the window after each YT_ line, so each one waits for that.
    const shown = async (line) => { await report(line); await sleep(2500); };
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
    await click("settings-button");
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
    await wait("youtube-enable");
    await report("YT_OFFER_AGAIN");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

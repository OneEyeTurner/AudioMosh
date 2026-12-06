// The app hosts, queues a WAV through the `enqueue_files` command, then switches to Queue mode.
// A `mosh join` peer queues one track, listens to the stage and records it. verify.sh replaces
// __TRACK__ with the generated WAV's path.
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
    await sleep(6000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ tx: st.packetsSent, underruns: st.underruns }));
    await report("UI stage=" + q("stage-card").dataset.state + " queue-share=" + (q("my-share-255") ? "shown" : "hidden") + " hint=" + q("stage-card").querySelector(".hint")?.textContent.trim());
    await report("READY");
    for (let i = 0; i < 300 && q("member-1"); i++) await sleep(100);
    // Two presses before the next state arrives both name the same head, as when two members press
    // Skip at once. The host skips that track once.
    const skip = q("queue-skip");
    skip.click();
    skip.click();
    await sleep(1500);
    await report("SKIPPED left=" + (await queueNow()).length);
    let removed = 0;
    for (let e; removed < 5 && (e = document.querySelector('[data-testid^="queue-remove-"]')); removed++) { e.click(); await sleep(500); }
    await report("REMOVABLE " + removed);
    await wait("queue-empty", 10000);
    await report("REMOVED focus=" + document.activeElement?.id);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

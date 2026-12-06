// The app hosts, queues a WAV through the `enqueue_files` command, then switches to Queue mode.
// A `mosh join` peer listens to the stage and records it. verify.sh replaces __TRACK__ with the
// generated WAV's path.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("invite-button", 30000);
    const cur = await invoke("current_room");
    await report("TICKET " + cur.ticket);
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
    await sleep(6000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ tx: st.packetsSent, underruns: st.underruns }));
    await report("UI stage=" + q("stage-card").dataset.state + " queue-share=" + (q("my-share-255") ? "shown" : "hidden") + " hint=" + q("stage-card").querySelector(".hint")?.textContent.trim());
    await report("READY");
    for (let i = 0; i < 300 && q("member-1"); i++) await sleep(100);
    let removed = 0;
    for (let e; removed < 5 && (e = document.querySelector('[data-testid^="queue-remove-"]')); removed++) { e.click(); await sleep(500); }
    await report("REMOVABLE " + removed);
    await wait("queue-empty", 10000);
    await report("REMOVED focus=" + document.activeElement?.id);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

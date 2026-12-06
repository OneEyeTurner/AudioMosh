// The app hosts a room and shares a 440 Hz tone. A `mosh join` peer records it.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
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
    await click("share-button");
    await click("share-tab-tone");
    await type("tone-hz", "440");
    await click("share-submit");
    const mine = await wait("my-share-0", 10000);
    await report("SHARED state=" + mine.dataset.state);
    await wait("member-1", 30000);
    await report("GUEST_JOINED");
    await sleep(5000);
    const st = await invoke("stats");
    await report("STATS " + JSON.stringify({ rx: st.packetsReceived, tx: st.packetsSent, underruns: st.underruns }));
    await report("READY");
    // stay until the peer's recording ends, so the app is still sending while it records
    for (let i = 0; i < 300 && q("member-1"); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

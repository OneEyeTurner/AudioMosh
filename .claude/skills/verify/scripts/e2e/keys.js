// The app hosts, shares mpv with "Show what's playing" on and puts it on stage. Its stage bar offers
// the keys mpv takes, since the sharer may always press them. A `mosh join` guest presses Next
// while the app does not let the room control its player, and the host refuses it. The app presses
// Next on its own stage bar, mpv moves to its second track, and the bar offers Previous too. Then the app turns
// on "Let the room control my player" in Settings, and the guest's Previous moves mpv back while the
// app's own Previous has the focus. Once mpv takes Previous away, the focus is on Play/Pause.
// verify.sh plays the tracks in mpv, silent and into a null sink, writes the guest's keys and takes
// the screenshots. The TICKET line carries the room secret. verify.sh strips it from stdout before
// anything is stored.
(async () => {
  const text = (id) => q(id)?.textContent.trim() ?? "";
  async function waitText(id, want, ms) {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (text(id) === want) return; await sleep(100); }
    throw new Error(`timeout waiting for ${id} to read "${want}", it reads "${text(id)}"`);
  }
  const keys = () => ["previous", "playPause", "next"].filter((k) => q("stage-" + k)).join(",");
  const roomControl = async () => (await invoke("get_settings")).settings.roomControl;
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // No knock: this journey is about the keys, and A covers the door.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    await click("share-button");
    await click("share-tab-apps");
    let box = null;
    for (let i = 0; i < 30 && !box; i++) {
      box = q("app-check-mpv");
      if (!box) { await click("app-refresh"); await sleep(500); }
    }
    if (!box) throw new Error("mpv is not in the app list");
    box.click();
    await sleep(200);
    const sw = await wait("show-playing-check");
    if (!sw.checked) { sw.click(); await sleep(200); }
    // Nothing may pause mpv while the journey reads it.
    await click("handoff-off");
    await click("share-submit");
    await openIn("audio-toggle", "my-share-0", 10000);
    await openIn("crew-button", "member-1", 30000);
    await report("GUEST_JOINED");
    await click("stage-0-0");
    await waitText("stage-label", "Night Drive", 20000);
    // The sharer tells the room which keys mpv offers a moment after the share starts.
    await wait("stage-next", 15000);
    await report("KEYS " + keys() + " roomControl=" + (await roomControl()));
    // verify.sh takes the screenshot and has the guest press Next, which the host refuses, before the app presses its own.
    await sleep(8000);
    await click("stage-next");
    // The tick shows for 1.5 s once the player moved; a refusal shows a toast instead.
    const toasts = () => [...document.querySelectorAll('[data-testid="toast"]')].map((t) => t.textContent.trim());
    for (let i = 0; i < 250 && !q("stage-next")?.classList.contains("done") && !toasts().length; i++) await sleep(20);
    await report("PRESSED tick=" + !!q("stage-next")?.classList.contains("done") + " status=" + text("stage-key-status") +
      (toasts().length ? " toast=" + toasts().join(" | ") : ""));
    await waitText("stage-label", "Second Wind", 20000);
    await report("SONG2");
    // mpv-mpris 1.2 and later take Previous only past the first track, and the sharer reads the
    // keys again every 3 s. Older builds take it on every track. The tick goes first, so the
    // screenshot shows Next's own icon.
    for (let i = 0; i < 100 && !q("stage-previous"); i++) await sleep(100);
    for (let i = 0; i < 50 && q("stage-next")?.classList.contains("done"); i++) await sleep(100);
    await report("KEYS2 " + keys());
    // Time for verify.sh's screenshot of the keys.
    await sleep(2500);
    await click("settings-button");
    await click("settings-tab-rooms");
    const consent = await wait("settings-room-control");
    consent.scrollIntoView({ block: "center" });
    await report("CONSENT before=" + consent.checked);
    consent.click();
    for (let i = 0; i < 50 && !(await roomControl()); i++) await sleep(100);
    await report("CONSENT on=" + (await roomControl()) + " checked=" + q("settings-room-control").checked);
    // Time for verify.sh's screenshot of the switch.
    await sleep(4000);
    await click("settings-close");
    // The dialog hands the focus back to Settings as it closes.
    await sleep(500);
    // The app's own Previous holds the focus while verify.sh has the guest press Previous, which
    // mpv now takes. On its first track mpv-mpris 1.2 and later take no Previous, so the next poll
    // takes the key away from under the focus.
    q("stage-previous")?.focus();
    await report("FOCUSED " + (document.activeElement?.dataset.testid ?? "none"));
    await waitText("stage-label", "Night Drive", 40000);
    await report("BACK");
    for (let i = 0; i < 60 && q("stage-previous"); i++) await sleep(100);
    const at = document.activeElement;
    await report("REFOCUS gone=" + !q("stage-previous") + " focus=" + (at?.dataset.testid ?? at?.tagName ?? "none"));
    // The guest prints what it heard before verify.sh stops it.
    await sleep(3000);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

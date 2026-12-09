// The app hosts in Open mode. A `mosh join --publish app:mpv --show-playing` guest, dee, shares mpv and
// its share takes the empty stage; a second guest, eve, listens. The app, the host, reads the line
// above the stage bar for dee's song: a guest's share is not the app's own track, so the line shows
// how far it has played and the time left, and has no slider, which only a track's owner gets.
// verify.sh plays the track in mpv, silent and into a null sink, reads mpv's own position when the
// app reports FRIEND, and takes the screenshot. The TICKET line carries the room secret. verify.sh
// strips it from stdout before anything is stored.
(async () => {
  const text = (id) => q(id)?.textContent.trim() ?? "";
  const leftS = () => { const m = /−(\d+):(\d\d)/.exec(text("stage-left")); return m ? Number(m[1]) * 60 + Number(m[2]) : NaN; };
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // No knock: this journey is about the line, and A covers the door.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    // This app's member is 0, dee's and eve's are 1 and 2. The members sit in the crew popover:
    // shut it again, so it covers nothing in the card's screenshot.
    await openIn("crew-button", "member-2", 30000);
    await closeIn("crew-button");
    await report("GUESTS_JOINED");
    // Dee's share takes the empty stage in Open mode, with no click.
    const end = Date.now() + 30000;
    while (Date.now() < end && text("stage-label") !== "Friend Song") await sleep(100);
    if (text("stage-label") !== "Friend Song") throw new Error(`the stage shows "${text("stage-label")}", not dee's song`);
    const stageLine = await wait("stage-line", 15000);
    // Let the line draw its first position, then read it.
    await sleep(1500);
    const drawn = Date.now();
    const f0 = Number(stageLine.querySelector(".fill").style.getPropertyValue("--f"));
    const l0 = leftS();
    // With the pointer at the line's start, the time on the right is the whole length.
    const rail = stageLine.querySelector(".rail").getBoundingClientRect();
    stageLine.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: Math.round(rail.left), clientY: rail.top + rail.height / 2 }));
    await sleep(50);
    const length = /−(\d+):(\d\d)/.exec(text("stage-left"));
    stageLine.dispatchEvent(new PointerEvent("pointerleave"));
    const lengthS = length ? Number(length[1]) * 60 + Number(length[2]) : NaN;
    const card = q("stage-card").getBoundingClientRect();
    await report("FRIEND line=" + !!q("stage-line") + " seek=" + !!q("stage-seek") + " thumb=" + !!stageLine.querySelector(".thumb") +
      " left=" + l0 + " length=" + lengthS + " at=" + Math.round(f0 * lengthS * 1000) +
      " card=" + [card.x, card.y, card.width, card.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    // verify.sh screenshots the card now. The time left has counted down since, second for second.
    await sleep(3500);
    const l1 = leftS(), since = Date.now() - drawn;
    await report("FRIEND_RUN down=" + (Math.abs((l0 - l1) * 1000 - since) <= 1500) + " left=" + l0 + "s," + l1 + "s after=" + since + "ms");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

// The app hosts in a look with parts 0.4.0 has no names for, and a `mosh join` built from v0.4.0
// joins. verify.sh checks that the 0.4.0 guest prints the app's nearest 0.4.0 alien, and that the app
// draws the guest's alien from its 8-byte avatar.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(2500);
    // A head 0.4.0 lacks, a hat, glasses, a neck piece and a sky, then a skin from the hue slider.
    await click("lobby-alien");
    await wait("avatar-maker", 10000);
    const picks = [["head", 9], ["hat", 3], ["glasses", 2], ["neck", 1], ["sky", 2]];
    // A tile's test id names its option; its place in the group is the look's byte.
    for (const [part, byte] of picks) {
      await click("look-part-" + part);
      const tile = document.querySelectorAll(`[data-testid^="look-tile-${part}-"]`)[byte];
      await click(tile.dataset.testid);
    }
    await click("look-part-head");
    await type("look-hue", "15");
    const settingsNow = async () => (await invoke("get_settings")).settings;
    const at = { head: 0, hat: 7, glasses: 8, neck: 9, sky: 10 };
    const done = (s) => picks.every(([part, id]) => s.look[at[part]] === id) && s.look[11] < 192;
    let s = await settingsNow();
    for (let i = 0; i < 50 && !done(s); i++) { await sleep(100); s = await settingsNow(); }
    const norm = (svg) => svg.innerHTML.replace(/<!--.*?-->/g, "").replace(/ id="[^"]*"/g, "").replace(/url\(#[^)]*\)/g, "");
    const oldAlien = norm(q("avatar-maker").querySelector(".old svg"));
    const myAlien = norm(q("avatar-preview").querySelector("svg"));
    await report("LOOK " + s.look.join(","));
    await report("ALIEN " + ["head", "eyes", "look", "mouth", "top", "extra", "skin", "backdrop"].map((f) => s.avatar[f]).join("/"));
    q("avatar-maker").querySelector(".old").scrollIntoView({ block: "center" });
    await report("MAKER saved=" + done(s));
    await sleep(2500);
    await click("settings-close");
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // The UI never shows a link. The debug hook hands one to verify.sh, which files it away.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));
    await wait("member-1", 60000);
    const drawn = (idx) => q("member-" + idx).querySelector(".avatar svg");
    const colours = (svg) => svg.querySelector("path.head").getAttribute("fill") + "/" + svg.querySelector("g > circle").getAttribute("fill");
    const guest = (await invoke("current_room")).room.members.find((m) => m.idx === 1);
    for (let i = 0; i < 50 && norm(drawn(0)) !== myAlien; i++) await sleep(100);
    await report("ROOM mine=" + (norm(drawn(0)) === myAlien) + " old=" + (norm(drawn(0)) === oldAlien) + " guest=" + colours(drawn(1)) + " guestLook=" + guest?.look.join(","));
    await report("READY");
    await sleep(2500);
    // Stay until the guest's run ends.
    for (let i = 0; i < 400 && q("member-1"); i++) await sleep(100);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

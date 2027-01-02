// network: the app joins a `mosh host --publish tone:440` room as ada and sets, in Settings under
// Network, how late it hears the room. verify.sh's journey replaces __TICKET__ in a private copy.
// A reader (r1, r2, r3) is a `mosh` guest that joins to read the room's delays: a guest that joins
// prints the figure of every member. The page goes on once the room lists the reader.
(async () => {
  const room = async () => (await invoke("current_room")).room;
  const saved = async () => (await invoke("get_settings")).settings;
  const until = async (ok, ms) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (await ok()) return true;
    return false;
  };
  // Reports a line and holds the window for its shot. A script's click leaves the focus behind, and
  // its ring would sit on the wrong control.
  const shown = async (line) => { document.activeElement?.blur(); await report(line); await holdForShot(line.split(" ")[0]); };
  const text = (id) => q(id)?.textContent.replace(/\s+/g, " ").trim() ?? "missing";
  // The app's own row in Everyone here: what the host says of it, whole and its own part.
  const mine = () => {
    const title = [...document.querySelectorAll('[data-testid^="latency-"]')].map((e) => e.title).find((t) => t.includes(" in your buffer"));
    const m = /^(\d+) ms to hear the host, (\w+): \d+ ms on the network and (\d+) ms in your/.exec(title ?? "");
    return m && { heard: Number(m[1]), level: m[2], own: Number(m[3]) };
  };
  // Opens Everyone here and waits until the app's own part is within 10 ms of `own`. The playing
  // stream moves there at 5 ms a second, so 350 ms take 70 s. Late or not, it reports the figure and
  // the journey judges it.
  const settle = async (line, own) => {
    const start = Date.now();
    await openIn("crew-button", "member-0", 30000);
    const settled = await until(() => Math.abs((mine()?.own ?? -1000) - own) <= 10, 150000);
    const m = mine();
    await shown(`${line} settled=${settled} heard=${m?.heard} level=${m?.level} own=${m?.own} after=${Math.round((Date.now() - start) / 1000)}s`);
  };
  const reader = async (name) => {
    if (!(await until(async () => (await room()).members.some((m) => m.name === name), 60000))) throw new Error("no reader " + name);
    await sleep(2500);
  };
  const openNetwork = async () => {
    await closeIn("crew-button");
    await click("settings-button");
    await click("settings-tab-network");
    await wait("settings-nudge");
  };
  const buffer = () => ["low", "balanced", "smooth"].filter((b) => q("settings-buffer-" + b).checked).join(",");
  const controls = () => `hear=${q("settings-hear").checked} nudge=${q("settings-nudge").value} said="${q("settings-nudge").getAttribute("aria-valuetext")}" buffer=${buffer()} line="${text("settings-hear-line")}"`;
  // Right now, one line: each figure as the page words it.
  const now = () => [...(q("settings-now")?.querySelectorAll("dt") ?? [])].map((dt) => `${dt.textContent}=[${dt.nextElementSibling.textContent}]`).join(" ");
  const savedAs = (want) => until(async () => { const s = await saved(); return Object.keys(want).every((k) => s[k] === want[k]); }, 10000);
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    const field = await wait("ticket-input");
    if (field.type !== "password") throw new Error("the ticket field does not mask the ticket");
    await type("ticket-input", "__TICKET__");
    await click("join-button");
    await settle("BEFORE", 200);
    await reader("r1");

    await openNetwork();
    await shown("SETTINGS " + controls());
    // The room's readings come once a second, and a stream's first says "Counting".
    await until(() => /Buffer=\[\d/.test(now()) && !now().includes("Counting"), 30000);
    q("settings-now")?.scrollIntoView({ block: "end" });
    await shown(`NOW ${now()} wireless=${!!q("settings-wireless")}`);
    await click("settings-buffer-smooth");
    const smooth = await savedAs({ buffer: "smooth" });
    await type("settings-nudge", "200");
    const nudged = await savedAs({ nudgeMs: 200 });
    await shown(`SMOOTH saved=${smooth && nudged} ${controls()}`);
    await click("settings-close");
    await settle("LATE", 550);
    await reader("r2");

    await openNetwork();
    await click("settings-buffer-balanced");
    await type("settings-nudge", "0");
    const back = await savedAs({ buffer: "balanced", nudgeMs: 0 });
    await report(`BALANCED saved=${back} ${controls()}`);
    // The switch stays on while the buffer comes down, so the journey reads the file at its leisure.
    await click("settings-hear");
    const on = await savedAs({ hearWithRoom: true });
    await until(() => text("settings-hear-line") !== "", 5000);
    await shown(`HEAR saved=${on} ${controls()}`);
    await click("settings-close");
    await settle("BACK", 200);
    await reader("r3");

    await openNetwork();
    await click("settings-hear");
    const off = await savedAs({ hearWithRoom: false });
    await report(`OFF saved=${off} ${controls()}`);
    await click("settings-close");
    await click("leave-button");
    await wait("name-input");
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

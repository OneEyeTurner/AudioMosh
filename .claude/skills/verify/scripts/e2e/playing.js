// The app hosts, shares mpv with "Show what's playing" on, and shows its song on the stage.
// verify.sh plays two tagged tracks in mpv, silent and into a null sink, and moves mpv to the
// second track once this script reports THEME1, the first cover's accent and mood once they settle.
// Once it reports THEME2, the second cover's, verify.sh pauses mpv, and once it reports PAUSED,
// plays it again. A `mosh join --love` peer prints every song it hears and loves each one, so this
// app, the songs' owner, shows who loved them. Both members love Night Drive, so both aliens cheer,
// then dance: verify.sh records a clip of the app's heart turning its alien to a cheer and a dance,
// and a screenshot of the heart badges that stand in for the dance with reduced motion.
// The TICKET line carries the room secret. verify.sh strips it from stdout before anything is stored.
(async () => {
  const text = (id) => q(id)?.textContent.trim() ?? "";
  async function waitText(id, want, ms) {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (text(id) === want) return; await sleep(100); }
    throw new Error(`timeout waiting for ${id} to read "${want}", it reads "${text(id)}"`);
  }
  async function art() {
    const img = await wait("stage-art", 10000);
    for (let i = 0; i < 50 && !(img.complete && img.naturalWidth); i++) await sleep(100);
    return `${img.naturalWidth}x${img.naturalHeight} data=${img.src.startsWith("data:image/jpeg;base64,")}`;
  }
  // The text of the first toast of `kind`, without its bidi isolates.
  async function waitToast(kind, ms) {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      const t = document.querySelector(`[data-testid='toast'][data-kind='${kind}']`);
      if (t) return t.textContent.replace(/[\u2066-\u2069]/g, "").replace(/\s+/g, " ").trim();
      await sleep(100);
    }
    throw new Error(`timeout waiting for a ${kind} toast`);
  }
  // "Your audio" is the audio bar's popover, and the guest's alien is in "Everyone here". Open the
  // popover that holds what a read needs, read, and shut it, so no shot shows one by chance.
  const mineRead = async (read) => {
    await openIn("audio-toggle", "my-share-0");
    const seen = read();
    await closeIn("audio-toggle");
    return seen;
  };
  const crewOpen = () => openIn("crew-button", "alien-1");
  const song = async () =>
    `title=${text("stage-label")} artist=${text("stage-artist")} art=${await art()} bar=${!!q("stage-bar")} barSong=${text("stage-song") || "none"} mine=${await mineRead(() => text("my-song-0") + " " + text("my-stage-0"))}`;
  // The stage card, the share's row in the room and "Your audio" while mpv holds its song paused.
  const held = async () =>
    `state=${text("stage-state")} ${await song()} dim=${q("stage-art").classList.contains("art-paused")}` +
    ` row=${q("source-song-0-0")?.querySelector(".song")?.textContent.trim() ?? ""} rowPaused=${!!q("source-paused-0-0")}` +
    ` minePaused=${await mineRead(() => !!q("my-paused-0"))} bars=${q("stage-eq").classList.contains("on") ? "on" : "idle"}`;
  // The root's accent, in the page's own words: what `--accent` and the two mood colors compute to,
  // and the contrast of white text on `--accent-strong`, which must be at least 4.5.
  const root = document.documentElement;
  const css = (n) => getComputedStyle(root).getPropertyValue(n).trim();
  const hex = (c) => { if (c.startsWith("#")) return c; const m = /(\d+)\D+(\d+)\D+(\d+)/.exec(c); return m ? "#" + [1, 2, 3].map((i) => Number(m[i]).toString(16).padStart(2, "0")).join("") : c; };
  const lum = (c) => { const m = /#(..)(..)(..)/.exec(c); const f = (h) => { const v = parseInt(h, 16) / 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(m[1]) + 0.7152 * f(m[2]) + 0.0722 * f(m[3]); };
  // Waits for the cover's colors to take hold (the accent differs from `not`), then for the 2 s fade of the mood.
  async function theme(not) {
    const end = Date.now() + 15000;
    while (Date.now() < end && !(root.dataset.mood === "album" && css("--accent") !== "" && (not === undefined || hex(css("--accent")) !== not))) await sleep(100);
    await sleep(2600);
    const accent = hex(css("--accent"));
    const strong = hex(css("--accent-strong"));
    const ratio = (1.05 / (lum(strong) + 0.05)).toFixed(2);
    // The ground's base color behind the room, whether the backdrop drifts, and the contrast of the
    // text on the worst of the base and the four field colors, which must be at least 7.
    const ground = hex(css("--ground-base"));
    const ink = lum(hex(css("--text")));
    const on = (c) => (Math.max(ink, lum(c)) + 0.05) / (Math.min(ink, lum(c)) + 0.05);
    const text = Math.min(...["--ground-base", "--ground-1", "--ground-2", "--ground-3", "--ground-4"].map((k) => on(hex(css(k))))).toFixed(2);
    const drift = q("backdrop")?.dataset.drift ?? "none";
    return { accent, line: `mood=${root.dataset.mood} accent=${accent} strong=${strong} mood1=${hex(css("--mood-1"))} mood2=${hex(css("--mood-2"))} ground=${ground} drift=${drift} text=${text} contrast=${ratio}` };
  }
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // No knock: this journey is about the song, and A covers the door.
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
    // mpv is not a music player the app knows, so the switch starts off.
    const sw = await wait("show-playing-check");
    await report("SWITCH default=" + sw.checked);
    if (!sw.checked) { sw.click(); await sleep(200); }
    await report("SWITCH on=" + q("show-playing-check").checked);
    // The sheet stays open a moment for verify.sh's screenshot of the app volume hint.
    await report("APPS hint=" + !!q("app-volume-hint"));
    await sleep(2500);
    // Nothing may pause mpv while the journey reads it.
    await click("handoff-off");
    await click("share-submit");
    const mine = await openIn("audio-toggle", "my-share-0", 10000);
    await report("SHARED state=" + mine.dataset.state);
    await openIn("crew-button", "member-1", 30000);
    await report("GUEST_JOINED");
    await click("stage-0-0");
    await waitText("stage-label", "Night Drive", 20000);
    // This app's member is 0 and mosh join's is 1. Each alien cheers when its member starts to love
    // the song on stage, then dances.
    const mood = (i) => q(`alien-${i}`)?.dataset.mood ?? "none";
    const loving = (m) => m === "cheer" || m === "dance";
    // The heart favorites the song on this machine, before verify.sh's screenshot of it. verify.sh
    // starts its clip of the member list once CLIP is out.
    const heart = await wait("stage-favorite", 10000);
    const before = heart.dataset.state;
    const had = (await invoke("favorites")).favorites.length;
    await report("CLIP");
    await sleep(1500);
    const cheered = (async () => {
      for (let i = 0; i < 60; i++) {
        if (mood(0) === "cheer") return true;
        await sleep(50);
      }
      return false;
    })();
    heart.click();
    await crewOpen(); // the click shut the popover that shows the guest's alien
    for (let i = 0; i < 50 && q("stage-favorite")?.dataset.state !== "on"; i++) await sleep(100);
    const saved = (await invoke("favorites")).favorites.map((f) => `${f.title} · ${f.artist}`).join(",");
    await report(`HEART before=${before} had=${had} after=${q("stage-favorite").dataset.state} pressed=${q("stage-favorite").getAttribute("aria-pressed")} saved=${saved}`);
    await report("CHEER me=" + ((await cheered) ? "cheer" : mood(0)));
    // mosh join loves the song, and the host tells this app, its owner. verify.sh shoots the toast.
    await report("LOVED " + (await waitToast("love", 20000)));
    // The guest's alien is only in "Everyone here", so each read opens it again if it shut.
    const both = async () => { await crewOpen(); return `me=${mood(0)} guest=${mood(1)}`; };
    for (let i = 0; i < 150; i++) {
      await crewOpen();
      if (loving(mood(0)) && loving(mood(1))) break;
      await sleep(100);
    }
    await report("DANCE " + (await both()));
    // Long enough for verify.sh's clip to end before the aliens keep still.
    await sleep(5000);
    await report("DANCING " + (await both()));
    // With reduced motion the aliens keep still and a heart badge says it, for verify.sh's shot.
    const motion = root.dataset.motion;
    const badge = (i) => (q(`fan-${i}`) ? getComputedStyle(q(`fan-${i}`)).display : "absent");
    const still = () => getComputedStyle(q("alien-0").querySelector(".body")).animationName;
    root.dataset.motion = "reduce";
    await crewOpen();
    await sleep(300);
    await report(`BADGE reduce=${badge(0)},${badge(1)} anim=${still()}`);
    // verify.sh shoots it within a second; the rest is margin.
    await sleep(4000);
    root.dataset.motion = motion;
    await sleep(300);
    await report(`BADGE_OFF ${root.dataset.motion}=${badge(0)}`);
    await report("SONG1 " + (await song()));
    const t1 = await theme();
    await report("THEME1 " + t1.line);
    await waitText("stage-label", "Second Wind", 30000);
    await report("SONG2 " + (await song()));
    // Second Wind is not a favorite, so its heart is empty.
    await report("HEART2 state=" + q("stage-favorite")?.dataset.state);
    // The new song cleared both flags. mosh join loves this one too, so its alien dances again.
    await crewOpen();
    for (let i = 0; i < 100 && !(mood(0) === "idle" && loving(mood(1))); i++) await sleep(100);
    await report(`FANS2 me=${mood(0)} guest=${mood(1)}`);
    await report("THEME2 " + (await theme(t1.accent)).line);
    // verify.sh screenshots the second song and pauses mpv: the song stays, marked paused.
    await waitText("stage-state", "Paused", 30000);
    await report("PAUSED " + (await held()));
    // verify.sh screenshots the paused song and plays mpv again: the same song goes live.
    await waitText("stage-state", "Playing", 30000);
    await report("RESUMED state=" + text("stage-state") + " " + (await song()) + " dim=" + q("stage-art").classList.contains("art-paused") + " rowPaused=" + !!q("source-paused-0-0"));
    // Settings lists the favorite, for verify.sh's screenshot.
    await click("settings-button");
    await click("settings-tab-library");
    const list = await wait("favorites-list", 5000);
    list.scrollIntoView({ block: "center" });
    await sleep(300);
    await report(`FAVLIST ${[...list.querySelectorAll("[data-testid='favorite']")].map((e) => e.textContent.replace(/\s+/g, " ").trim()).join(" | ")}`);
    await sleep(3000);
    // Appearance, with Album art picked as a new install has it, for verify.sh's screenshot.
    await click("settings-tab-appearance");
    const album = await wait("settings-accent-album", 5000);
    album.closest("fieldset").scrollIntoView({ block: "center" });
    await sleep(300);
    await report(`APPEARANCE accent=${document.querySelector("input[name='settings-accent']:checked")?.value} mood=${root.dataset.mood}`);
    await sleep(3000);
    await click("settings-close");
    (await openIn("audio-toggle", "show-playing-0")).click();
    await waitText("stage-label", "mpv", 10000);
    await report("CLEARED art=" + !!q("stage-art") + " mine=" + !!q("my-song-0") + " switch=" + q("show-playing-0").checked);
    const policy = await wait("handoff-select-0");
    policy.value = "pause";
    policy.dispatchEvent(new Event("change", { bubbles: true }));
    const unqueued = await invoke("enqueue_files", { paths: ["__TRACK__"] });
    await click("stage-0-255");
    // The first hand-off opens the audio popover by itself, and the note is in it.
    const hint = await openIn("audio-toggle", "handoff-explain", 20000);
    for (let i = 0; i < 50 && !q("handoff-note-0"); i++) await sleep(100);
    const card = q("share-button").closest("section").getBoundingClientRect();
    await report("HINT failed=" + unqueued.length + " role=" + hint.getAttribute("role") + " lead=" + (hint.querySelector("strong")?.textContent.trim() ?? "none") +
      " items=" + hint.querySelectorAll("li").length + " held=" + (q("handoff-note-0")?.textContent.trim() ?? "none") +
      " card=" + [card.x, card.y, card.width, card.height].map((v) => Math.round(v * devicePixelRatio)).join(","));
    await sleep(2500);
    await click("handoff-explain-ok");
    await report("HINT_OK gone=" + !q("handoff-explain"));
    // The guest prints the cleared song before verify.sh stops it.
    await sleep(3000);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

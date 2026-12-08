// The app hosts, shares mpv with "Show what's playing" on, and shows its song on the stage.
// verify.sh plays two tagged tracks in mpv, silent and into a null sink, and moves mpv to the
// second track once this script reports SONG1. Once it reports SONG2, verify.sh pauses mpv, and
// once it reports PAUSED, plays it again. A `mosh join --love` peer prints every song it hears and
// loves each one, so this app, the songs' owner, shows who loved them. Both members love Night
// Drive, so both aliens cheer, then dance: verify.sh records a clip of the app's heart turning its
// alien to a cheer and a dance, and a screenshot of the heart badges that stand in for the dance
// with reduced motion.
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
  const song = async () =>
    `title=${text("stage-label")} artist=${text("stage-artist")} art=${await art()} bar=${!!q("stage-bar")} barSong=${text("stage-song") || "none"} mine=${text("my-song-0")} ${text("my-stage-0")}`;
  // The stage card, the share's row in the room and "Your audio" while mpv holds its song paused.
  const held = async () =>
    `state=${text("stage-state")} ${await song()} dim=${q("stage-art").classList.contains("art-paused")}` +
    ` row=${q("source-song-0-0")?.querySelector(".song")?.textContent.trim() ?? ""} rowPaused=${!!q("source-paused-0-0")}` +
    ` minePaused=${!!q("my-paused-0")} bars=${q("stage-eq").classList.contains("on") ? "on" : "idle"}`;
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
    const mine = await wait("my-share-0", 10000);
    await report("SHARED state=" + mine.dataset.state);
    await wait("member-1", 30000);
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
    for (let i = 0; i < 50 && q("stage-favorite")?.dataset.state !== "on"; i++) await sleep(100);
    const saved = (await invoke("favorites")).favorites.map((f) => `${f.title} · ${f.artist}`).join(",");
    await report(`HEART before=${before} had=${had} after=${q("stage-favorite").dataset.state} pressed=${q("stage-favorite").getAttribute("aria-pressed")} saved=${saved}`);
    await report("CHEER me=" + ((await cheered) ? "cheer" : mood(0)));
    // mosh join loves the song, and the host tells this app, its owner. verify.sh shoots the toast.
    await report("LOVED " + (await waitToast("love", 20000)));
    for (let i = 0; i < 150 && !(loving(mood(0)) && loving(mood(1))); i++) await sleep(100);
    await report(`DANCE me=${mood(0)} guest=${mood(1)}`);
    // Long enough for verify.sh's clip to end before the aliens keep still.
    await sleep(5000);
    await report(`DANCING me=${mood(0)} guest=${mood(1)}`);
    // With reduced motion the aliens keep still and a heart badge says it, for verify.sh's shot.
    const root = document.documentElement;
    const motion = root.dataset.motion;
    const badge = (i) => (q(`fan-${i}`) ? getComputedStyle(q(`fan-${i}`)).display : "absent");
    const still = () => getComputedStyle(q("alien-0").querySelector(".body")).animationName;
    root.dataset.motion = "reduce";
    await sleep(300);
    await report(`BADGE reduce=${badge(0)},${badge(1)} anim=${still()}`);
    // verify.sh shoots it within a second; the rest is margin.
    await sleep(4000);
    root.dataset.motion = motion;
    await sleep(300);
    await report(`BADGE_OFF ${root.dataset.motion}=${badge(0)}`);
    await report("SONG1 " + (await song()));
    await waitText("stage-label", "Second Wind", 30000);
    await report("SONG2 " + (await song()));
    // Second Wind is not a favorite, so its heart is empty.
    await report("HEART2 state=" + q("stage-favorite")?.dataset.state);
    // The new song cleared both flags. mosh join loves this one too, so its alien dances again.
    for (let i = 0; i < 100 && !(mood(0) === "idle" && loving(mood(1))); i++) await sleep(100);
    await report(`FANS2 me=${mood(0)} guest=${mood(1)}`);
    // verify.sh screenshots the second song and pauses mpv: the song stays, marked paused.
    await waitText("stage-state", "Paused", 30000);
    await report("PAUSED " + (await held()));
    // verify.sh screenshots the paused song and plays mpv again: the same song goes live.
    await waitText("stage-state", "Playing", 30000);
    await report("RESUMED state=" + text("stage-state") + " " + (await song()) + " dim=" + q("stage-art").classList.contains("art-paused") + " rowPaused=" + !!q("source-paused-0-0"));
    // Settings lists the favorite, for verify.sh's screenshot.
    await click("settings-button");
    const list = await wait("favorites-list", 5000);
    list.scrollIntoView({ block: "center" });
    await sleep(300);
    await report(`FAVLIST ${[...list.querySelectorAll("[data-testid='favorite']")].map((e) => e.textContent.replace(/\s+/g, " ").trim()).join(" | ")}`);
    await sleep(3000);
    await click("settings-close");
    q("show-playing-0").click();
    await waitText("stage-label", "mpv", 10000);
    await report("CLEARED art=" + !!q("stage-art") + " mine=" + !!q("my-song-0") + " switch=" + q("show-playing-0").checked);
    // The guest prints the cleared song before verify.sh stops it.
    await sleep(3000);
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

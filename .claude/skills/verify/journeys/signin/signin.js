// signin: the app hosts, turns on YouTube links, and pastes the link of a video that asks for a
// sign-in three times: with "Use my browser's YouTube sign-in" off, on with Chrome, whose cookies
// the fake yt-dlp cannot find, and on with Firefox. run.sh's fake yt-dlp answers each run.
(async () => {
  const LINK = "https://www.youtube.com/watch?v=AudioMosh18";
  const shown = async (line) => { await report(line); await sleep(2500); };
  const error = () => q("queue-link-error")?.textContent.replace(/\s+/g, " ").trim() ?? "";
  const queue = async () => (await invoke("current_room")).room.queue;
  const saved = async () => (await invoke("get_settings")).settings;
  // Yt-dlp's own words: its option, a link, or the path of a cookie store.
  const leaks = (text) => /--cookies|https?:|\/home|ada/.test(text);
  async function paste() {
    const before = (await queue()).length;
    await type("queue-link-input", LINK);
    await click("queue-link-add");
    for (let i = 0; i < 300; i++) {
      if (error()) return { error: error(), queued: false };
      if ((await queue()).length > before) return { error: "", queued: true };
      await sleep(100);
    }
    return { error: "no answer in 30 s", queued: false };
  }
  async function openSetting() {
    await click("settings-button");
    await click("settings-tab-library");
    const box = await wait("youtube-signin");
    box.scrollIntoView({ block: "center" });
    await sleep(300);
    return box;
  }
  async function pick(browser) {
    await type("youtube-browser", browser);
    for (let i = 0; i < 50 && (await saved()).youtubeBrowser !== browser; i++) await sleep(100);
  }
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    (await wait("queue-link-input")).focus();
    await click("youtube-enable");
    await wait("youtube-on", 30000);
    await report("YT_ON");

    // Off, as a new install has it: the cause and the setting, and none of yt-dlp's advice.
    const off = await paste();
    q("queue-link-error")?.scrollIntoView({ block: "center" });
    await shown("OFF queued=" + off.queued + " leaks=" + leaks(off.error) + " error=" + off.error);
    await type("queue-link-input", "");

    // The switch and the browser list.
    let box = await openSetting();
    const name = box.closest("label")?.querySelector(".setting-label")?.textContent.trim();
    await report("SETTING checked=" + box.checked + " browser=" + !!q("youtube-browser") + " name=" + name);
    box.click();
    const list = await wait("youtube-browser");
    for (let i = 0; i < 50 && !(await saved()).youtubeSignIn; i++) await sleep(100);
    const s = await saved();
    await report("ON checked=" + box.checked + " saved=" + s.youtubeSignIn + "," + s.youtubeBrowser + " list=" + list.tagName.toLowerCase() +
      " shown=" + list.value + " options=" + [...list.options].map((o) => o.value).join(","));
    await pick("chrome");
    await click("settings-close");

    // Chrome: the fake yt-dlp finds no cookie store and names a path, which never shows.
    const unread = await paste();
    q("queue-link-error")?.scrollIntoView({ block: "center" });
    await shown("UNREAD queued=" + unread.queued + " leaks=" + leaks(unread.error) + " error=" + unread.error);
    await type("queue-link-input", "");

    box = await openSetting();
    await pick("firefox");
    q("youtube-browser").scrollIntoView({ block: "center" });
    await shown("PICKED checked=" + box.checked + " shown=" + q("youtube-browser").value + " saved=" + (await saved()).youtubeBrowser);
    await click("settings-close");

    // Firefox: the second run downloads the song.
    const on = await paste();
    const last = (await queue()).at(-1);
    await shown("SIGNED_IN queued=" + on.queued + " title=" + (last?.title ?? "none") + " error=" + (on.error || "none"));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

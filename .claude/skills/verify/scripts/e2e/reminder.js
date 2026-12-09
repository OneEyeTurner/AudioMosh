// K: the macOS Discord reminder. The app runs with the debug-only MOSH_E2E_OS=macos, so its page
// shows what a Mac shows, while `discord_share` still checks this machine. verify.sh puts
// `const RESTART = false;` before this file for the first run, and `true` for the second, which
// starts the app again with the same identity and so the same settings file. No peer, no ticket.
(async () => {
  const saved = async () => (await invoke("get_settings")).settings.discordShareReminder;
  async function until(fn, ms) {
    const end = Date.now() + ms;
    for (let v; Date.now() < end; await sleep(100)) if ((v = await fn())) return v;
    throw new Error("timeout waiting for " + fn.toString().slice(6, 90));
  }
  const focus = () => document.activeElement?.id || document.activeElement?.tagName;
  async function host() {
    await click("host-button");
    await wait("copy-invite", 30000);
    // The page learns the OS and the settings on its own time: wait, so a late banner is seen.
    await sleep(1500);
  }
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    if (RESTART) {
      await host();
      // Only macOS shows the reminder's box, and only once the settings load, so the banner is
      // read after it shows: a page that has not learned its OS yet cannot pass.
      await click("settings-button");
      await click("settings-tab-discord");
      const box = await wait("settings-discord-reminder");
      const shown = !!q("discord-banner");
      await report("RESTART banner=" + shown + " saved=" + (await saved()) + " checked=" + box.checked);
      await report("EXIT 0");
      return;
    }
    await host();
    const banner = await wait("discord-banner");
    const close = await wait("discord-banner-close");
    await report("REMINDER os=" + (await invoke("app_info")).os + " role=" + banner.getAttribute("role") +
      " text=" + banner.querySelector("span").textContent.trim() + " close=" + close.tagName + " type=" + close.type +
      " label=" + close.getAttribute("aria-label") + " tab=" + close.tabIndex + " disabled=" + close.disabled);
    await sleep(2500); // verify.sh screenshots k-reminder

    // A click, which leaves the focus where it was.
    close.click();
    await until(async () => !q("discord-banner") && (await saved()) === false, 5000);
    await report("CLOSED banner=" + !!q("discord-banner") + " saved=" + (await saved()) + " focus=" + focus());
    await sleep(2500); // verify.sh screenshots k-closed

    await click("settings-button");
    await click("settings-tab-discord");
    const box = await wait("settings-discord-reminder");
    box.closest("[role=tabpanel]").scrollIntoView({ block: "center" });
    await sleep(500); // the shot follows the line at once, so the scroll must paint first
    await report("SETTINGS checked=" + box.checked + " label=" + box.closest("label").querySelector(".setting-label").textContent.trim());
    await sleep(2500); // verify.sh screenshots k-settings
    box.click();
    await until(saved, 5000);
    await report("TICKED checked=" + box.checked + " saved=" + (await saved()));
    await click("settings-close");
    await wait("discord-banner");
    await report("BACK banner=true");

    // A keyboard user's Enter or Space on a native button is its click. A script cannot send a
    // trusted key, so it focuses the button and clicks it.
    const again = await wait("discord-banner-close");
    again.focus();
    const focused = document.activeElement === again;
    again.click();
    await until(async () => !q("discord-banner") && (await saved()) === false, 5000);
    await report("KEYBOARD focused=" + focused + " banner=" + !!q("discord-banner") + " saved=" + (await saved()) + " focus=" + focus());

    await click("leave-button");
    await wait("name-input");
    await host();
    await report("AGAIN banner=" + !!q("discord-banner"));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

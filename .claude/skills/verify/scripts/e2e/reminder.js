// K: the macOS Discord reminder. The app runs with the debug-only MOSH_E2E_OS=macos, so its page
// shows what a Mac shows, while `discord_share` still checks this machine. verify.sh puts
// `const RESTART = false;` before this file for the first run, and `true` for the second, which
// starts the app again with the same identity and so the same settings file. No peer, no ticket.
// The reminder is a hazard icon left of the audio bar, and its words show in a toast under it.
// CSS `:hover` opens the toast, which no scripted event can set, so verify.sh puts the display's
// pointer where each POINT line says.
(async () => {
  const saved = async () => (await invoke("get_settings")).settings.discordShareReminder;
  async function until(fn, ms) {
    const end = Date.now() + ms;
    for (let v; Date.now() < end; await sleep(100)) if ((v = await fn())) return v;
    throw new Error("timeout waiting for " + fn.toString().slice(6, 90));
  }
  const focus = () => document.activeElement?.id || document.activeElement?.tagName;
  const warned = () => !!q("discord-warning");
  const shows = () => getComputedStyle(q("discord-toast")).opacity === "1";
  const hides = () => getComputedStyle(q("discord-toast")).opacity === "0";
  const iconBesideBar = () => {
    const i = q("discord-warning").getBoundingClientRect(), b = document.querySelector(".header .aubar").getBoundingClientRect();
    return `icon=${i.width}x${i.height} bar=${b.height} gap=${Math.round(b.left - i.right)} centers=${Math.abs(Math.round((i.top + i.bottom - b.top - b.bottom) / 2))}`;
  };
  let pointer = null;
  addEventListener("mousemove", (e) => (pointer = [e.clientX, e.clientY]), true);
  async function point(name, x, y) {
    [x, y] = [Math.round(x), Math.round(y)];
    await report(`POINT ${name} ${screenX + x} ${screenY + y}`);
    await until(() => pointer && Math.abs(pointer[0] - x) <= 1 && Math.abs(pointer[1] - y) <= 1, 10000);
    await sleep(400);
  }
  async function host() {
    await click("host-button");
    await wait("copy-invite", 30000);
    // The page learns the OS and the settings on its own time: wait, so a late icon is seen.
    await sleep(1500);
  }
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await type("name-input", "ada");
    if (RESTART) {
      await host();
      // Only macOS shows the reminder's box, and only once the settings load, so the icon is
      // read after it shows: a page that has not learned its OS yet cannot pass.
      await click("settings-button");
      await click("settings-tab-discord");
      const box = await wait("settings-discord-reminder");
      await report("RESTART warning=" + warned() + " saved=" + (await saved()) + " checked=" + box.checked);
      await report("EXIT 0");
      return;
    }
    await host();
    const said = await wait("discord-said");
    await wait("discord-warning");
    await report("REMINDER os=" + (await invoke("app_info")).os + " role=" + said.getAttribute("role") + " text=" + said.textContent.trim() +
      " name=" + q("discord-warning").getAttribute("aria-label") + " says=" + (q("discord-warning").getAttribute("aria-describedby") === said.id) +
      " tab=" + q("discord-warning").tabIndex + " toast=" + shows() + " " + iconBesideBar());
    await sleep(2500); // verify.sh screenshots k-reminder

    // A script cannot size the window: a zoom of the webview narrows the page to 640 px instead.
    const zoom = async (value) => { await invoke("plugin:webview|set_webview_zoom", { label: "main", value }); await sleep(700); };
    await zoom(innerWidth / 640);
    await report("NARROW width=" + innerWidth + " " + iconBesideBar() + " said=" + said.isConnected);
    await zoom(1);

    const icon = await wait("discord-warning"), toast = q("discord-toast"), close = await wait("discord-warning-close");
    const at = (el) => el.getBoundingClientRect();
    await point("icon", at(icon).left + at(icon).width / 2, at(icon).top + at(icon).height / 2);
    await until(shows, 5000);
    await report("TOAST hover=" + shows() + " text=" + toast.querySelector("span").textContent.trim() + " close=" + close.tagName + " type=" + close.type +
      " label=" + close.getAttribute("aria-label") + " tab=" + close.tabIndex + " disabled=" + close.disabled);
    await sleep(2500); // verify.sh screenshots k-toast
    await point("gap", at(icon).left + at(icon).width / 2, (at(icon).bottom + at(toast).top) / 2);
    const gap = shows();
    await point("toast", at(toast).left + at(toast).width / 2, at(toast).top + at(toast).height / 2);
    const onToast = shows();
    await report("POINT back");
    await until(hides, 10000);
    await report("HOVER gap=" + gap + " toast=" + onToast + " left=" + shows());

    // A script cannot send a trusted key: it focuses the icon as Tab does, and sends Escape to the page.
    icon.focus();
    await sleep(400);
    const keyed = document.activeElement === icon && icon.matches(":focus-visible"), byFocus = shows();
    icon.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await sleep(400);
    await report("KEYS focus=" + keyed + " toast=" + byFocus + " escape=" + shows());
    icon.blur();
    const clicks = [];
    for (const el of [icon, icon, icon, document.body]) { el.click(); await sleep(400); clicks.push(shows()); }
    await report("CLICKS icon=" + clicks.slice(0, 3).join(",") + " outside=" + clicks[3]);

    icon.click();
    await until(shows, 5000);
    // A click, which leaves the focus where it was.
    close.click();
    await until(async () => !warned() && (await saved()) === false, 5000);
    await report("CLOSED warning=" + warned() + " said=" + !!q("discord-said") + " saved=" + (await saved()) + " focus=" + focus());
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
    await wait("discord-warning");
    await report("BACK warning=true");

    // A keyboard user's Enter or Space on a native button is its click. A script cannot send a
    // trusted key, so it focuses the button, which opens the toast it is in, and clicks it.
    const again = await wait("discord-warning-close");
    again.focus();
    await sleep(400);
    const focused = document.activeElement === again, open = shows();
    again.click();
    await until(async () => !warned() && (await saved()) === false, 5000);
    await report("KEYBOARD focused=" + focused + " toast=" + open + " warning=" + warned() + " saved=" + (await saved()) + " focus=" + focus());

    await click("leave-button");
    await wait("name-input");
    await host();
    await report("AGAIN warning=" + warned());
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
})();

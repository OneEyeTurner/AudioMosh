<script lang="ts">
  import { onMount, tick, type ComponentProps } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";
  import { trapTab } from "./dialog";
  import { CATEGORIES, ENTRY, LABEL, moveTo, opening, type Category } from "./categories";
  import AboutSettings from "./AboutSettings.svelte";
  import AppearanceSettings from "./AppearanceSettings.svelte";
  import AudioSettings from "./AudioSettings.svelte";
  import AvatarMaker from "./AvatarMaker.svelte";
  import MarkPicker from "./MarkPicker.svelte";
  import ChatterSettings from "./ChatterSettings.svelte";
  import DiscordAccount from "./DiscordAccount.svelte";
  import DiscordReminderSetting from "./DiscordReminderSetting.svelte";
  import FavoritesSettings from "./FavoritesSettings.svelte";
  import FriendsSetting from "./FriendsSetting.svelte";
  import HostSettings from "./HostSettings.svelte";
  import LaserSettings from "./LaserSettings.svelte";
  import LibrarySettings from "./LibrarySettings.svelte";
  import MenuPresenceSetting from "./MenuPresenceSetting.svelte";
  import PresenceSetting from "./PresenceSetting.svelte";
  import ProfileSettings from "./ProfileSettings.svelte";
  import SharingSettings from "./SharingSettings.svelte";
  import UpdateSettings from "./UpdateSettings.svelte";
  import YouTubeSettings from "./YouTubeSettings.svelte";
  import NetworkSettings from "./NetworkSettings.svelte";
  import { networkView } from "./network";
  import MyMenuAlien from "./MyMenuAlien.svelte";

  let dlg: HTMLDialogElement;
  let panels: HTMLElement;

  const ICON: Record<Category, ComponentProps<typeof Icon>["name"]> = {
    profile: "user",
    audio: "speaker",
    network: "network",
    rooms: "users",
    library: "library",
    appearance: "palette",
    discord: "chat",
    about: "info",
  };

  const tab = $derived(store.settingsTab);

  // At most 651px wide: the dialog is under 620px, and the list becomes a row of tabs.
  const query = window.matchMedia("(max-width: 651px)");
  let narrow = $state(query.matches);
  const onNarrow = () => (narrow = query.matches);
  query.addEventListener("change", onNarrow);

  const tabEl = (c: Category) => dlg.querySelector<HTMLElement>(`#settings-tab-${c}`);

  function select(c: Category) {
    store.settingsTab = c;
    if (panels) panels.scrollTop = 0;
    tabEl(c)?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  function onTabKeys(e: KeyboardEvent) {
    const to = moveTo(tab, e.key);
    if (!to) return;
    e.preventDefault();
    select(to);
    tabEl(to)?.focus();
  }

  onMount(() => {
    store.settingsTab = opening(store.settingsAt, store.settingsTab);
    dlg.showModal();
    // showModal focuses the close button, which comes first. The list is where a user starts.
    tabEl(store.settingsTab)?.focus();
    return () => query.removeEventListener("change", onNarrow);
  });

  // Opened at a spot (the lobby's alien, Library's link), Settings scrolls to its control once the
  // saved settings show it, unless the user has moved on while they loaded.
  $effect(() => {
    const at = store.settingsAt;
    if (!at || !store.settingsReady) return;
    void tick().then(() => {
      const entry = ENTRY[at];
      if (store.settingsTab !== entry.category) return;
      const on = document.activeElement;
      const close = dlg.querySelector('[data-testid="settings-close"]');
      if (on && on !== document.body && on !== dlg && on !== close && on !== tabEl(store.settingsTab) && dlg.contains(on)) return;
      const el = dlg.querySelector<HTMLElement>(`[data-testid="${entry.focus}"]`);
      el?.scrollIntoView({ block: "center" });
      el?.focus({ preventScroll: true });
    });
  });

  // Esc and the close button both end here. Focus goes back to what opened Settings: the lobby's
  // alien, Library's button, or the gear. It may have gone with the lobby or the room, so focus
  // the gear the page shows now. The category stays, so the gear reopens where the user left off.
  async function onclose() {
    const from = store.settingsAt ? ENTRY[store.settingsAt].opener : "settings-button";
    store.settingsOpen = false;
    store.settingsAt = null;
    await tick();
    const back = document.querySelector<HTMLElement>(`[data-testid="${from}"]`) ?? document.querySelector<HTMLElement>('[data-testid="settings-button"]');
    back?.focus();
  }

  const trap = (e: KeyboardEvent) => trapTab(dlg, e);
</script>

<!-- The saved settings load with the app, so the parts that show them wait for that. -->
{#snippet loading()}
  <p class="muted" role="status">Loading settings…</p>
{/snippet}

<dialog bind:this={dlg} class="settings card" data-testid="settings" aria-labelledby="settings-title" {onclose} onkeydown={trap}>
  <!-- First in the DOM, so Tab goes from the list into the category and Shift+Tab from the list
       reaches it. -->
  <button type="button" class="icon-btn x" data-testid="settings-close" aria-label="Close settings" onclick={() => dlg.close()}><Icon name="close" /></button>

  <div class="rail">
    <h2 id="settings-title">Settings</h2>
    <div role="tablist" aria-label="Settings sections" aria-orientation={narrow ? "horizontal" : "vertical"} class="tabs">
      {#each CATEGORIES as c (c)}
        <button
          type="button"
          role="tab"
          class="tab"
          id="settings-tab-{c}"
          data-testid="settings-tab-{c}"
          aria-controls="settings-panel-{c}"
          aria-selected={c === tab}
          tabindex={c === tab ? 0 : -1}
          onclick={() => select(c)}
          onkeydown={onTabKeys}
        ><Icon name={ICON[c]} /><span>{LABEL[c]}</span></button>
      {/each}
    </div>
    {#if updater.version}<p class="ver">AudioMosh {updater.version}</p>{/if}
  </div>

  <div class="main">
    <div class="head"><h3 id="settings-heading">{LABEL[tab]}</h3></div>
    <!-- Every category stays mounted, hidden when it is not the one shown, so each part keeps its
         state and runs its setup when Settings opens. -->
    <div class="panels" bind:this={panels}>
      <div class="panel" role="tabpanel" id="settings-panel-profile" aria-labelledby="settings-tab-profile" data-testid="settings-panel-profile" hidden={tab !== "profile"}>
        {#if store.settingsReady}
          <ProfileSettings />
          <div class="group" role="group" aria-labelledby="settings-group-alien">
            <h4 id="settings-group-alien" class="card-title">Your alien</h4>
            <AvatarMaker />
            <ChatterSettings />
            <MenuPresenceSetting />
          </div>
          <div class="group" role="group" aria-labelledby="settings-group-laser">
            <h4 id="settings-group-laser" class="card-title">Your laser</h4>
            <LaserSettings />
          </div>
          <div class="group" data-testid="settings-group-mark">
            <h4 id="settings-group-mark" class="card-title">When you’re on stage</h4>
            <MarkPicker labelledby="settings-group-mark" />
          </div>
        {:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-audio" aria-labelledby="settings-tab-audio" data-testid="settings-panel-audio" hidden={tab !== "audio"}>
        {#if store.settingsReady}<AudioSettings />{:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-network" aria-labelledby="settings-tab-network" data-testid="settings-panel-network" hidden={tab !== "network"}>
        {#if store.settingsReady}
          <NetworkSettings
            view={networkView(store.settings, store.os, store.hearing, store.phase === "room" ? store.network : null)}
            onhear={(hearWithRoom) => void store.saveSettings({ hearWithRoom })}
            onnudge={store.nudge}
            onbuffer={(buffer) => void store.saveSettings({ buffer })}
          />
        {:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-rooms" aria-labelledby="settings-tab-rooms" data-testid="settings-panel-rooms" hidden={tab !== "rooms"}>
        {#if store.settingsReady}
          <div class="group" role="group" aria-labelledby="settings-group-hosting">
            <h4 id="settings-group-hosting" class="card-title">Hosting</h4>
            <HostSettings />
          </div>
          <div class="group" role="group" aria-labelledby="settings-group-sharing">
            <h4 id="settings-group-sharing" class="card-title">Sharing</h4>
            <SharingSettings />
          </div>
        {:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-library" aria-labelledby="settings-tab-library" data-testid="settings-panel-library" hidden={tab !== "library"}>
        <div class="group" role="group" aria-labelledby="settings-group-downloads">
          <h4 id="settings-group-downloads" class="card-title">Downloads</h4>
          {#if store.settingsReady}<LibrarySettings />{:else}{@render loading()}{/if}
        </div>
        <div class="group" role="group" aria-labelledby="settings-group-youtube">
          <h4 id="settings-group-youtube" class="card-title">YouTube links</h4>
          <YouTubeSettings />
        </div>
        <div class="group" role="group" aria-labelledby="settings-group-favorites">
          <h4 id="settings-group-favorites" class="card-title">Favorites</h4>
          <FavoritesSettings />
        </div>
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-appearance" aria-labelledby="settings-tab-appearance" data-testid="settings-panel-appearance" hidden={tab !== "appearance"}>
        {#if store.settingsReady}<AppearanceSettings />{:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-discord" aria-labelledby="settings-tab-discord" data-testid="settings-panel-discord" hidden={tab !== "discord"}>
        {#if store.settingsReady}
          <DiscordAccount />
          <!-- Friends walk in only for a host who has signed in and whose friends list Discord gave. -->
          {#if store.discordAccount.kind === "signedIn" && store.discordAccount.friends !== null}<FriendsSetting />{/if}
          <!-- Presence is hidden while the app id is the placeholder, since it cannot run then. The
               reminder is macOS only. -->
          {#if store.presenceAvailable}
            <div class="group" role="group" aria-labelledby="settings-group-discord-profile">
              <h4 id="settings-group-discord-profile" class="card-title">Your Discord profile</h4>
              <PresenceSetting />
            </div>
          {/if}
          {#if store.os === "macos"}<DiscordReminderSetting />{/if}
        {:else}{@render loading()}{/if}
      </div>

      <div class="panel" role="tabpanel" id="settings-panel-about" aria-labelledby="settings-tab-about" data-testid="settings-panel-about" hidden={tab !== "about"}>
        <div class="group" role="group" aria-labelledby="settings-group-updates">
          <h4 id="settings-group-updates" class="card-title">Updates</h4>
          <UpdateSettings />
        </div>
        <div class="group" role="group" aria-labelledby="settings-group-about">
          <h4 id="settings-group-about" class="card-title">About</h4>
          <AboutSettings />
        </div>
      </div>
    </div>
  </div>

  {#if !store.temperOpen}<Toasts /><MyMenuAlien />{/if}
</dialog>

<style>
  .settings {
    width: min(820px, calc(100vw - 32px)); height: min(640px, calc(100vh - 32px)); padding: 0; margin: auto;
    display: grid; grid-template-columns: 196px minmax(0, 1fr); grid-template-rows: minmax(0, 1fr);
    color: var(--text); box-shadow: var(--shadow); overflow: hidden;
  }
  .settings:not([open]) { display: none; }
  .settings::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  .x { position: absolute; top: 14px; right: 14px; z-index: 1; }

  .rail {
    display: flex; flex-direction: column; gap: 14px; padding: 18px 10px 14px; min-height: 0; overflow: auto;
    background: var(--bg); border-right: 1px solid var(--border); border-radius: var(--radius) 0 0 var(--radius);
  }
  h2 { margin: 0; padding: 0 8px; font-size: 17px; }
  .tabs { display: flex; flex-direction: column; gap: 2px; }
  .tab {
    display: flex; align-items: center; gap: 10px; width: 100%; min-height: 36px; padding: 0 10px;
    background: transparent; border: 0; border-radius: 8px; color: var(--muted); font-weight: 500; text-align: left; white-space: nowrap;
  }
  .tab:hover { color: var(--text); background: var(--surface-2); }
  .tab[aria-selected="true"] { color: var(--text); background: var(--live-soft); font-weight: 600; box-shadow: inset 3px 0 0 var(--accent); }
  .tab[aria-selected="true"] :global(svg) { color: var(--accent-text); }
  .ver { margin: auto 0 0; padding: 0 10px; font-size: 12px; color: var(--muted); }

  .main { display: flex; flex-direction: column; min-height: 0; min-width: 0; }
  .head { display: flex; align-items: center; min-height: 58px; padding: 14px 56px 12px 24px; border-bottom: 1px solid var(--border); }
  h3 { margin: 0; font-size: 17px; font-weight: 650; }
  /* What a pane places absolutely, such as screen-reader-only text, sits in the panes and scrolls with
     them. Against the dialog it would overflow it, and revealing a control low in a pane would scroll
     the whole dialog past its header. */
  .panels { flex: 1; min-height: 0; overflow: auto; position: relative; }
  .panel { padding: 18px 24px 24px; max-width: 600px; display: flex; flex-direction: column; gap: 14px; }
  .panel[hidden] { display: none; }
  .group { display: flex; flex-direction: column; gap: 14px; }
  .group + .group { margin-top: 12px; }

  /* A window under 652px makes the dialog under 620px: the list becomes a row of tabs. */
  @media (max-width: 651px) {
    .settings { display: flex; flex-direction: column; }
    .rail { flex: none; padding: 0; background: none; border: 0; border-radius: 0; overflow: visible; gap: 0; }
    h2 { padding: 18px 56px 8px 18px; }
    /* A row that does not fit wraps, so no tab is ever cut off with nothing to say so. */
    .tabs { flex-direction: row; flex-wrap: wrap; gap: 0 2px; padding: 0 12px; border-bottom: 1px solid var(--border); }
    .tab { width: auto; flex: none; min-height: 38px; padding: 0 9px; border-radius: 0; background: none; }
    .tab :global(svg) { display: none; }
    .tab[aria-selected="true"] { background: none; box-shadow: inset 0 -2px 0 var(--accent); }
    .tab:focus-visible { outline-offset: -2px; border-radius: 6px; }
    .ver, .head { display: none; }
    .main { flex: 1; }
    .panel { padding: 16px 18px 22px; }
  }
</style>

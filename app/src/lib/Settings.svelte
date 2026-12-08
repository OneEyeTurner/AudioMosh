<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";
  import { trapTab } from "./dialog";
  import AboutSettings from "./AboutSettings.svelte";
  import AppearanceSettings from "./AppearanceSettings.svelte";
  import AudioSettings from "./AudioSettings.svelte";
  import FavoritesSettings from "./FavoritesSettings.svelte";
  import AvatarMaker from "./AvatarMaker.svelte";
  import LibrarySettings from "./LibrarySettings.svelte";
  import ChatterSettings from "./ChatterSettings.svelte";
  import DiscordReminderSetting from "./DiscordReminderSetting.svelte";
  import PresenceSetting from "./PresenceSetting.svelte";
  import ProfileSettings from "./ProfileSettings.svelte";
  import UpdateSettings from "./UpdateSettings.svelte";
  import YouTubeSettings from "./YouTubeSettings.svelte";

  let dlg: HTMLDialogElement;

  onMount(() => dlg.showModal());

  // Opened from the lobby's alien, Settings starts at the maker once the saved settings show it,
  // unless the user has moved on inside Settings while they loaded.
  $effect(() => {
    if (store.settingsAt !== "alien" || !store.settingsReady) return;
    void tick().then(() => {
      const at = document.activeElement;
      const close = dlg.querySelector('[data-testid="settings-close"]');
      if (at && at !== document.body && at !== dlg && at !== close && dlg.contains(at)) return;
      const maker = dlg.querySelector<HTMLElement>("#settings-alien");
      maker?.scrollIntoView({ block: "start" });
      dlg.querySelector<HTMLElement>('[data-testid="avatar-randomize"]')?.focus();
    });
  });

  // Esc and the close button both end here. Focus goes back to what opened Settings: the lobby's
  // alien, or the gear. Either may have gone with the lobby or the room, so focus whichever the
  // page shows now.
  async function onclose() {
    const from = store.settingsAt === "alien" ? "lobby-alien" : "settings-button";
    store.settingsOpen = false;
    store.settingsAt = null;
    await tick();
    const back = document.querySelector<HTMLElement>(`[data-testid="${from}"]`) ?? document.querySelector<HTMLElement>('[data-testid="settings-button"]');
    back?.focus();
  }

  const trap = (e: KeyboardEvent) => trapTab(dlg, e);
</script>

<dialog bind:this={dlg} class="settings card" data-testid="settings" aria-labelledby="settings-title" {onclose} onkeydown={trap}>
  <header>
    <h2 id="settings-title">Settings</h2>
    <button type="button" class="icon-btn" data-testid="settings-close" aria-label="Close settings" onclick={() => dlg.close()}><Icon name="close" /></button>
  </header>

  <!-- One section per area: a <section> labelled by its <h3>, with its controls in a component
       of their own when they need more than a few lines. The saved settings load with the app,
       so the sections that show them wait for that. -->
  {#if store.settingsReady}
    <section aria-labelledby="settings-profile">
      <h3 id="settings-profile" class="card-title">Profile</h3>
      <ProfileSettings />
    </section>

    <section aria-labelledby="settings-alien">
      <h3 id="settings-alien" class="card-title">Your alien</h3>
      <AvatarMaker />
      <ChatterSettings />
    </section>

    <section aria-labelledby="settings-audio">
      <h3 id="settings-audio" class="card-title">Audio</h3>
      <AudioSettings />
    </section>

    <section aria-labelledby="settings-library">
      <h3 id="settings-library" class="card-title">Library</h3>
      <LibrarySettings />
    </section>

    <section aria-labelledby="settings-appearance">
      <h3 id="settings-appearance" class="card-title">Appearance</h3>
      <AppearanceSettings />
    </section>

    <!-- Presence is hidden while the app id is the placeholder, since it cannot run then. -->
    {#if store.presenceAvailable || store.os === "macos"}
      <section aria-labelledby="settings-discord">
        <h3 id="settings-discord" class="card-title">Discord</h3>
        {#if store.presenceAvailable}<PresenceSetting />{/if}
        {#if store.os === "macos"}<DiscordReminderSetting />{/if}
      </section>
    {/if}
  {:else}
    <p class="muted" role="status">Loading settings…</p>
  {/if}

  <section aria-labelledby="settings-favorites">
    <h3 id="settings-favorites" class="card-title">Favorites</h3>
    <FavoritesSettings />
  </section>

  <section aria-labelledby="settings-youtube">
    <h3 id="settings-youtube" class="card-title">YouTube links</h3>
    <YouTubeSettings />
  </section>

  <section aria-labelledby="settings-updates">
    <h3 id="settings-updates" class="card-title">Updates</h3>
    <UpdateSettings />
  </section>

  <section aria-labelledby="settings-about">
    <h3 id="settings-about" class="card-title">About</h3>
    <AboutSettings />
  </section>

  <Toasts />
</dialog>

<style>
  .settings {
    width: min(500px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 18px; margin: auto;
    display: flex; flex-direction: column; gap: 18px;
    color: var(--text); box-shadow: var(--shadow); overflow: auto;
  }
  .settings:not([open]) { display: none; }
  .settings::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  header { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  h2 { margin: 0; font-size: 17px; }
  section { display: flex; flex-direction: column; gap: 14px; padding-top: 14px; border-top: 1px solid var(--border); }
</style>

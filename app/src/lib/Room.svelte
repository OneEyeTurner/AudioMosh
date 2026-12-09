<script lang="ts">
  import { store } from "./store.svelte";
  import Header from "./Header.svelte";
  import Members from "./Members.svelte";
  import StageCard from "./StageCard.svelte";
  import QueuePanel from "./QueuePanel.svelte";
  import DropTarget from "./DropTarget.svelte";
  import YourAudio from "./YourAudio.svelte";
  import StatusBar from "./StatusBar.svelte";
  import Icon from "./Icon.svelte";
  import KnockCards from "./KnockCards.svelte";
  import InvitePanel from "./InvitePanel.svelte";
  import Lasers from "./Lasers.svelte";
  import MenuPresence from "./MenuPresence.svelte";

  // AudioMosh cannot see a Discord share on macOS, so a room there reminds the user until they
  // close the reminder.
  const banner = $derived(
    store.os === "macos" ? (store.settingsReady && store.settings.discordShareReminder ? "reminder" : null) : store.discord ? "live" : null,
  );

  // Closing by keyboard would drop the focus to the page with the button: hand it to the stage
  // heading first. A click can focus the button too, and must not scroll the room.
  function closeReminder(e: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const button = e.currentTarget;
    if (document.activeElement === button) document.getElementById("stage-title")?.focus({ preventScroll: !button.matches(":focus-visible") });
    void store.saveSettings({ discordShareReminder: false });
  }
</script>

<div class="room">
  <!-- First, so it measures the rows a new state takes away before the room redraws. Both draw in
       fixed layers over the room, so their place here moves nothing. -->
  <Lasers />
  <MenuPresence />
  <Header />
  <!-- Nothing that comes and goes sits above the cards, so they do not move under a click. -->
  <KnockCards />
  {#if banner}
    <div class="banner" data-testid="discord-banner" role="status">
      <Icon name="warning" />
      {#if banner === "reminder"}
        <span><b>AudioMosh cannot tell on macOS whether Discord is sharing your screen with audio.</b> If it is, Discord also broadcasts AudioMosh's playback to the call.</span>
        <button type="button" class="icon-btn close" data-testid="discord-banner-close" aria-label="Close the Discord reminder" onclick={closeReminder}><Icon name="close" /></button>
      {:else}
        <span><b>Discord screen share is live.</b> Discord would also broadcast AudioMosh's playback to the call.</span>
      {/if}
    </div>
  {/if}
  <div class="body">
    <div class="page">
      <aside class="members" aria-label="Members"><Members /></aside>
      <main class="main">
        <StageCard />
        <QueuePanel />
      </main>
      <aside class="audio" aria-label="Your audio"><YourAudio /></aside>
    </div>
  </div>
  <StatusBar />
  {#if store.dragging}<DropTarget />{/if}
  {#if store.invitePanel}<InvitePanel onclose={() => (store.invitePanel = false)} />{/if}
</div>

<style>
  .room { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .banner {
    display: flex; align-items: center; gap: 10px; padding: 8px 16px; font-size: 13px;
    background: var(--amber-bg); color: var(--amber-text); border-bottom: 1px solid var(--amber);
  }
  .banner :global(svg) { flex: none; }
  .close { flex: none; margin: -6px 0 -6px auto; color: inherit; }
  .body { flex: 1; min-height: 0; overflow: auto; padding: 16px; }
  .page {
    max-width: 1600px; margin: 0 auto; gap: 16px;
    display: grid; align-items: start;
    grid-template-columns: minmax(230px, 280px) minmax(0, 1fr) minmax(250px, 310px);
    grid-template-areas: "members main audio";
  }
  .members { grid-area: members; }
  .main { grid-area: main; display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .audio { grid-area: audio; }
  @media (max-width: 999px) {
    .page { grid-template-columns: minmax(220px, 280px) minmax(0, 1fr); grid-template-areas: "members main" "members audio"; }
  }
  @media (max-width: 719px) {
    .body { padding: 12px; }
    .page { grid-template-columns: minmax(0, 1fr); grid-template-areas: "main" "audio" "members"; }
  }
</style>

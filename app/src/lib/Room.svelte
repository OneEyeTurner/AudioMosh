<script lang="ts">
  import { store } from "./store.svelte";
  import Header from "./Header.svelte";
  import Members from "./Members.svelte";
  import StageCard from "./StageCard.svelte";
  import ListenControl from "./ListenControl.svelte";
  import ModePanel from "./ModePanel.svelte";
  import YourAudio from "./YourAudio.svelte";
  import StatusBar from "./StatusBar.svelte";
  import Icon from "./Icon.svelte";
</script>

<div class="room">
  <Header />
  {#if store.discord}
    <div class="banner" data-testid="discord-banner" role="status">
      <Icon name="warning" />
      <span><b>Discord screen share is live.</b> Discord would also broadcast AudioMosh's playback to the call.</span>
    </div>
  {/if}
  <div class="body">
    <aside class="members" aria-label="Members"><Members /></aside>
    <main class="main">
      <StageCard />
      <ListenControl />
      <ModePanel />
    </main>
    <aside class="audio" aria-label="Your audio"><YourAudio /></aside>
  </div>
  <StatusBar />
</div>

<style>
  .room { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .banner {
    display: flex; align-items: center; gap: 10px; padding: 8px 16px; font-size: 13px;
    background: var(--amber-bg); color: var(--amber-text); border-bottom: 1px solid var(--amber);
  }
  .banner :global(svg) { flex: none; }
  .body {
    flex: 1; min-height: 0; overflow: auto; padding: 16px; gap: 16px;
    display: grid; align-items: start;
    grid-template-columns: minmax(230px, 280px) minmax(0, 1fr) minmax(250px, 310px);
    grid-template-areas: "members main audio";
  }
  .members { grid-area: members; }
  .main { grid-area: main; display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .audio { grid-area: audio; }
  @media (max-width: 999px) {
    .body { grid-template-columns: minmax(220px, 280px) minmax(0, 1fr); grid-template-areas: "members main" "members audio"; }
  }
  @media (max-width: 719px) {
    .body { grid-template-columns: minmax(0, 1fr); grid-template-areas: "main" "audio" "members"; padding: 12px; }
  }
</style>

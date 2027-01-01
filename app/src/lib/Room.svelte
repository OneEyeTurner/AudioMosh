<script lang="ts">
  import { store } from "./store.svelte";
  import Header from "./Header.svelte";
  import StageCard from "./StageCard.svelte";
  import QueuePanel from "./QueuePanel.svelte";
  import ReadyList from "./ReadyList.svelte";
  import DropTarget from "./DropTarget.svelte";
  import StatusBar from "./StatusBar.svelte";
  import KnockCards from "./KnockCards.svelte";
  import InvitePanel from "./InvitePanel.svelte";
  import InviteFriendsModal from "./InviteFriendsModal.svelte";
  import Sky from "./Sky.svelte";
  import Lasers from "./Lasers.svelte";
  import MenuPresence from "./MenuPresence.svelte";
  import Sequencer from "./Sequencer.svelte";

  $effect(() => store.announceLove(store.lovedSong, store.lovedSong !== null));
</script>

<div class="room">
  <!-- First, so it measures the rows a new state takes away before the room redraws. Both draw in
       fixed layers over the room, so their place here moves nothing. -->
  <Lasers />
  <MenuPresence />
  <Header />
  <!-- Nothing that comes and goes sits above the cards, so they do not move under a click. -->
  <KnockCards />
  <div class="body">
    <div class="page">
      <main class="main">
        <StageCard />
        <QueuePanel />
        <ReadyList />
      </main>
    </div>
  </div>
  <StatusBar />
  {#if store.dragging}<DropTarget />{/if}
  {#if store.invitePanel}<InvitePanel onclose={() => (store.invitePanel = false)} />{/if}
  {#if store.inviteFriendsOpen}<InviteFriendsModal view={store.inviteFriends} />{/if}
  <Sky />
  <!-- The host's alone: only a host on a build that runs turns has a sequence to edit. -->
  {#if store.sequencerOpen && store.view?.turns && store.view.host === store.view.me}<Sequencer />{/if}
</div>

<style>
  .room { position: relative; height: 100%; display: flex; flex-direction: column; min-height: 0; }
  /* `--gutter` is the free ground around the cards, which the stage visual may draw on. */
  .body { --gutter: 16px; flex: 1; min-height: 0; overflow: auto; padding: var(--gutter); }
  .page { max-width: 1600px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }
  .main { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  @media (max-width: 719px) {
    .body { --gutter: 12px; }
  }
</style>

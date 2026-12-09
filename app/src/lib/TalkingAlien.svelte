<script lang="ts">
  // A member's alien in "In the room". What it says and its reactions come out of its saucer in the
  // sky instead (`Sky.svelte`). It dances while the member loves the song on stage, after a short
  // cheer when that starts, as far as its Party step sways. It bobs gently along when the room has
  // won it over (its Easy to win step) and its member does not love the song. With reduced motion
  // the alien stays still and a heart badge says it instead. On stage it wears its mark.
  import type { MemberView } from "./api";
  import { store } from "./store.svelte";
  import StageMark from "./StageMark.svelte";
  import Icon from "./Icon.svelte";
  import { CHEER_MS, moodOf } from "./fans";
  import { DEFAULT_TEMPERAMENT, swayOf } from "./feelings";

  let { member, size = 32 }: { member: MemberView; size?: number } = $props();

  let cheering = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!store.cheers(member)) return;
    cheering = true;
    clearTimeout(timer);
    timer = setTimeout(() => (cheering = false), CHEER_MS);
  });
  $effect(() => () => clearTimeout(timer));
  const mood = $derived(moodOf(member.lovesCurrent, cheering, store.wonOver(member)));
  const sway = $derived(swayOf((member.temperament ?? DEFAULT_TEMPERAMENT).party));
</script>

<span class="talker" style:--size={`${size}px`} data-testid={`alien-${member.idx}`} data-mood={mood}>
  <span class="avatar" title={member.peerShort}>
    <StageMark avatar={member.avatar} {size} seed={member.idx} {mood} {sway} mark={store.stageMarkOf(member)} ground="var(--surface-2)" />
  </span>
  {#if member.lovesCurrent}
    <span class="badge" data-testid={`fan-${member.idx}`} aria-hidden="true"><Icon name="heart" size={10} /></span>
  {/if}
</span>

<style>
  .talker { position: relative; flex: none; display: grid; width: var(--size); height: var(--size); }
  .avatar { display: grid; transition: transform 300ms ease; }
  /* Only with reduced motion, where the alien keeps still: a static heart on its corner. */
  .badge {
    display: none; position: absolute; z-index: 2; right: -4px; bottom: -4px; width: 16px; height: 16px;
    place-items: center; border-radius: 50%; background: var(--surface); color: var(--red-text);
    box-shadow: 0 0 0 1.5px var(--surface-2);
  }
  .badge :global(svg) { fill: currentColor; }
  :global(:root[data-motion="reduce"]) .badge { display: grid; }
</style>

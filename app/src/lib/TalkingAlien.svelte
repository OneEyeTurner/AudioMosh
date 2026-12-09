<script lang="ts">
  import type { MemberView } from "./api";
  import { store } from "./store.svelte";
  import StageMark from "./StageMark.svelte";
  import Icon from "./Icon.svelte";
  import { CHEER_MS, moodOf } from "./fans";
  import { decode } from "./look";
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
  const look = $derived(decode(member.look, member.avatar));
</script>

<span class="talker" style:--size={`${size}px`} data-testid={`alien-${member.idx}`} data-mood={mood} data-alien={member.idx}>
  <span class="avatar" class:away={!!store.away[member.idx]} title={member.peerShort}>
    <StageMark {look} {size} seed={member.idx} {mood} {sway} mark={store.stageMarkOf(member)} ground="var(--surface-2)" />
  </span>
  {#if member.lovesCurrent}
    <span class="badge" data-testid={`fan-${member.idx}`} aria-hidden="true"><Icon name="heart" size={10} /></span>
  {/if}
</span>

<style>
  .talker { position: relative; flex: none; display: grid; width: var(--size); height: var(--size); }
  .avatar { display: grid; transition: transform 300ms ease, opacity 300ms ease, filter 300ms ease; }
  /* Its alien flew off to work at a menu's control: the card keeps a faint outline of it. */
  .avatar.away { opacity: 0.25; filter: grayscale(0.7); }
  /* Only with reduced motion, where the alien keeps still: a static heart on its corner. */
  .badge {
    display: none; position: absolute; z-index: 2; right: -4px; bottom: -4px; width: 16px; height: 16px;
    place-items: center; border-radius: 50%; background: var(--surface); color: var(--red-text);
    box-shadow: 0 0 0 1.5px var(--surface-2);
  }
  .badge :global(svg) { fill: currentColor; }
  :global(:root[data-motion="reduce"]) .badge { display: grid; }
</style>

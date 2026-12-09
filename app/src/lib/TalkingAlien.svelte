<script lang="ts">
  // A member's alien with what it says and its reactions floating over it. Bubbles and reactions
  // are absolutely placed, so nothing in the list moves when they come and go. It dances while the
  // member loves the song on stage, after a short cheer when that starts, as far as its Party step
  // sways. It bobs gently along when the room has won it over (its Easy to win step) and its member
  // does not love the song. Each bubble shows the feeling it carries and the member's tint (see
  // `FeelBubble.svelte`). With reduced motion the alien stays still and a heart badge says it
  // instead. On stage it wears its mark.
  import type { MemberView } from "./api";
  import { store } from "./store.svelte";
  import StageMark from "./StageMark.svelte";
  import Icon from "./Icon.svelte";
  import FeelBubble from "./FeelBubble.svelte";
  import ReactionPop from "./ReactionPop.svelte";
  import { CHEER_MS, moodOf } from "./fans";
  import { decode, palette } from "./look";
  import { DEFAULT_TEMPERAMENT, DEFAULT_TINT, swayOf } from "./feelings";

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
  const tint = $derived(member.tint ?? DEFAULT_TINT);
  const look = $derived(decode(member.look, member.avatar));
  const skin = $derived(palette(look).skin);

  const bubble = $derived(store.board.bubbles.find((b) => b.from === member.idx));
  const pops = $derived(store.board.pops.filter((p) => p.from === member.idx));
  const beamed = $derived(pops.some((p) => p.reaction === "tractorBeam"));
</script>

<span class="talker" style:--size={`${size}px`} data-testid={`alien-${member.idx}`} data-mood={mood} data-alien={member.idx}>
  <span class="avatar" class:beamed class:talking={!!bubble} class:away={!!store.away[member.idx]} title={member.peerShort}>
    <StageMark {look} {size} seed={member.idx} {mood} {sway} mark={store.stageMarkOf(member)} ground="var(--surface-2)" />
  </span>
  {#if member.lovesCurrent}
    <span class="badge" data-testid={`fan-${member.idx}`} aria-hidden="true"><Icon name="heart" size={10} /></span>
  {/if}
  {#if bubble}
    <!-- The live region in the member list reads it out; this is what the eye sees. -->
    <span class="place">
      <FeelBubble
        text={bubble.text}
        feeling={bubble.feeling}
        auto={bubble.auto}
        finish={tint.finish}
        color={tint.color}
        {skin}
        data-testid={`bubble-${member.idx}`}
        data-kind={bubble.kind}
        data-id={bubble.id}
      />
    </span>
  {/if}
  {#each pops as p, i (p.id)}<ReactionPop pop={p} index={i} />{/each}
</span>

<style>
  .talker { position: relative; flex: none; display: grid; width: var(--size); height: var(--size); }
  .avatar { display: grid; transition: transform 300ms ease, opacity 300ms ease, filter 300ms ease; }
  .avatar.talking { animation: nod 0.45s ease-out 2; }
  /* Its alien flew off to work at a menu's control: the card keeps a faint outline of it. */
  .avatar.away { opacity: 0.25; filter: grayscale(0.7); }
  .avatar.beamed { animation: lift 2.6s ease-in-out; }
  @keyframes nod {
    40% { transform: translateY(-3px) rotate(-3deg); }
  }
  @keyframes lift {
    0%, 100% { transform: translateY(0); }
    30%, 70% { transform: translateY(-7px) rotate(-4deg); }
    50% { transform: translateY(-9px) rotate(4deg); }
  }
  .place { position: absolute; z-index: 3; left: calc(var(--size) - 6px); bottom: calc(var(--size) - 4px); }
  /* Only with reduced motion, where the alien keeps still: a static heart on its corner. */
  .badge {
    display: none; position: absolute; z-index: 2; right: -4px; bottom: -4px; width: 16px; height: 16px;
    place-items: center; border-radius: 50%; background: var(--surface); color: var(--red-text);
    box-shadow: 0 0 0 1.5px var(--surface-2);
  }
  .badge :global(svg) { fill: currentColor; }
  :global(:root[data-motion="reduce"]) .badge { display: grid; }
  :global(:root[data-motion="reduce"]) .avatar { animation: none !important; }
</style>

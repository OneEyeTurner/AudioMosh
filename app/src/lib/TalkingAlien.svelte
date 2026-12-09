<script lang="ts">
  // A member's alien with what it says and its reactions floating over it. Bubbles and reactions
  // are absolutely placed, so nothing in the list moves when they come and go. It dances while the
  // member loves the song on stage, after a short cheer when that starts. With reduced motion the
  // alien stays still and a heart badge says it instead.
  import type { MemberView } from "./api";
  import { store } from "./store.svelte";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";
  import ReactionPop from "./ReactionPop.svelte";
  import { CHEER_MS, moodOf } from "./fans";
  import { decode } from "./look";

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
  const mood = $derived(moodOf(member.lovesCurrent, cheering));

  const bubble = $derived(store.board.bubbles.find((b) => b.from === member.idx));
  const pops = $derived(store.board.pops.filter((p) => p.from === member.idx));
  const beamed = $derived(pops.some((p) => p.reaction === "tractorBeam"));
</script>

<span class="talker" style:--size={`${size}px`} data-testid={`alien-${member.idx}`} data-mood={mood}>
  <span class="avatar" class:beamed class:talking={!!bubble} title={member.peerShort}>
    <Avatar look={decode(member.look, member.avatar)} {size} seed={member.idx} {mood} />
  </span>
  {#if member.lovesCurrent}
    <span class="badge" data-testid={`fan-${member.idx}`} aria-hidden="true"><Icon name="heart" size={10} /></span>
  {/if}
  {#if bubble}
    <!-- The live region in the member list reads it out; this is what the eye sees. -->
    <p class="bubble" class:auto={bubble.auto} data-testid={`bubble-${member.idx}`} data-kind={bubble.kind} data-id={bubble.id}>
      <bdi>{bubble.text}</bdi>
    </p>
  {/if}
  {#each pops as p, i (p.id)}<ReactionPop pop={p} index={i} />{/each}
</span>

<style>
  .talker { position: relative; flex: none; display: grid; width: var(--size); height: var(--size); }
  .avatar { display: grid; transition: transform 300ms ease; }
  .avatar.talking { animation: nod 0.45s ease-out 2; }
  .avatar.beamed { animation: lift 2.6s ease-in-out; }
  @keyframes nod {
    40% { transform: translateY(-3px) rotate(-3deg); }
  }
  @keyframes lift {
    0%, 100% { transform: translateY(0); }
    30%, 70% { transform: translateY(-7px) rotate(-4deg); }
    50% { transform: translateY(-9px) rotate(4deg); }
  }
  .bubble {
    position: absolute; z-index: 3; left: calc(var(--size) - 6px); bottom: calc(var(--size) - 4px);
    width: max-content; max-width: 200px; padding: 5px 9px;
    font-size: 12.5px; line-height: 1.3; font-weight: 500; overflow-wrap: anywhere;
    /* Four lines hold 40 wide emoji; marks stacked past the line box stay inside the bubble. */
    max-height: calc(4 * 1.3em + 10px); overflow: hidden;
    color: var(--text); background: var(--surface); border: 1px solid var(--accent);
    border-radius: 12px 12px 12px 3px; box-shadow: var(--shadow);
    pointer-events: none; animation: pop-in 180ms ease-out;
  }
  .bubble.auto { border-style: dashed; font-style: italic; }
  /* Only with reduced motion, where the alien keeps still: a static heart on its corner. */
  .badge {
    display: none; position: absolute; z-index: 2; right: -4px; bottom: -4px; width: 16px; height: 16px;
    place-items: center; border-radius: 50%; background: var(--surface); color: var(--red-text);
    box-shadow: 0 0 0 1.5px var(--surface-2);
  }
  .badge :global(svg) { fill: currentColor; }
  :global(:root[data-motion="reduce"]) .badge { display: grid; }
  @keyframes pop-in { from { opacity: 0; transform: translateY(4px) scale(0.92); } }
  :global(:root[data-motion="reduce"]) .bubble, :global(:root[data-motion="reduce"]) .avatar { animation: none !important; }
</style>

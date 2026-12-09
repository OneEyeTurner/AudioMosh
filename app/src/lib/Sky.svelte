<script lang="ts">
  // The sky over the room: every member's alien flying its own saucer, airspace A. The sky is
  // decoration. It takes no pointer events, so every click reaches the control under a saucer, and
  // it is hidden from screen readers, who get the "Aliens in the room" list instead. This file is
  // the markup; `sky.svelte.ts` runs the loop that moves it. Words and reactions float over their
  // sender's saucer in a layer above, positioned by the same loop. A saucer steers off the control
  // you focus or point at and any open popup, and fades to 12% while it is still over one.
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import { beat } from "./beat.svelte";
  import { Flight, sky, type Handle, type Refs } from "./sky.svelte";
  import { kindOf } from "./reactions";
  import { safeSaucer } from "./saucer";
  import { SKIN_RGB, safe } from "./avatar";
  import { DEFAULT_TINT } from "./feelings";
  import Saucer from "./Saucer.svelte";
  import FeelBubble from "./FeelBubble.svelte";
  import ReactionPop from "./ReactionPop.svelte";
  import Icon from "./Icon.svelte";

  const members = $derived(store.view?.members ?? []);
  const me = $derived(store.view?.me ?? -1);
  const host = $derived(store.view?.host ?? -1);
  const bubbles = $derived(new Map(store.board.bubbles.map((b) => [b.from, b])));
  const pops = $derived(store.board.pops.filter((p) => kindOf(p.reaction) === "motion"));

  let layer = $state<HTMLElement>();
  // What the loop draws into, by member (or by reaction for badges). Plain objects: nothing in the markup reads them.
  const craft: Refs["craft"] = {};
  const ship: Record<number, Handle | null> = {};
  const tag: Refs["tag"] = {};
  const cry: Refs["cry"] = {};
  const anchor: Refs["anchor"] = {};
  const badge: Refs["badge"] = {};

  let flight = $state.raw<Flight>();
  $effect(() => {
    if (!layer) return;
    const f = new Flight({ layer, craft, ship, tag, cry, anchor, badge });
    f.attach();
    flight = f;
    return () => {
      f.dispose();
      flight = undefined;
    };
  });

  // The members, their names and their loves change what the loop sizes and plans. The markup
  // catches up first.
  const roster = $derived(members.map((m) => `${m.idx}|${m.name}|${m.away}|${m.lovesCurrent}|${m.idx === host}|${m.idx === me}`).join("\n"));
  $effect(() => {
    void roster;
    const f = flight;
    if (f) void tick().then(() => f.sync());
  });

  // Motion and a visible window run the loop; reduced motion ticks it slowly, a hidden window stops it.
  $effect(() => {
    flight?.run(beat.reduce, beat.visible);
  });

  const stageMark = (m: (typeof members)[number]) => {
    const mark = store.stageMarkOf(m);
    return mark && sky.markShows(mark, m.idx) ? mark : null;
  };
  const note = (m: (typeof members)[number]) => `${m.name}${m.idx === host ? ", host" : ""}${m.idx === me ? ", you" : ""}${m.away ? ", reconnecting" : ""}`;
</script>

<section class="sr-only" aria-label="Aliens in the room">
  <ul data-testid="sky-list">
    {#each members as m (m.idx)}<li>{note(m)}</li>{/each}
  </ul>
</section>

<div
  bind:this={layer}
  class="sky"
  aria-hidden="true"
  data-testid="sky"
  data-pattern={sky.pattern}
  data-still={beat.reduce ? "true" : undefined}
  data-paused={beat.visible ? undefined : "true"}
>
  {#each members as m (m.idx)}
    <div
      bind:this={craft[m.idx]}
      class="craft"
      class:away={m.away}
      data-testid="saucer"
      data-member={m.idx}
    >
      <Saucer bind:this={ship[m.idx]} avatar={m.avatar} saucer={safeSaucer(m.saucer, safe(m.avatar))} seed={m.idx} mark={stageMark(m)} />
      <span bind:this={tag[m.idx]} class="tag" class:me={m.idx === me}>
        <span class="nm"><bdi>{m.name}</bdi></span>
        {#if m.idx === host}<span class="host"><Icon name="crown" size={10} /></span>{/if}
        {#if m.idx === me}<span class="you">You</span>{/if}
      </span>
    </div>
  {/each}
</div>

<div class="talk" aria-hidden="true" data-paused={beat.visible ? undefined : "true"}>
  {#each members as m (m.idx)}
    {@const bubble = bubbles.get(m.idx)}
    <div bind:this={cry[m.idx]} class="cry" hidden></div>
    {#if bubble}
      <div bind:this={anchor[m.idx]} class="anchor">
        <div class="hold">
          <FeelBubble
            text={bubble.text}
            feeling={bubble.feeling}
            auto={bubble.auto}
            finish={(m.tint ?? DEFAULT_TINT).finish}
            color={(m.tint ?? DEFAULT_TINT).color}
            skin={SKIN_RGB[safe(m.avatar).skin]}
            data-testid={`bubble-${m.idx}`}
            data-kind={bubble.kind}
            data-id={bubble.id}
          />
        </div>
      </div>
    {/if}
  {/each}
  {#each pops as p (p.id)}
    <div bind:this={badge[p.id]} class="slot"><ReactionPop pop={p} /></div>
  {/each}
</div>

<style>
  /* Over everything, and clicks pass through. */
  .sky, .talk { position: absolute; inset: 0; pointer-events: none; overflow: hidden; }
  .sky { z-index: 30; }
  .talk { z-index: 31; }
  .craft { position: absolute; left: 0; top: 0; width: 120px; height: 100px; will-change: transform; transition: opacity 0.25s; }
  /* The loop toggles these states on the saucer, so the selectors say so. */
  .craft:global(.over) { opacity: 0.5; }
  .craft:global(.show) { opacity: 0.95; }
  .craft:global(.clear) { opacity: 0.12; }
  /* A member who is reconnecting sits gray and still. */
  .craft.away :global(.ship) { filter: grayscale(0.8); opacity: 0.5; }
  .tag {
    position: absolute; left: 60px; transform: translateX(-50%); max-width: 120px; display: flex; gap: 3px; white-space: nowrap;
    padding: 1px 8px; font-size: 11.5px; font-weight: 600; color: var(--text);
    border: 1px solid var(--border); border-radius: 999px; background: color-mix(in srgb, var(--surface) 82%, transparent);
  }
  .tag.me { border-color: var(--accent); }
  .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .host { display: inline-flex; align-items: center; color: var(--amber-text); }
  .you { color: var(--accent-text); font-size: 10px; align-self: center; }
  .craft.away .tag { color: var(--muted); font-weight: 500; }
  /* A move needs the room under its saucer: the tag steps out until it ends. The cue said who. */
  .craft:global(.perf) .tag { opacity: 0; transition: opacity 0.2s; }

  .anchor { position: absolute; left: 0; top: 0; }
  .hold { transform: translate(-50%, -100%); }
  .anchor:global([data-place="right"]) .hold { transform: none; }
  .anchor:global([data-place="left"]) .hold { transform: translateX(-100%); }

  /* Cries and cues: short, never typed by anyone, never logged. */
  .cry {
    position: absolute; left: 0; top: 0; translate: 0 -100%; padding: 1px 8px; white-space: nowrap;
    font: italic 700 13px/1.35 system-ui, sans-serif; color: #1e1433; background: #fde047;
    border-radius: 10px 10px 10px 2px; box-shadow: var(--shadow); animation: pop 0.2s ease-out;
  }
  .cry:global(.left) { translate: -100% -100%; border-radius: 10px 10px 2px 10px; }
  .cry:global([data-kind="cue"]) { background: var(--accent); color: #fff; font-style: normal; font-size: 14px; }
  .cry:global([data-kind="emote"]) { background: var(--surface); color: var(--text); border: 1px solid var(--border); font-style: normal; font-weight: 600; }
  .cry[hidden] { display: none; }
  @keyframes pop { from { opacity: 0; scale: 0.8; } }

  /* A reaction's emoji: a small badge by the sender's dome while the alien acts it out. */
  .slot { position: absolute; left: 0; top: 0; }

  /* A hidden window stops every animation in the sky. */
  [data-paused="true"], [data-paused="true"] :global(*) { animation-play-state: paused !important; }
  :global(:root[data-motion="reduce"]) .cry { animation: none; }
  :global(:root[data-motion="reduce"]) .craft, :global(:root[data-motion="reduce"]) .tag { transition: none; }
</style>

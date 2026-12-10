<script lang="ts">
  import { tick, untrack } from "svelte";
  import { store } from "./store.svelte";
  import { beat } from "./beat.svelte";
  import { Flight, sky, type Handle, type Refs } from "./flying.svelte";
  import { skyMotion } from "./flight";
  import { kindOf } from "./reactions";
  import { decode as decodeSaucer, fromOld, safeSaucer } from "./saucer";
  import { safe } from "./avatar";
  import { decode, palette } from "./look";
  import { skinTag } from "./legibility";
  import { theme } from "./theme.svelte";
  import { DEFAULT_TINT } from "./feelings";
  import { markShows } from "./marks";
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

  const roster = $derived(members.map((m) => `${m.idx}|${m.name}|${m.away}|${m.lovesCurrent}|${m.idx === host}|${m.idx === me}`).join("\n"));
  $effect(() => {
    void roster;
    const f = flight;
    if (f) void tick().then(() => f.sync());
  });

  // "Park the aliens" holds every saucer at its parking spot. Reduced motion holds it there too,
  // whatever Park says, and stills the dance.
  const motion = $derived(skyMotion(beat.reduce, store.settings.parkAliens));

  // Behind Settings, whose backdrop blurs the room, the saucers hold where they are and no loop
  // runs, as in a hidden window.
  $effect(() => {
    const f = flight, m = motion, visible = beat.visible && !store.settingsOpen;
    untrack(() => f?.run(m, visible));
  });

  /** The saucer `m` flies: its look over its #153 saucer. While `mosh-e2e:old-saucers` is on, its #153 saucer alone, as a build before the saucer look draws it. */
  const saucerOf = (m: (typeof members)[number]) => {
    const base = safeSaucer(m.saucer, safe(m.avatar));
    return sky.old ? fromOld(base) : decodeSaucer(m.saucerLook, base);
  };

  const stageMark = (m: (typeof members)[number]) => {
    const mark = store.stageMarkOf(m);
    return mark && markShows(mark, sky.plays(m.idx)) ? mark : null;
  };
</script>

<div
  bind:this={layer}
  class="sky"
  aria-hidden="true"
  data-testid="sky"
  data-pattern={sky.pattern}
  data-still={beat.reduce ? "true" : undefined}
  data-parked={motion === "park" ? "true" : undefined}
  data-under={store.settings.aliensOffControls ? "true" : undefined}
  data-paused={beat.visible ? undefined : "true"}
>
  {#each members as m (m.idx)}
    {@const look = decode(m.look, m.avatar)}
    <div
      bind:this={craft[m.idx]}
      class="craft"
      class:away={m.away}
      data-testid="saucer"
      data-member={m.idx}
      data-alien={m.idx}
      data-saucer
    >
      <Saucer bind:this={ship[m.idx]} {look} saucer={saucerOf(m)} seed={m.idx} mark={stageMark(m)} out={!!store.away[m.idx]} />
      <span bind:this={tag[m.idx]} class="tag" class:me={m.idx === me} style:--tag={skinTag(look, theme.name)}>
        <span class="dot"></span>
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
            skin={palette(decode(m.look, m.avatar)).skin}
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
  .sky, .talk { position: absolute; inset: 0; pointer-events: none; overflow: hidden; }
  .sky { z-index: 30; }
  /* "Keep aliens off the controls": under every card, control and text of the page, over the
     backdrop. `.shell` is the stacking context, and nothing between it and `.sky` makes another. */
  .sky[data-under] { z-index: -1; }
  .talk { z-index: 31; }
  .craft { position: absolute; left: 0; top: 0; width: 120px; height: 100px; will-change: transform; transition: opacity 0.25s; }
  /* Svelte drops CSS rules for classes it cannot see in the markup, and the loop sets these. */
  .craft:global(.over) { opacity: 0.5; }
  .craft:global(.show) { opacity: 0.95; }
  .craft:global(.clear) { opacity: 0.12; }
  .craft.away :global(.ship) { filter: grayscale(0.8); opacity: 0.5; }
  .tag {
    position: absolute; left: 60px; transform: translateX(-50%); max-width: 120px; display: flex; gap: 3px; white-space: nowrap;
    padding: 1px 8px; font-size: 11.5px; font-weight: 600; color: var(--text);
    border: 1px solid var(--tag, var(--border)); border-radius: 999px; background: color-mix(in srgb, var(--surface) 82%, transparent);
  }
  .tag.me { border-color: var(--accent); }
  /* The skin's hue, moved until it reads on the room: see `tagColor`. The name stays in the text color. */
  .dot { flex: none; align-self: center; width: 7px; height: 7px; border-radius: 50%; background: var(--tag, var(--muted)); }
  .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .host { display: inline-flex; align-items: center; color: var(--amber-text); }
  .you { color: var(--accent-text); font-size: 10px; align-self: center; }
  .craft.away .tag { color: var(--muted); font-weight: 500; }
  .craft:global(.perf) .tag { opacity: 0; transition: opacity 0.2s; }

  .anchor { position: absolute; left: 0; top: 0; }
  .hold { transform: translate(-50%, -100%); }
  .anchor:global([data-place="right"]) .hold { transform: none; }
  .anchor:global([data-place="left"]) .hold { transform: translateX(-100%); }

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

  .slot { position: absolute; left: 0; top: 0; }

  [data-paused="true"], [data-paused="true"] :global(*) { animation-play-state: paused !important; }
  :global(:root[data-motion="reduce"]) .cry { animation: none; }
  :global(:root[data-motion="reduce"]) .craft, :global(:root[data-motion="reduce"]) .tag { transition: none; }
</style>

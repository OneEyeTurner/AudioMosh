<script lang="ts" module>
  import type { Component } from "svelte";

  /** One mock component and where in the app it goes. */
  export interface Placement {
    /** `spot` checks the props against the component. */
    Mock: Component<any>;
    props: Record<string, unknown>;
    /** A selector for the element the mock goes in. */
    into: string;
    /** First or last in it, or before the child `before` selects. */
    at: "start" | "end" | { before: string };
    /** Hides what the app shows in that element, so the mock stands in for it. */
    replace?: boolean;
  }
</script>

<script lang="ts">
  // The real app on the mock backend, with mock components mounted inside it once the elements
  // they go in are on the page. Nothing under `app/src` knows the mocks are there.
  import { mount, onMount, unmount } from "svelte";
  import type { AccentChoice } from "../../../src/lib/settings";
  import { defaultWorld, type World } from "../../fixtures/world";
  import type { Shade } from "../../looks";
  import Screen from "../../screens/Screen.svelte";

  interface Props {
    theme: Shade;
    accent: AccentChoice;
    mocks: Placement[];
    world?: () => World;
  }
  let { theme, accent, mocks, world = defaultWorld }: Props = $props();

  onMount(() => {
    // A dialog that closes takes its mock along. The next one it opens gets a new mock.
    const placed = new Map<Placement, { target: Element; mock: Record<string, unknown> }>();
    const place = () => {
      for (const m of mocks) {
        const was = placed.get(m);
        if (was?.target.isConnected) continue;
        if (was) void unmount(was.mock);
        placed.delete(m);
        const target = document.querySelector(m.into);
        const anchor = m.at === "end" ? undefined : m.at === "start" ? target?.firstChild : target?.querySelector(m.at.before);
        if (!target || anchor === null) continue;
        target.classList.toggle("mock-replaces", !!m.replace);
        placed.set(m, { target, mock: mount(m.Mock, { target, anchor, props: m.props }) });
      }
    };
    const seen = new MutationObserver(place);
    seen.observe(document.body, { childList: true, subtree: true });
    place();
    return () => {
      seen.disconnect();
      for (const { mock } of placed.values()) void unmount(mock);
    };
  });
</script>

<Screen {world} {theme} {accent} />

<style>
  :global(.mock-replaces > :not(.mock-root)) { display: none !important; }
</style>

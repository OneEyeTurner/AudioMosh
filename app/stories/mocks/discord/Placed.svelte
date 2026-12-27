<script lang="ts">
  // The real app on the mock backend, with one mock component mounted inside it once the element
  // `into` names is on the page. Nothing under `app/src` knows the mock is there.
  import { mount, onMount, unmount, type Component } from "svelte";
  import type { AccentChoice } from "../../../src/lib/settings";
  import { defaultWorld } from "../../fixtures/world";
  import type { Shade } from "../../looks";
  import Screen from "../../screens/Screen.svelte";

  interface Props {
    theme: Shade;
    accent: AccentChoice;
    /** A selector for the element the mock goes in. */
    into: string;
    at: "start" | "end";
    /** Hides what the app shows in that element, so the mock stands in for it. */
    replace?: boolean;
    /** `placed` checks the props against the component. */
    Mock: Component<any>;
    props: Record<string, unknown>;
  }
  let { theme, accent, into, at, replace = false, Mock, props }: Props = $props();

  onMount(() => {
    let placed: Record<string, unknown> | null = null;
    const place = () => {
      const target = document.querySelector(into);
      if (!target || placed) return;
      target.classList.toggle("mock-replaces", replace);
      placed = mount(Mock, { target, anchor: at === "start" ? (target.firstChild ?? undefined) : undefined, props });
    };
    const seen = new MutationObserver(place);
    seen.observe(document.body, { childList: true, subtree: true });
    place();
    return () => {
      seen.disconnect();
      if (placed) void unmount(placed);
    };
  });
</script>

<Screen world={defaultWorld} {theme} {accent} />

<style>
  :global(.mock-replaces > :not(.mock-root)) { display: none !important; }
</style>

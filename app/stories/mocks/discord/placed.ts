import type { StoryObj } from "@storybook/svelte-vite";
import type { Component } from "svelte";
import { userEvent, within } from "storybook/test";
import type { World } from "../../fixtures/world";
import { press } from "../../screens/screen";
import Placed, { type Placement } from "./Placed.svelte";

/** `Mock` with `props`, at `where` in the app. */
export function spot<P extends Record<string, unknown>>(Mock: Component<P>, props: P, where: Pick<Placement, "into" | "at" | "replace">): Placement {
  return { Mock, props, ...where };
}

/** A story of the real app in `world` with `mocks` mounted, after clicking each test id of `open`. */
export function placed(mocks: Placement[], { open = [], world }: { open?: string[]; world?: () => World } = {}): StoryObj<typeof Placed> {
  return {
    render: (_args, { globals }) => ({ Component: Placed, props: { mocks, world, theme: globals.theme, accent: globals.accent } }),
    play: ({ canvasElement }) => press(within(canvasElement.ownerDocument.body), userEvent, open),
  };
}

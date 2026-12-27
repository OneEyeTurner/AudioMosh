import type { StoryObj } from "@storybook/svelte-vite";
import type { Component, ComponentProps } from "svelte";
import { userEvent, within } from "storybook/test";
import { press } from "../../screens/screen";
import Placed from "./Placed.svelte";

type Spot = Pick<ComponentProps<typeof Placed>, "into" | "at" | "replace">;

/** A story of the real app with `Mock` mounted at `spot`, after clicking each test id of `open`. */
export function placed<P extends Record<string, unknown>>(Mock: Component<P>, props: P, spot: Spot, open: string[] = []): StoryObj<typeof Placed> {
  return {
    render: (_args, { globals }) => ({ Component: Placed, props: { ...spot, Mock, props, theme: globals.theme, accent: globals.accent } }),
    play: ({ canvasElement }) => press(within(canvasElement.ownerDocument.body), userEvent, open),
  };
}

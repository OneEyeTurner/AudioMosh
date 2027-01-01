import type { Meta, StoryObj } from "@storybook/svelte-vite";
import { userEvent, within } from "storybook/test";
import type { World } from "../fixtures/world";
import Screen from "./Screen.svelte";

export const screenMeta = {
  component: Screen,
  parameters: { layout: "fullscreen" },
  render: (_args, { globals, parameters }) => ({ Component: Screen, props: { world: parameters.world, theme: globals.theme, accent: globals.accent } }),
} satisfies Meta<typeof Screen>;

export type ScreenStory = StoryObj<typeof Screen>;

export function screen(world: () => World, play?: ScreenStory["play"]): ScreenStory {
  return { parameters: { world }, play };
}

export type Page = ReturnType<typeof within>;
export type User = typeof userEvent;

/** A play function that drives the page as a user would. Dialogs can sit outside the story's root. */
export function drive(steps: (page: Page, user: User) => Promise<void>): ScreenStory["play"] {
  return ({ canvasElement }) => steps(within(canvasElement.ownerDocument.body), userEvent);
}

/** Waits for each test id in turn and clicks it. */
export async function press(page: Page, user: User, ids: string[]) {
  for (const id of ids) await user.click(await page.findByTestId(id, {}, { timeout: 5000 }));
}

export const click = (...ids: string[]) => drive((page, user) => press(page, user, ids));

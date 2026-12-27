import type { Meta, StoryObj } from "@storybook/svelte-vite";
import DropTarget from "../../src/lib/DropTarget.svelte";

const meta = { title: "Components/DropTarget", component: DropTarget, parameters: { layout: "fullscreen" } } satisfies Meta<typeof DropTarget>;
export default meta;

export const Dragging: StoryObj<typeof meta> = {};

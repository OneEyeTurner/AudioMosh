import type { Meta, StoryObj } from "@storybook/svelte-vite";
import { decode } from "../../src/lib/look";
import WorkingAlien from "../../src/lib/WorkingAlien.svelte";
import { avatar, look } from "../fixtures/room";

// It draws in viewport pixels, so these points place it on the canvas.
const meta = {
  title: "Components/WorkingAlien",
  component: WorkingAlien,
  parameters: { layout: "fullscreen" },
  args: { look: decode(look(2), avatar(2)), seed: 2, at: { x: 200, y: 120 }, edge: { x1: 130, x2: 270, y: 200 } },
} satisfies Meta<typeof WorkingAlien>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Scanning: Story = {};
export const Tagged: Story = { args: { tag: { name: "Bix", menu: "Library" } } };
export const Flying: Story = { args: { edge: null } };

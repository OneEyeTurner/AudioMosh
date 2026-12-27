import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Pops from "./frames/Pops.svelte";

const meta = { title: "Components/ReactionPop", component: Pops } satisfies Meta<typeof Pops>;
export default meta;
type Story = StoryObj<typeof meta>;

export const AllReactions: Story = {};

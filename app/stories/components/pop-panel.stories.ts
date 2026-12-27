import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Pop from "./frames/Pop.svelte";

const meta = { title: "Components/PopPanel", component: Pop } satisfies Meta<typeof Pop>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Left: Story = {};
export const Right: Story = { args: { align: "right" } };

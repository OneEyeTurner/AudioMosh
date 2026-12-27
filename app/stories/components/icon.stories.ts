import type { Meta, StoryObj } from "@storybook/svelte-vite";
import IconSheet from "./frames/IconSheet.svelte";

const meta = { title: "Components/Icon", component: IconSheet, args: { size: 24 } } satisfies Meta<typeof IconSheet>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Sheet: Story = {};
export const Filled: Story = { args: { filled: true } };

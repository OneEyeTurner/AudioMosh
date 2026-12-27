import type { Meta, StoryObj } from "@storybook/svelte-vite";
import KindChip from "../../src/lib/KindChip.svelte";

const meta = { title: "Components/KindChip", component: KindChip, args: { live: true, ownerName: "Bix" } } satisfies Meta<typeof KindChip>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Live: Story = {};
export const Queued: Story = { args: { live: false } };

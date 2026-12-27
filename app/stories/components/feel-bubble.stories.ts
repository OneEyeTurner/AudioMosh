import type { Meta, StoryObj } from "@storybook/svelte-vite";
import FeelBubble from "../../src/lib/FeelBubble.svelte";

const meta = { title: "Components/FeelBubble", component: FeelBubble, args: { text: "this drop is huge", feeling: "plain", still: true } } satisfies Meta<typeof FeelBubble>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Plain: Story = {};
export const Excited: Story = { args: { feeling: "excited" } };
export const Chill: Story = { args: { feeling: "chill" } };
export const Smug: Story = { args: { feeling: "smug" } };
export const Confused: Story = { args: { feeling: "confused" } };
export const Wholesome: Story = { args: { feeling: "wholesome" } };
export const Weird: Story = { args: { feeling: "weird" } };
export const Quip: Story = { args: { auto: true, text: "Antennae are vibing." } };
export const Tinted: Story = { args: { finish: "glow", color: "rainbow" } };

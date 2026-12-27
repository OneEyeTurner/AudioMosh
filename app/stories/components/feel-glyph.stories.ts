import type { Meta, StoryObj } from "@storybook/svelte-vite";
import FeelGlyph from "../../src/lib/FeelGlyph.svelte";

const meta = { title: "Components/FeelGlyph", component: FeelGlyph, args: { feeling: "excited", size: 48 } } satisfies Meta<typeof FeelGlyph>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Excited: Story = {};
export const Weird: Story = { args: { feeling: "weird" } };
export const Plain: Story = { args: { feeling: "plain" } };

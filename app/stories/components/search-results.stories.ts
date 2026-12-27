import type { Meta, StoryObj } from "@storybook/svelte-vite";
import { fn } from "storybook/test";
import SearchResults from "../../src/lib/SearchResults.svelte";

const hit = (id: string, title: string, lengthMs: number | null, live = false) => ({
  id,
  url: `https://example.com/${id}`,
  title,
  channel: "Saltwater Arcade",
  lengthMs,
  live,
  thumb: null,
});

const meta = {
  title: "Components/SearchResults",
  component: SearchResults,
  args: { hits: [hit("a", "Halcyon Drive (Official Video)", 215_000), hit("b", "Halcyon Drive, live at the pier", 301_000), hit("c", "Late night radio", null, true)], active: 0, onpick: fn() },
} satisfies Meta<typeof SearchResults>;
export default meta;
type Story = StoryObj<typeof meta>;

export const ThreeHits: Story = {};
export const NoneActive: Story = { args: { active: null } };

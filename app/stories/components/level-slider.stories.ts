import type { Meta, StoryObj } from "@storybook/svelte-vite";
import LevelSlider from "../../src/lib/LevelSlider.svelte";

const meta = {
  title: "Components/LevelSlider",
  component: LevelSlider,
  args: { value: 80, max: 100, tone: "shared", label: "Seat level", valuetext: "80%", testid: "story-level", oninput: () => {}, onchange: () => {} },
} satisfies Meta<typeof LevelSlider>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Shared: Story = {};
export const Local: Story = { args: { tone: "local", value: 150, max: 200, label: "Your level", valuetext: "150%" } };

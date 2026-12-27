import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Picker from "./frames/Picker.svelte";

const meta = { title: "Components/ReactionPicker", component: Picker } satisfies Meta<typeof Picker>;
export default meta;
type Story = StoryObj<typeof meta>;

export const AllReactions: Story = {};
export const OlderHost: Story = { args: { hostSpeaks: 20 } };

import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Parts from "./frames/Parts.svelte";

const meta = { title: "Components/PartsPanel", component: Parts } satisfies Meta<typeof Parts>;
export default meta;

export const Alien: StoryObj<typeof meta> = {};

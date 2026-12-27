import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Latencies from "./frames/Latencies.svelte";

const meta = { title: "Components/LatencyBars", component: Latencies } satisfies Meta<typeof Latencies>;
export default meta;

export const Levels: StoryObj<typeof meta> = {};

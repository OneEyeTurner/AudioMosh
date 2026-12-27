import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Wordmark from "../../src/lib/Wordmark.svelte";

const meta = { title: "Components/Wordmark", component: Wordmark } satisfies Meta<typeof Wordmark>;
export default meta;

export const Default: StoryObj<typeof meta> = {};

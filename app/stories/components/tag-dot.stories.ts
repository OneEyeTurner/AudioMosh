import type { Meta, StoryObj } from "@storybook/svelte-vite";
import TagDot from "../../src/lib/TagDot.svelte";
import { avatar, look } from "../fixtures/room";

const meta = { title: "Components/TagDot", component: TagDot, args: { look: look(1), avatar: avatar(1) } } satisfies Meta<typeof TagDot>;
export default meta;
type Story = StoryObj<typeof meta>;

export const One: Story = {};
export const Another: Story = { args: { look: look(4), avatar: avatar(4) } };

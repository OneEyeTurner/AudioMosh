import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Favorite from "./frames/Favorite.svelte";

const meta = { title: "Components/FavoriteRow", component: Favorite } satisfies Meta<typeof Favorite>;
export default meta;
type Story = StoryObj<typeof meta>;

export const InARoom: Story = {};
export const Selected: Story = { args: { selected: true, active: true } };
export const InTheLobby: Story = { args: { inRoom: false } };

import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Avatar from "../../src/lib/Avatar.svelte";
import { decode } from "../../src/lib/look";
import { avatar, look } from "../fixtures/room";
import AvatarGrid from "./frames/AvatarGrid.svelte";

const meta = { title: "Components/Avatar", component: Avatar, args: { look: decode(look(1), avatar(1)), size: 96, mood: "idle" } } satisfies Meta<typeof Avatar>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Idle: Story = {};
export const Cheer: Story = { args: { mood: "cheer" } };
export const Dance: Story = { args: { mood: "dance", sway: 2 } };
export const Bob: Story = { args: { mood: "bob" } };
export const Small: Story = { args: { size: 24 } };
export const Bare: Story = { args: { bare: true } };
export const Many: StoryObj = { render: () => ({ Component: AvatarGrid }) };

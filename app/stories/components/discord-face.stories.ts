import type { Meta, StoryObj } from "@storybook/svelte-vite";
import DiscordFace from "../../src/lib/DiscordFace.svelte";
import { PICTURES } from "../fixtures/pictures";
import DiscordFaces from "./frames/DiscordFaces.svelte";

const meta = { title: "Components/DiscordFace", component: DiscordFace, args: { picture: PICTURES.Ada, name: "Ada", size: 32 } } satisfies Meta<typeof DiscordFace>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Picture: Story = {};
export const Large: Story = { args: { picture: PICTURES.Bix, name: "Bix", size: 64 } };
export const NoPicture: Story = { args: { picture: null, size: 64 } };
export const NoPictureNoName: Story = { args: { picture: null, name: "", size: 64 } };
/** A view never holds one, and if it did, the page still loads nothing from Discord. */
export const RemoteAddressRefused: Story = { args: { picture: "https://cdn.discordapp.com/avatars/1/a.png", size: 64 } };
export const Many: StoryObj = { render: () => ({ Component: DiscordFaces }) };

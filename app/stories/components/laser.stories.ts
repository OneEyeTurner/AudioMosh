import type { Meta, StoryObj } from "@storybook/svelte-vite";
import Laser from "./frames/Laser.svelte";

const meta = { title: "Components/LaserShot and LaserMark", component: Laser } satisfies Meta<typeof Laser>;
export default meta;
type Story = StoryObj<typeof meta>;

export const InFlight: Story = { args: { t: 260 } };
export const Impact: Story = { args: { t: 520 } };

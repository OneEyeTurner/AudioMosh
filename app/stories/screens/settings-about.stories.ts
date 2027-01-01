// Settings, open at About.
import type { Meta } from "@storybook/svelte-vite";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/About settings" } satisfies Meta<typeof Screen>;
export default meta;

export const About = screen(defaultWorld, click("settings-button", "settings-tab-about"));

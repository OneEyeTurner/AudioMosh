// Settings, open at About.
import type { Meta } from "@storybook/svelte-vite";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/About settings" } satisfies Meta<typeof Screen>;
export default meta;

const windowsDevBuild = () => {
  const world = defaultWorld();
  world.info = { ...world.info, os: "windows", silencingTest: true };
  return world;
};

export const About = screen(defaultWorld, click("settings-button", "settings-tab-about"));
/** A dev build on Windows, with the silencing test opened and run on Spotify. */
export const SilencingTestRun = screen(windowsDevBuild, click("settings-button", "settings-tab-about", "silencing-open", "silencing-app-Spotify", "silencing-run", "silencing-again"));

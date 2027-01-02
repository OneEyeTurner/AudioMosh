// Settings, open at About.
import type { Meta } from "@storybook/svelte-vite";
import { defaultWorld } from "../fixtures/world";
import Screen from "./Screen.svelte";
import { click, screen, screenMeta } from "./screen";

const meta = { ...screenMeta, title: "Screens/About settings" } satisfies Meta<typeof Screen>;
export default meta;

const windowsDevBuild = () => {
  const world = defaultWorld();
  world.info = { ...world.info, os: "windows", silencingTest: "windows" };
  return world;
};

const macDevBuild = (silencingLeft: string | null) => () => {
  const world = defaultWorld();
  world.info = { ...world.info, os: "macos", silencingTest: "macos", silencingLeft };
  return world;
};

export const About = screen(defaultWorld, click("settings-button", "settings-tab-about"));
/** A dev build on Windows, with the silencing test opened and run on Spotify. */
export const SilencingTestRun = screen(windowsDevBuild, click("settings-button", "settings-tab-about", "silencing-open", "silencing-app-Spotify", "silencing-run", "silencing-again"));
/** A dev build on a Mac: the test ran on Spotify and asks what the person heard. */
export const SilencingTestOnAMac = screen(macDevBuild(null), click("settings-button", "settings-tab-about", "silencing-open", "silencing-app-Spotify", "silencing-run"));
/** The music played on, and the person goes on to the second way to silence it. */
export const SilencingSecondWayOnAMac = screen(macDevBuild(null), click("settings-button", "settings-tab-about", "silencing-open", "silencing-app-Spotify", "silencing-run", "silencing-heard-music", "silencing-second-way"));
/** The first start after the crash test, which opens Settings by itself. */
export const SilencingAfterACrash = screen(macDevBuild("Spotify"));
/** The same once the person said that the music came back. */
export const SilencingAfterACrashAnswered = screen(macDevBuild("Spotify"), click("silencing-back-yes"));

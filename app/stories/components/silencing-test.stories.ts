import type { Meta, StoryObj } from "@storybook/svelte-vite";
import SilencingTest from "../../src/lib/SilencingTest.svelte";
import type { SilencingVerdict } from "../../src/lib/silencing";
import { SAYS } from "../fixtures/silencing";

// "Test silencing on this PC" in Settings, About, on a Windows dev build, in every state.
const list = [
  { name: "Spotify", binary: "Spotify", knownPlayer: true },
  { name: "Firefox", binary: "firefox", knownPlayer: false },
];
const nothing = () => {};

const meta = {
  title: "Components/SilencingTest",
  component: SilencingTest,
  args: { view: { kind: "idle" }, apps: { list, loading: false, error: "" }, onexplain: nothing, onrefresh: nothing, onrun: nothing, onstop: nothing, onclose: nothing },
} satisfies Meta<typeof SilencingTest>;
export default meta;
type Story = StoryObj<typeof meta>;

const done = (verdict: SilencingVerdict): Story => ({ args: { view: { kind: "done", app: "Spotify", verdict, says: SAYS[verdict] } } });

export const Idle: Story = {};
export const Explaining: Story = { args: { view: { kind: "explaining" } } };
export const ExplainingNothingPlays: Story = { args: { view: { kind: "explaining" }, apps: { list: [], loading: false, error: "" } } };
export const ExplainingLooking: Story = { args: { view: { kind: "explaining" }, apps: { list: [], loading: true, error: "" } } };
export const Running: Story = { args: { view: { kind: "running", app: "Spotify", stopping: false } } };
export const Stopping: Story = { args: { view: { kind: "running", app: "Spotify", stopping: true } } };
export const Works = done("works");
export const WorksSpeakersUnread = done("worksSpeakersUnread");
export const SpeakersLoud = done("speakersLoud");
export const BeforeVolume = done("beforeVolume");
export const DidNotTake = done("didNotTake");
export const UndoOff = done("undoOff");
export const TooQuiet = done("tooQuiet");
export const SongChanged = done("songChanged");
export const Unclear = done("unclear");
export const Refused: Story = { args: { view: { kind: "failed", says: "That app is not playing now. Start its music and test again." } } };

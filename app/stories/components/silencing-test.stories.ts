import type { Meta, StoryObj } from "@storybook/svelte-vite";
import SilencingTest from "../../src/lib/SilencingTest.svelte";
import type { SilencingOffer, SilencingView, TapVerdict, VolumeVerdict } from "../../src/lib/silencing";
import { CAME_BACK, NOT_ANSWERING, SAYS, STAYED_SILENT, TAP_SAYS, UNKNOWN } from "../fixtures/silencing";

// "Test silencing" in Settings, About, on a dev build, in every state: Windows first, then macOS.
const list = [
  { name: "Spotify", binary: "Spotify", knownPlayer: true },
  { name: "Firefox", binary: "firefox", knownPlayer: false },
];
const nothing = () => {};

const meta = {
  title: "Components/SilencingTest",
  component: SilencingTest,
  args: { offer: "windows", view: { kind: "idle" }, apps: { list, loading: false, error: "" }, onexplain: nothing, onrefresh: nothing, onrun: nothing, onanswer: nothing, oncameback: nothing, onstop: nothing, onclose: nothing },
} satisfies Meta<typeof SilencingTest>;
export default meta;
type Story = StoryObj<typeof meta>;

const done = (verdict: VolumeVerdict): Story => ({ args: { view: { kind: "done", app: "Spotify", verdict, says: SAYS[verdict], secondWay: false } } });

export const Idle: Story = {};
export const Explaining: Story = { args: { view: { kind: "explaining", test: "mute" } } };
export const ExplainingNothingPlays: Story = { args: { view: { kind: "explaining", test: "mute" }, apps: { list: [], loading: false, error: "" } } };
export const ExplainingLooking: Story = { args: { view: { kind: "explaining", test: "mute" }, apps: { list: [], loading: true, error: "" } } };
export const Running: Story = { args: { view: { kind: "running", test: "mute", app: "Spotify", stopping: false } } };
export const Stopping: Story = { args: { view: { kind: "running", test: "mute", app: "Spotify", stopping: true } } };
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

const mac = (view: SilencingView, offer: SilencingOffer = "macos"): Story => ({ args: { offer, view } });
const macDone = (verdict: TapVerdict, secondWay = false) => mac({ kind: "done", app: "Spotify", verdict, says: TAP_SAYS[verdict], secondWay });

export const MacIdle = mac({ kind: "idle" });
export const MacTooOld = mac({ kind: "idle" }, "macosTooOld");
export const MacExplaining = mac({ kind: "explaining", test: "mute" });
export const MacRunning = mac({ kind: "running", test: "mute", app: "Spotify", stopping: false });
export const MacStopping = mac({ kind: "running", test: "mute", app: "Spotify", stopping: true });
export const MacAsking = mac({ kind: "asking", app: "Spotify" });
export const MacWorks = macDone("works");
export const MacStaysSilent = macDone("staysSilent");
export const MacNotSilenced = macDone("notSilenced", true);
export const MacNotSilencedEitherWay = macDone("notSilenced");
export const MacNotApplied = macDone("notApplied", true);
export const MacExplainingSecondWay = mac({ kind: "explaining", test: "muteSwitched" });
export const MacTapLost = macDone("tapLost");
export const MacNoSound = macDone("noSound");
export const MacTooQuiet = macDone("tooQuiet");
export const MacSongChanged = macDone("songChanged");
export const MacUnclear = macDone("unclear");
export const MacNotAnswering = mac({ kind: "failed", says: NOT_ANSWERING });
export const MacCrashExplaining = mac({ kind: "explaining", test: "crash" });
export const MacCrashRunning = mac({ kind: "running", test: "crash", app: "Spotify", stopping: false });
export const MacRelaunched = mac({ kind: "relaunched", app: "Spotify" });
export const MacCameBack = mac({ kind: "answered", says: CAME_BACK });
export const MacStayedSilent = mac({ kind: "answered", says: STAYED_SILENT });
export const MacUnknown = mac({ kind: "answered", says: UNKNOWN });

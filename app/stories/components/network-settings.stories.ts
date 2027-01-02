import type { Meta, StoryObj } from "@storybook/svelte-vite";
import NetworkSettings from "../../src/lib/NetworkSettings.svelte";
import type { NetworkNow, NetworkView } from "../../src/lib/network";

// Settings, Network, in every state (docs/design/hear-with-room.md, section 5). The app passes no
// `now` yet, so only these stories show the readout.
const now: NetworkNow = { rttMs: 48, path: { kind: "direct" }, lostPct: 0.3, latePct: 0, bufferMs: 204, targetMs: 200, outputMs: 38, wireless: false };
const base: NetworkView = { hear: false, status: { kind: "idle" }, nudgeMs: 0, atFloor: false, buffer: "balanced", now };

const meta = {
  title: "Components/NetworkSettings",
  component: NetworkSettings,
  args: { view: base, onhear: () => {}, onnudge: () => {}, onbuffer: () => {} },
} satisfies Meta<typeof NetworkSettings>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Off: Story = {};
export const OnWaitingForAShare: Story = { args: { view: { ...base, hear: true } } };
export const OnWithTheRoom: Story = { args: { view: { ...base, hear: true, status: { kind: "on", heardMs: 320 } } } };
export const NudgedLater: Story = { args: { view: { ...base, hear: true, status: { kind: "on", heardMs: 570 }, nudgeMs: 250 } } };
export const NudgedEarlierAtTheFloor: Story = { args: { view: { ...base, nudgeMs: -100, atFloor: true } } };
export const DiscordShareLive: Story = { args: { view: { ...base, hear: true, status: { kind: "blocked", why: "discordShare" } } } };
export const PlayerCannotMove: Story = { args: { view: { ...base, hear: true, status: { kind: "blocked", why: "cannotMove" } } } };
export const NotOnWindowsYet: Story = { args: { view: { ...base, status: { kind: "blocked", why: "windows" } } } };
export const OldMac: Story = { args: { view: { ...base, status: { kind: "blocked", why: "oldMac" } } } };
export const NotOnMacYet: Story = { args: { view: { ...base, status: { kind: "blocked", why: "macos" } } } };
export const NoSoundToPlayBack: Story = { args: { view: { ...base, hear: true, status: { kind: "blocked", why: "noSound" } } } };
export const CouldNotQuietThePlayer: Story = { args: { view: { ...base, hear: true, status: { kind: "blocked", why: "failed" } } } };
export const SharingEverything: Story = { args: { view: { ...base, hear: true, status: { kind: "blocked", why: "notAnApp" } } } };
export const SmoothOverARelayOnBluetooth: Story = {
  args: { view: { ...base, buffer: "smooth", now: { rttMs: 184, path: { kind: "relay", name: "euw1-1.relay.n0.iroh.link" }, lostPct: 2.4, latePct: 11.8, bufferMs: 322, targetMs: 350, outputMs: 160, wireless: true } } },
};
export const LowDelay: Story = { args: { view: { ...base, buffer: "low", now: { ...now, bufferMs: 117, targetMs: 120 } } } };
export const WithoutTheReadout: Story = { args: { view: { ...base, now: null } } };

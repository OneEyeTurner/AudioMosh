export type DiscordWarning = "live" | "reminder";

export const DISCORD_WARNING: Record<DiscordWarning, { lead: string; rest: string }> = {
  live: { lead: "Discord screen share is live.", rest: "Discord would also broadcast AudioMosh's playback to the call." },
  reminder: {
    lead: "AudioMosh cannot tell on macOS whether Discord is sharing your screen with audio.",
    rest: "If it is, Discord also broadcasts AudioMosh's playback to the call.",
  },
};

import { AUTO_CHANNEL_POLL_INTERVAL_SECONDS } from "../constants/teamspeak.constants.js";

export const teamspeakDefaults = {
  botName: "Soundboard Bot Leonardo",
  channel: "",
};
export const autoChannelDefaults = {
  enabled: true,
  idleTimeoutSeconds: 300,
  joinDelaySeconds: 30,
  pollIntervalSeconds: AUTO_CHANNEL_POLL_INTERVAL_SECONDS,
  disconnectWhenEmpty: true,
  selectionStrategy: "most_users" as const,
  ignoredChannels: [] as string[],
  ignoredUids: [] as string[],
  resumePlaybackOnReconnect: false,
};

export type Channel = { id: string; name: string; parentId?: string };
export type User = { id: number | string; name: string; uid?: string; channelId: string };
export type HistoryEntry = { id: number | string; title?: string; status: string; source: string };
export type DiscordVoiceChannel = { id: string; name: string; userCount: number };
export type DiscordGuild = { id: string; name: string; voiceChannels: DiscordVoiceChannel[] };
export type DiscordStatus = {
  enabled: boolean;
  connected: boolean;
  botUsername?: string | null;
  activeGuildId?: string | null;
  activeChannelId?: string | null;
  activeChannelName?: string | null;
  guilds: DiscordGuild[];
  lastError?: string | null;
};
